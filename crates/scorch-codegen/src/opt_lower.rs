use std::collections::{BTreeMap, BTreeSet};

use scorch_ir::cfg_utils::reverse_postorder;
use scorch_ir::ir::{BlockId, InstKind, Module};
use scorch_sema::FuncId;
use scorch_syntax::span::SourceMap;

use crate::isel::{select_block, Ctx, SelTerm};
use crate::liveness::Liveness;
use crate::lower::emit_parallel_copy;
use crate::names::Names;
use crate::regalloc::{allocate, check_alloc};

pub fn lower_module_opt(
    m: &Module,
    names: &Names,
    map: &SourceMap,
) -> (BTreeMap<String, Vec<String>>, BTreeSet<i32>) {
    let mut out = BTreeMap::new();
    let mut consts = BTreeSet::new();
    let obj = names.objective();
    for fi in reachable_funcs(m) {
        let f = &m.funcs[fi];
        let fid = FuncId(fi as u32);
        let live = Liveness::compute(f);
        let alloc = allocate(f, &live);
        if let Err(err) = check_alloc(f, &live, &alloc) {
            panic!("{}: {err}", f.name);
        }
        let mut edge_next = 0u32;
        {
            let mut cx = Ctx {
                f,
                fid,
                alloc: &alloc,
                names,
                obj: obj.clone(),
                consts: &mut consts,
            };
            for b in reverse_postorder(f) {
                let selected = select_block(&mut cx, b, map);
                let mut lines = Vec::new();
                if b.0 == 0 && !f.export {
                    for (i, &v) in f.blocks[0].params.iter().enumerate() {
                        let Some(k) = alloc.reg_of.get(v.0 as usize).copied().flatten() else {
                            continue;
                        };
                        let dest = names.reg(fid, k);
                        let src = names.param(fid, i);
                        lines.push(format!(
                            "scoreboard players operation {dest} {obj} = {src} {obj}"
                        ));
                    }
                }
                lines.extend(selected.body);
                match selected.term {
                    SelTerm::Jump { target, copies } => {
                        emit_parallel_copy(fid, &obj, names, &copies, &mut lines);
                        lines.push(format!("function {}", names.block_fn(fid, target)));
                    }
                    SelTerm::Branch { cond, then, els } => {
                        let then_name = branch_target(
                            fid,
                            names,
                            &obj,
                            &mut out,
                            &mut edge_next,
                            then,
                        );
                        let els_name = branch_target(
                            fid,
                            names,
                            &obj,
                            &mut out,
                            &mut edge_next,
                            els,
                        );
                        lines.push(format!(
                            "execute {cond} run return run function {then_name}"
                        ));
                        lines.push(format!("function {els_name}"));
                    }
                    SelTerm::Return(return_lines) => lines.extend(return_lines),
                    SelTerm::Unreachable => {}
                }
                out.insert(names.block_fn(fid, b), lines);
            }
        }
    }
    (out, consts)
}

fn reachable_funcs(m: &Module) -> BTreeSet<usize> {
    let mut seen = BTreeSet::new();
    let mut stack = Vec::new();
    for (i, f) in m.funcs.iter().enumerate() {
        if f.export || f.tick || f.load {
            seen.insert(i);
            stack.push(i);
        }
    }
    while let Some(i) = stack.pop() {
        let f = &m.funcs[i];
        for b in reverse_postorder(f) {
            for inst in &f.blocks[b.0 as usize].insts {
                if let InstKind::Call(g, _) = &inst.kind {
                    let gi = g.0 as usize;
                    if gi < m.funcs.len() && seen.insert(gi) {
                        stack.push(gi);
                    }
                }
            }
        }
    }
    seen
}

