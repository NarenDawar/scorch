use std::collections::{BTreeMap, BTreeSet};

use scorch_ir::callgraph::scc_ids;
use scorch_ir::cfg_utils::reverse_postorder;
use scorch_ir::ir::{BlockId, InstKind, Module};
use scorch_sema::FuncId;
use scorch_syntax::span::SourceMap;

use crate::early_copy::early_arg_copies;
use crate::early_index::early_index;
use crate::fuse::fuse_loads;
use crate::isel::{select_block, Ctx};
use crate::layout::layout_function;
use crate::liveness::Liveness;
use crate::macroize;
use crate::names::Names;
use crate::{copies, peephole, slots, textflow};
use crate::regalloc::{allocate, check_alloc};

pub fn lower_module_opt(
    m: &Module,
    names: &Names,
    map: &SourceMap,
) -> (BTreeMap<String, Vec<String>>, BTreeSet<i32>) {
    let scc = scc_ids(m);
    lower_module_opt_with_scc(m, names, map, &scc)
}

pub(crate) fn lower_module_opt_with_scc(
    m: &Module,
    names: &Names,
    map: &SourceMap,
    scc: &[Option<usize>],
) -> (BTreeMap<String, Vec<String>>, BTreeSet<i32>) {
    let mut out = BTreeMap::new();
    let mut consts = BTreeSet::new();
    let mut macro_names = BTreeSet::new();
    let obj = names.objective();
    let pure = scorch_opt::purity::pure_functions(m);
    for fi in reachable_funcs(m) {
        let f = &m.funcs[fi];
        let mut fc = f.clone();
        early_arg_copies(&mut fc);
        let fusion = fuse_loads(&mut fc, &m.arrays, &pure);
        early_index(&mut fc);
        let f = &fc;
        let fid = FuncId(fi as u32);
        let live = Liveness::compute(f);
        let alloc = allocate(f, &live, &fusion);
        if let Err(err) = check_alloc(f, &live, &alloc, &fusion) {
            panic!("{}: {err}", f.name);
        }
        let mut entry_lines = Vec::new();
        for (i, &v) in f.blocks[0].params.iter().enumerate() {
            let Some(k) = alloc.reg_of.get(v.0 as usize).copied().flatten() else {
                continue;
            };
            let dest = names.reg(fid, k);
            let src = names.param(fid, i);
            entry_lines.push(format!(
                "scoreboard players operation {dest} {obj} = {src} {obj}"
            ));
        }
        let mut selected = BTreeMap::new();
        let mut macro_next = 0u32;
        let mut edge_next = 0u32;
        {
            let mut cx = Ctx {
                f,
                fid,
                alloc: &alloc,
                names,
                obj: obj.clone(),
                consts: &mut consts,
                live: &live,
                fusion: &fusion,
                scc,
                arrays: &m.arrays,
                macros: &mut out,
                macro_next: &mut macro_next,
            };
            for &b in &reverse_postorder(f) {
                selected.insert(b, select_block(&mut cx, b, map));
            }
        }
        for n in 0..macro_next {
            macro_names.insert(names.macro_fn(fid, n));
        }
        layout_function(
            f,
            fid,
            names,
            &obj,
            &selected,
            &entry_lines,
            &mut out,
            &mut edge_next,
        );
    }
    let mut protected = BTreeSet::new();
    for (i, f) in m.funcs.iter().enumerate() {
        if f.export || f.tick || f.load {
            protected.insert(names.block_fn(FuncId(i as u32), BlockId(0)));
        }
    }
    let objective = names.objective();
    let ns = objective.strip_prefix("__").unwrap_or(&objective);
    protected.insert(format!("{ns}:__/load"));
    protected.extend(macro_names);
    peephole::optimize(&mut out, &protected);
    if !m.arrays.is_empty() {
        macroize::macroize(&mut out, ns, &obj);
        peephole::finish(&mut out, &protected);
    }
    let storage = crate::lower::storage_id(&obj);
    for _ in 0..8 {
        let before = out.clone();
        copies::merge_copies(&mut out);
        slots::reuse_slots(&mut out, &protected, &storage);
        textflow::remove_dead_writes(&mut out);
        if out == before {
            break;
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

    fn render(out: &BTreeMap<String, Vec<String>>) -> String {
        let mut text = String::new();
        for (key, lines) in out {
            text.push_str(key);
            text.push('\n');
            for line in lines {
                text.push_str("  ");
                text.push_str(line);
                text.push('\n');
            }
        }
        text
    }

    #[test]
    fn recursive_fib_o2_snapshot() {
        let src = r#"
fn fib(n: int) -> int {
    if n <= 1 {
        return n;
    }
    return fib(n - 1) + fib(n - 2);
}
export fn main() -> int {
    return fib(10);
}
"#;
        let (out, _) = lower(src);
        insta::assert_snapshot!("recursive_fib_o2", render(&out));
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
    fn if_else_join_inlined() {
        let (out, _) = lower(
            r##"
export fn f() {
    let x = score("#x", "o");
    if x > 0 {
        score("#a", "o") = 1;
    } else {
        score("#a", "o") = 2;
    }
    score("#b", "o") = 3;
}
"##,
        );
        let has_else_and_join = out.values().any(|lines| {
            lines.iter().any(|l| l == "scoreboard players set #a o 2")
                && lines.iter().any(|l| l == "scoreboard players set #b o 3")
        });
        assert!(has_else_and_join, "{out:?}");
        assert!(!out.contains_key("d:__/f0/b3"), "{out:?}");
    }

    #[test]
    fn small_return_block_duplicated() {
        let (out, _) = lower(
            r##"
export fn f() -> int {
    let x = score("#x", "o");
    if x > 0 {
        score("#a", "o") = 1;
    } else {
        score("#a", "o") = 2;
    }
    return 7;
}
"##,
        );
        let ret_line = "scoreboard players set $f.ret __d 7";
        let holders = out
            .values()
            .filter(|lines| lines.iter().any(|l| l == ret_line))
            .count();
        assert_eq!(holders, 2, "{out:?}");
        assert!(!out.contains_key("d:__/f0/b3"), "{out:?}");
    }

    #[test]
    fn one_line_function_inlined() {
        let src = r##"
fn work() {
    while true {
        run "say 1";
        run "say 2";
        run "say 3";
        run "say 4";
        run "say 5";
        run "say 6";
        run "say 7";
        run "say 8";
        run "say 9";
        run "say 10";
        run "say 11";
        run "say 12";
        run "say 13";
    }
}
export fn main() {
    work();
    work();
}
"##;
        let (module, map) = compile_o2(src);
        let names = Names::new("d", &module);
        let work = module
            .funcs
            .iter()
            .position(|f| f.name == "work")
            .expect("work");
        let main = module
            .funcs
            .iter()
            .position(|f| f.name == "main")
            .expect("main");
        let entry = names.block_fn(FuncId(work as u32), BlockId(0));
        let header = names.block_fn(FuncId(work as u32), BlockId(1));
        let main_key = names.block_fn(FuncId(main as u32), BlockId(0));
        let (out, _) = lower_module_opt(&module, &names, &map);
        assert!(!out.contains_key(&entry), "{out:?}");
        let calls = out[&main_key]
            .iter()
            .filter(|l| l.trim() == format!("function {header}"))
            .count();
        assert_eq!(calls, 2, "{out:?}");
    }

    #[test]
    fn self_copy_dropped() {
        let (out, _) = lower(
            r##"
export fn f() {
    run "scoreboard players operation #a o = #a o";
    run "scoreboard players set #b o 1";
}
"##,
        );
        let lines = lines_of(&out);
        assert!(
            !lines.iter().any(|l| l.contains("#a o = #a o")),
            "{out:?}"
        );
        assert!(
            lines.iter().any(|l| l.trim() == "scoreboard players set #b o 1"),
            "{out:?}"
        );
    }

    #[test]
    fn peephole_keeps_protected() {
        let src = r##"
export fn unused() {
    run "scoreboard players operation #a o = #a o";
    run "say unused";
}

#[load]
fn init() {
    run "say load";
}

export fn main() {
    run "say main";
}
"##;
        let (module, map) = compile_o2(src);
        let names = Names::new("d", &module);
        let init = module
            .funcs
            .iter()
            .position(|f| f.name == "init")
            .expect("init");
        let init_key = names.block_fn(FuncId(init as u32), BlockId(0));
        let (out, _) = lower_module_opt(&module, &names, &map);
        assert!(out.contains_key("d:unused"), "{out:?}");
        assert!(out.contains_key(&init_key), "{out:?}");
        assert!(
            !lines_of(&out).iter().any(|l| l.contains("#a o = #a o")),
            "{out:?}"
        );
    }

    #[test]
    fn loop_header_is_function() {
        let src = r##"
export fn f() {
    var i = score("#i", "o");
    let n = score("#n", "o");
    while i < n {
        score("#s", "o") = i;
        i = i + 1;
    }
    score("#x", "o") = i;
    score("#y", "o") = n;
    score("#z", "o") = 0;
    score("#p", "o") = n;
    score("#q", "o") = i;
    score("#r", "o") = n;
    score("#t", "o") = i;
}
"##;
        // The exit is long enough (> 6 commands) that it is not pasted by
        // tail paste, so the exit block keeps its own file. After rotation the
        // loop header is a self-branching function and the entry also reaches
        // the exit, so the exit cannot be inlined into either branch.
        let (module, map) = compile_o2(src);
        let names = Names::new("d", &module);
        let f = &module.funcs[0];
        let preds = scorch_ir::cfg_utils::predecessors(f);
        let header = (0..f.blocks.len())
            .map(|b| BlockId(b as u32))
            .find(|b| preds[b.0 as usize].len() == 2)
            .expect("loop header");
        let header_key = names.block_fn(FuncId(0), header);
        let else_target = match &f.blocks[header.0 as usize].term {
            scorch_ir::ir::Terminator::Branch { els, .. } => els.block,
            other => panic!("header terminator is {other:?}"),
        };
        let (out, _) = lower_module_opt(&module, &names, &map);
        assert!(out.contains_key(&header_key), "{out:?}");
        assert!(
            out.contains_key(&names.block_fn(FuncId(0), else_target)),
            "{out:?}"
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

    fn is_command_line(line: &str) -> bool {
        let trimmed = line.trim();
        !trimmed.is_empty() && !trimmed.starts_with('#')
    }

    #[test]
    fn if_converted_small_then() {
        let (out, _) = lower(
            r##"
export fn f() {
    var e = score("#e", "o");
    var r = score("#r", "o");
    let b = score("#b", "o");
    let m = score("#m", "o");
    while e > 0 {
        if e % 2 == 1 {
            r = r * b % m;
        }
        e = e - 1;
    }
}
"##,
        );
        let lines = lines_of(&out);
        let exec_lines: Vec<&&String> = lines
            .iter()
            .filter(|l| {
                l.starts_with("execute if score ")
                    && l.contains(" run scoreboard players operation ")
            })
            .collect();
        assert_eq!(exec_lines.len(), 2, "{out:?}");
        let then_cmds: Vec<&str> = exec_lines
            .iter()
            .map(|l| l.split_once(" run ").expect("run").1)
            .collect();
        assert!(
            !out.values().any(|file_lines| {
                let cmds: Vec<&str> = file_lines
                    .iter()
                    .map(|l| l.trim())
                    .filter(|l| is_command_line(l))
                    .collect();
                cmds == then_cmds
            }),
            "{out:?}"
        );
    }

    #[test]
    fn no_if_conversion_of_two_commands_under_raw_test() {
        let (out, _) = lower(
            r##"
export fn f() {
    if test("entity @s[scores={g=1}]") {
        score("@s", "g") = 0;
        score("#x", "g") = 7;
    }
}
"##,
        );
        let lines = lines_of(&out);
        assert!(
            !lines
                .iter()
                .any(|l| l.starts_with("execute if entity") && l.contains("#x g 7")),
            "second store must not re-test the raw condition: {out:?}"
        );
    }

    #[test]
    fn no_if_conversion_when_cond_clobbered() {
        let (out, _) = lower(
            r##"
export fn f() {
    var e = score("#e", "o");
    var r = score("#r", "o");
    let b = score("#b", "o");
    let m = score("#m", "o");
    while e > 0 {
        if r > 0 {
            r = r * b % m;
        }
        e = e - 1;
    }
}
"##,
        );
        let lines = lines_of(&out);
        let wrapped = lines
            .iter()
            .filter(|l| {
                l.starts_with("execute if score ")
                    && l.contains(" run scoreboard players operation ")
            })
            .count();
        assert_eq!(wrapped, 0, "{out:?}");
        assert!(
            lines.iter().any(|l| l.contains("run return run function")),
            "{out:?}"
        );
    }

    #[test]
    fn macro_constant_splice_o2() {
        let src = r##"
export fn f() {
    let m = -2147483647 - 1;
    run "scoreboard players set #c res {m}";
}
"##;
        let (out, _) = lower(src);
        let lines = lines_of(&out);
        assert!(
            lines
                .iter()
                .any(|l| l.as_str() == "scoreboard players set #c res -2147483648"),
            "{out:?}"
        );
        assert!(!out.keys().any(|k| k.contains("/m")), "{out:?}");
    }

    #[test]
    fn macro_call_o2() {
        let src = r##"
export fn f(a: int) {
    run "say {a} {a}";
}
"##;
        let (out, _) = lower(src);
        let lines = lines_of(&out);
        let stores = lines
            .iter()
            .filter(|l| l.starts_with("execute store result storage d:__ m.v"))
            .count();
        assert_eq!(stores, 1, "{out:?}");
        assert!(
            lines
                .iter()
                .any(|l| l.as_str() == "function d:__/f0/m0 with storage d:__ m"),
            "{out:?}"
        );
        assert_eq!(out["d:__/f0/m0"], vec!["$say $(v0) $(v0)".to_string()]);
    }

    #[test]
    fn no_if_conversion_for_raw() {
        let (out, _) = lower(
            r##"
export fn f() {
    let x = score("#x", "o");
    if x > 0 {
        run "say hi";
    }
    score("#y", "o") = x;
}
"##,
        );
        let lines = lines_of(&out);
        assert!(
            lines.iter().any(|l| l.contains("run return run function")),
            "{out:?}"
        );
        assert!(
            !lines.iter().any(|l| l.contains("run say hi")),
            "{out:?}"
        );
    }

    fn macro_files(out: &BTreeMap<String, Vec<String>>) -> Vec<&String> {
        out.keys().filter(|k| k.contains(":__/a")).collect()
    }

    #[test]
    fn early_index_brings_later_index_before_first_access() {
        let (out, _) = lower(
            r##"
var a: [int; 4];
export fn main() -> int {
    let i = score("#i", "o");
    let x = a[i];
    let y = a[i + 1];
    return x + y;
}
"##,
        );
        assert_eq!(macro_files(&out).len(), 1, "{out:?}");
    }

    #[test]
    fn early_index_keeps_load_index_nested() {
        let (out, _) = lower(
            r##"
var a: [int; 4];
export fn main() -> int {
    let i = score("#i", "o");
    let x = a[i];
    let y = a[x];
    return x + y;
}
"##,
        );
        assert_eq!(macro_files(&out).len(), 2, "{out:?}");
    }

    #[test]
    fn swap_uses_one_macro_and_two_index_stores() {
        let (out, _) = lower(
            r##"
var a: [int; 4];
export fn main() {
    let i = score("#i", "o");
    let j = score("#j", "o");
    let t = a[i];
    a[i] = a[j];
    a[j] = t;
}
"##,
        );
        assert_eq!(macro_files(&out).len(), 1, "{out:?}");
        let stores = out
            .values()
            .flatten()
            .filter(|l| l.starts_with("execute store result storage d:__ m.v"))
            .count();
        assert_eq!(stores, 2, "{out:?}");
    }

    /// Lines that touch an array element, without the macro `$`.
    fn element_lines(src: &str) -> Vec<String> {
        let (out, _) = lower(src);
        out.values()
            .flatten()
            .filter(|l| l.contains("$a."))
            .map(|l| l.strip_prefix('$').unwrap_or(l).to_string())
            .collect()
    }

    #[test]
    fn fuse_sum_reads_element_directly() {
        let lines = element_lines(
            r##"
var a: [int; 32];
export fn main() {
    var s = 0;
    for k in 0..32 { s += a[k]; }
    score("#s", "o") = s;
}
"##,
        );
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains(" += $a.a.$(v0) __d"), "{lines:?}");
    }

    #[test]
    fn fuse_counter_updates_element_in_place() {
        let src = |index: &str| {
            format!(
                r##"
var c: [int; 8];
export fn main() {{
    let v = score("#v", "o");
    c[{index}] += 1;
}}
"##
            )
        };
        assert_eq!(
            element_lines(&src("v % 8")),
            vec!["scoreboard players add $a.c.$(v0) __d 1".to_string()]
        );
        assert_eq!(
            element_lines(&src("v")),
            vec![
                "execute if score $f0.r0 __d matches 0..7 run scoreboard players add $a.c.$(v0) __d 1"
                    .to_string()
            ]
        );
        assert_eq!(
            element_lines(&src("3")),
            vec!["scoreboard players add $a.c.3 __d 1".to_string()]
        );
    }

    #[test]
    fn fuse_compare_needs_proven_indexes() {
        let src = |guard: &str| {
            format!(
                r##"
var a: [int; 8];
export fn main() {{
    let j = score("#j", "o");
    {guard}
    if a[j] > a[j + 1] {{ run "say x"; }}
}}
"##
            )
        };
        let proven = element_lines(&src("if j < 0 || j >= 7 { return; }"));
        assert_eq!(proven.len(), 1, "{proven:?}");
        assert!(
            proven[0].starts_with("execute if score $a.a.$(v0) __d > $a.a.$(v1) __d run "),
            "{proven:?}"
        );
        let unproven = element_lines(&src(""));
        assert_eq!(unproven.len(), 2, "{unproven:?}");
        assert!(
            unproven.iter().all(|l| l.starts_with("scoreboard players operation $f0.r")),
            "{unproven:?}"
        );
    }

    #[test]
    fn fuse_flag_and_element_copy() {
        let flag = element_lines(
            r##"
var flag: [bool; 8];
export fn main() {
    let i = score("#i", "o") % 8;
    if flag[i] { run "say x"; }
}
"##,
        );
        assert_eq!(flag.len(), 1, "{flag:?}");
        assert!(flag[0].starts_with("execute if score $a.flag.$(v0) __d matches 1 run "));
        let copy = element_lines(
            r##"
var a: [int; 8];
var b: [int; 8];
export fn main() {
    let i = score("#i", "o") % 8;
    let j = score("#j", "o") % 8;
    b[j] = a[i];
}
"##,
        );
        assert_eq!(copy.len(), 1, "{copy:?}");
        assert!(copy[0].starts_with("scoreboard players operation $a.b.$("), "{copy:?}");
        assert!(copy[0].contains(" = $a.a.$("), "{copy:?}");
    }

    #[test]
    fn fuse_stops_at_possible_changes() {
        for between in ["a[j] = 1;", "run \"say x\";", "poke();"] {
            let lines = element_lines(&format!(
                r##"
var a: [int; 8];
export fn poke() {{ a[score("#p", "o") % 8] = 2; run "say p"; }}
export fn main() {{
    let i = score("#i", "o") % 8;
    let j = score("#j", "o") % 8;
    let x = a[i];
    {between}
    score("#x", "o") = x;
}}
"##
            ));
            assert!(
                !lines.iter().any(|l| l.starts_with("scoreboard players operation #x o")),
                "{between}: {lines:?}"
            );
        }
    }
}