fn branch_target(
    fid: FuncId,
    names: &Names,
    obj: &str,
    out: &mut BTreeMap<String, Vec<String>>,
    edge_next: &mut u32,
    side: (BlockId, Vec<(String, String)>),
) -> String {
    let (target, copies) = side;
    let block_name = names.block_fn(fid, target);
    if !copies.iter().any(|(dest, src)| dest != src) {
        return block_name;
    }
    let name = names.edge_fn(fid, *edge_next);
    *edge_next += 1;
    let mut lines = Vec::new();
    emit_parallel_copy(fid, obj, names, &copies, &mut lines);
    lines.push(format!("function {block_name}"));
    out.insert(name.clone(), lines);
    name
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use scorch_ir::ir::Module;
    use scorch_opt::OptLevel;
    use scorch_syntax::span::SourceMap;
    use scorch_syntax::{lexer, parser};

    use super::*;
    use crate::cost::cost_of_line;
    use crate::emit::build_pack;

    fn compile_o2(src: &str) -> (Module, SourceMap) {
        let mut map = SourceMap::default();
        let file = map.add(PathBuf::from("main.sco"), src.to_string());
        let tokens = lexer::lex(file, src).expect("lex");
        let mut next_id = 0u32;
        let ast = parser::parse_file(file, &tokens, &mut next_id).expect("parse");
        let files = vec![ast];
        let sema = scorch_sema::analyze(&files).expect("sema");
        let mut module = scorch_ir::build::build_module(&files, &sema);
        assert_eq!(scorch_ir::verify::verify(&module), Ok(()));
        scorch_opt::optimize(&mut module, OptLevel::O2);
        assert_eq!(scorch_ir::verify::verify(&module), Ok(()));
        (module, map)
    }

    fn lower(src: &str) -> (BTreeMap<String, Vec<String>>, BTreeSet<i32>) {
        let (module, map) = compile_o2(src);
        let names = Names::new("d", &module);
        lower_module_opt(&module, &names, &map)
    }

    fn lines_of(out: &BTreeMap<String, Vec<String>>) -> Vec<&String> {
        out.values().flatten().collect()
    }

    #[test]
    fn add_const_uses_add() {
        let (out, _) = lower(
            r##"
export fn f() -> int {
    let x = score("#x", "o");
    return x + 5;
}
"##,
        );
        let lines = lines_of(&out);
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("scoreboard players add ") && l.ends_with(" __d 5")),
            "{out:?}"
        );
        assert!(!lines.iter().any(|l| l.contains("$c.")), "{out:?}");
    }

    #[test]
    fn sub_const_uses_remove() {
        let (out, _) = lower(
            r##"
export fn f() -> int {
    let x = score("#x", "o");
    return x - 5;
}
export fn g() -> int {
    let x = score("#x", "o");
    return x + (-5);
}
"##,
        );
        let lines = lines_of(&out);
        let removes = lines
            .iter()
            .filter(|l| l.starts_with("scoreboard players remove ") && l.ends_with(" __d 5"))
            .count();
        assert_eq!(removes, 2, "{out:?}");
    }

    #[test]
    fn add_int_min_uses_holder() {
        let (out, consts) = lower(
            r##"
export fn f() -> int {
    let x = score("#x", "o");
    return x + (0 - 2147483647 - 1);
}
"##,
        );
        let lines = lines_of(&out);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("+= $c.m2147483648 __d")),
            "{out:?}"
        );
        assert!(consts.contains(&i32::MIN), "{consts:?}");
    }

    #[test]
    fn mul_const_uses_constant_holder() {
        let src = r##"
export fn f() -> int {
    let x = score("#x", "o");
    return x * 7;
}
"##;
        let (out, consts) = lower(src);
        let lines = lines_of(&out);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("*= $c.7 __d")),
            "{out:?}"
        );
        assert!(consts.contains(&7), "{consts:?}");

        let (module, map) = compile_o2(src);
        let pack = build_pack("d", &module, &map, OptLevel::O2);
        let load = pack
            .files
            .iter()
            .find(|(p, _)| p.ends_with("load.mcfunction"))
            .map(|(_, text)| text)
            .expect("load file");
        assert!(
            load.contains("scoreboard players set $c.7 __d 7"),
            "{load}"
        );
    }

    #[test]
    fn cmp_branch_fused() {
        let (out, _) = lower(
            r##"
export fn f() -> int {
    let x = score("#x", "o");
    let y = score("#y", "o");
    if x < y {
        return 1;
    }
    return 0;
}
"##,
        );
        let lines = lines_of(&out);
        assert!(
            lines.iter().any(|l| {
                l.starts_with("execute if score ")
                    && l.contains(" < ")
                    && l.contains("run return run function")
            }),
            "{out:?}"
        );
        assert!(!lines.iter().any(|l| l.contains("store success")), "{out:?}");
    }

    #[test]
    fn cmp_const_uses_matches() {
        let (out, _) = lower(
            r##"
export fn lt() -> int {
    let x = score("#x", "o");
    if x < 10 {
        return 1;
    }
    return 0;
}
export fn ge() -> int {
    let x = score("#x", "o");
    if x >= 10 {
        return 1;
    }
    return 0;
}
export fn eq() -> int {
    let x = score("#x", "o");
    if x == 3 {
        return 1;
    }
    return 0;
}
"##,
        );
        let lines = lines_of(&out);
        assert!(lines.iter().any(|l| l.contains("matches ..9")), "{out:?}");
        assert!(lines.iter().any(|l| l.contains("matches 10..")), "{out:?}");
        assert!(lines.iter().any(|l| l.contains("matches 3 ")), "{out:?}");
    }

    #[test]
    fn ne_uses_unless() {
        let (out, _) = lower(
            r##"
export fn f() -> int {
    let x = score("#x", "o");
    if x != 3 {
        return 1;
    }
    return 0;
}
"##,
        );
        let lines = lines_of(&out);
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("execute unless score ") && l.contains("matches 3 run")),
            "{out:?}"
        );
    }

    #[test]
    fn bool_stored_is_materialized() {
        let (out, _) = lower(
            r##"
export fn main() {
    let x = score("#x", "o");
    let y = score("#y", "o");
    let b = x < y;
    if b {
        run "say a";
    }
    if b {
        run "say c";
    }
}
"##,
        );
        let lines = lines_of(&out);
        let stores = lines
            .iter()
            .filter(|l| l.contains("execute store success score"))
            .count();
        assert_eq!(stores, 1, "{out:?}");
    }

    #[test]
    fn unreachable_private_fn_not_emitted() {
        let (module, map) = compile_o2(
            r##"
fn helper(x: int) -> int {
    return x + 1;
}
export fn main() -> int {
    return helper(4);
}
"##,
        );
        let helper_id = module
            .funcs
            .iter()
            .position(|f| f.name == "helper")
            .expect("helper");
        let names = Names::new("d", &module);
        let (out, _) = lower_module_opt(&module, &names, &map);
        let prefix = format!("d:__/f{helper_id}/");
        assert!(
            !out.keys().any(|k| k.starts_with(&prefix)),
            "helper function {helper_id} was emitted: {out:?}"
        );
    }

    #[test]
    fn cost_of_line_cases() {
        assert_eq!(cost_of_line("# c"), 0);
        assert_eq!(cost_of_line("scoreboard players add a b 1"), 1);
        assert_eq!(cost_of_line("function d:x"), 1);
        assert_eq!(
            cost_of_line("execute if score a o matches 1 run return run function d:x"),
            2
        );
        assert_eq!(
            cost_of_line(
                "execute if score a o matches 1 if score b o matches 1 run function d:x"
            ),
            3
        );
        assert_eq!(
            cost_of_line("execute store success score a o if score b o matches 0"),
            2
        );
        assert_eq!(cost_of_line(""), 0);
        assert_eq!(cost_of_line("  "), 0);
    }
}
