use std::collections::{BTreeMap, BTreeSet};

use scorch_ir::callgraph::{is_recursive_call, scc_ids};
use scorch_ir::ir::{
    BinOp, BlockCall, BlockId, CmpOp, Function, Inst, InstKind, Module, Terminator, Value,
};
use scorch_sema::{ArrayInfo, FuncId};
use scorch_syntax::span::{SourceMap, Span};

use crate::liveness::Liveness;
use crate::macros::{self, MacroCall, RawText};
use crate::names::Names;

type Lowered = BTreeMap<String, Vec<String>>;

pub fn lower_module(m: &Module, names: &Names, map: &SourceMap) -> Lowered {
    let scc = scc_ids(m);
    lower_module_with_scc(m, names, map, &scc)
}

pub(crate) fn lower_module_with_scc(
    m: &Module,
    names: &Names,
    map: &SourceMap,
    scc: &[Option<usize>],
) -> Lowered {
    let mut out = Lowered::new();
    let obj = names.objective();
    for (fi, func) in m.funcs.iter().enumerate() {
        let f = FuncId(fi as u32);
        let live = Liveness::compute(func);
        let consts = macros::const_values(func);
        let mut macro_next = 0u32;
        let mut edge_next = 0u32;
        for (bi, block) in func.blocks.iter().enumerate() {
            let mut lines = Vec::new();
            let mut last: Option<(String, u32)> = None;
            if bi == 0 {
                for (i, v) in block.params.iter().enumerate() {
                    copy(&mut lines, &obj, &names.value(f, *v), &names.param(f, i));
                }
            }
            for (ii, inst) in block.insts.iter().enumerate() {
                emit_comment(map, &mut last, inst.span, &mut lines);
                lower_inst(
                    inst,
                    BlockId(bi as u32),
                    ii,
                    &live,
                    scc,
                    f,
                    &obj,
                    names,
                    &consts,
                    &m.arrays,
                    &mut macro_next,
                    &mut out,
                    &mut lines,
                );
            }
            if let Some(inst) = block.insts.last() {
                emit_comment(map, &mut last, inst.span, &mut lines);
            }
            lower_term(
                &block.term,
                func,
                f,
                &obj,
                names,
                &mut out,
                &mut edge_next,
                &mut lines,
            );
            out.insert(names.block_fn(f, BlockId(bi as u32)), lines);
        }
    }
    out
}

pub(crate) fn module_has_recursive_call(m: &Module, scc: &[Option<usize>]) -> bool {
    m.funcs.iter().enumerate().any(|(fi, f)| {
        f.blocks.iter().any(|block| {
            block.insts.iter().any(|inst| match &inst.kind {
                InstKind::Call(callee, _) => {
                    is_recursive_call(scc, FuncId(fi as u32), *callee)
                }
                _ => false,
            })
        })
    })
}

pub(crate) fn storage_id(obj: &str) -> String {
    format!("{}:__", obj.strip_prefix("__").unwrap_or(obj))
}

pub(crate) fn emit_save(out: &mut Vec<String>, obj: &str, holders: &[String]) {
    if holders.is_empty() {
        return;
    }
    let storage = storage_id(obj);
    out.push(format!("data modify storage {storage} s append value {{}}"));
    for (k, holder) in holders.iter().enumerate() {
        out.push(format!(
            "execute store result storage {storage} s[-1].h{k} int 1 run scoreboard players get {holder} {obj}"
        ));
    }
}

pub(crate) fn emit_restore(out: &mut Vec<String>, obj: &str, holders: &[String]) {
    if holders.is_empty() {
        return;
    }
    let storage = storage_id(obj);
    for (k, holder) in holders.iter().enumerate() {
        out.push(format!(
            "execute store result score {holder} {obj} run data get storage {storage} s[-1].h{k}"
        ));
    }
    out.push(format!("data remove storage {storage} s[-1]"));
}

fn emit_comment(
    map: &SourceMap,
    last: &mut Option<(String, u32)>,
    span: Span,
    out: &mut Vec<String>,
) {
    let loc = map.line_of(span);
    if last.as_ref() != Some(&loc) {
        out.push(format!("# {}:{}", loc.0, loc.1));
        *last = Some(loc);
    }
}

fn copy(out: &mut Vec<String>, obj: &str, dest: &str, src: &str) {
    out.push(format!(
        "scoreboard players operation {dest} {obj} = {src} {obj}"
    ));
}

#[allow(clippy::too_many_arguments)]
fn lower_inst(
    inst: &Inst,
    block: BlockId,
    index: usize,
    live: &Liveness,
    scc: &[Option<usize>],
    f: FuncId,
    obj: &str,
    names: &Names,
    consts: &BTreeMap<Value, i32>,
    arrays: &[ArrayInfo],
    macro_next: &mut u32,
    out_map: &mut Lowered,
    out: &mut Vec<String>,
) {
    let res = inst.result.map(|v| names.value(f, v));
    match &inst.kind {
        InstKind::Iconst(n) => {
            if let Some(v) = res {
                out.push(format!("scoreboard players set {v} {obj} {n}"));
            }
        }
        InstKind::Binary(op, a, b) => {
            if let Some(v) = res {
                let a = names.value(f, *a);
                let b = names.value(f, *b);
                copy(out, obj, &v, &a);
                out.push(format!(
                    "scoreboard players operation {v} {obj} {} {b} {obj}",
                    bin_op(*op)
                ));
            }
        }
        InstKind::Neg(a) => {
            if let Some(v) = res {
                let a = names.value(f, *a);
                out.push(format!("scoreboard players set {v} {obj} 0"));
                out.push(format!(
                    "scoreboard players operation {v} {obj} -= {a} {obj}"
                ));
            }
        }
        InstKind::Cmp(op, a, b) => {
            if let Some(v) = res {
                let a = names.value(f, *a);
                let b = names.value(f, *b);
                let cond = match op {
                    CmpOp::Ne => format!("unless score {a} {obj} = {b} {obj}"),
                    CmpOp::Eq => format!("if score {a} {obj} = {b} {obj}"),
                    CmpOp::Lt => format!("if score {a} {obj} < {b} {obj}"),
                    CmpOp::Le => format!("if score {a} {obj} <= {b} {obj}"),
                    CmpOp::Gt => format!("if score {a} {obj} > {b} {obj}"),
                    CmpOp::Ge => format!("if score {a} {obj} >= {b} {obj}"),
                };
                out.push(format!("execute store success score {v} {obj} {cond}"));
            }
        }
        InstKind::Not(a) => {
            if let Some(v) = res {
                let a = names.value(f, *a);
                out.push(format!(
                    "execute store success score {v} {obj} if score {a} {obj} matches 0"
                ));
            }
        }
        InstKind::Copy(a) => {
            if let Some(v) = res {
                let a = names.value(f, *a);
                copy(out, obj, &v, &a);
            }
        }
        InstKind::Call(callee, args) => {
            if is_recursive_call(scc, f, *callee) {
                let saved: Vec<String> = live
                    .live_after(block, index)
                    .into_iter()
                    .filter(|v| Some(*v) != inst.result)
                    .map(|v| names.value(f, v))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                emit_save(out, obj, &saved);
                let pairs: Vec<(String, String)> = args
                    .iter()
                    .enumerate()
                    .map(|(i, arg)| {
                        (names.param(*callee, i), names.value(f, *arg))
                    })
                    .collect();
                emit_parallel_copy(f, obj, names, &pairs, out);
                out.push(format!(
                    "function {}",
                    names.block_fn(*callee, BlockId(0))
                ));
                if let Some(v) = res {
                    copy(out, obj, &v, &names.ret(*callee));
                }
                emit_restore(out, obj, &saved);
            } else {
                for (i, arg) in args.iter().enumerate() {
                    let p = names.param(*callee, i);
                    let a = names.value(f, *arg);
                    copy(out, obj, &p, &a);
                }
                out.push(format!(
                    "function {}",
                    names.block_fn(*callee, BlockId(0))
                ));
                if let Some(v) = res {
                    copy(out, obj, &v, &names.ret(*callee));
                }
            }
        }
        InstKind::ScoreLoad { holder, obj: target } => {
            if let Some(v) = res {
                out.push(format!(
                    "scoreboard players operation {v} {obj} = {holder} {target}"
                ));
            }
        }
        InstKind::ScoreStore {
            holder,
            obj: target,
            value,
        } => {
            let val = names.value(f, *value);
            out.push(format!(
                "scoreboard players operation {holder} {target} = {val} {obj}"
            ));
        }
        InstKind::ArrayLoad {
            array,
            index,
            in_bounds: _,
        } => {
            if let Some(v) = res {
                let info = &arrays[array.0 as usize];
                if let Some(&c) = consts.get(index) {
                    if c >= 0 && (c as u32) < info.len {
                        let elem = Names::element(&info.name, c);
                        out.push(format!(
                            "scoreboard players operation {v} {obj} = {elem} {obj}"
                        ));
                    } else {
                        out.push(format!("scoreboard players set {v} {obj} 0"));
                    }
                } else {
                    let index_holder = names.value(f, *index);
                    let template = format!(
                        "scoreboard players operation {v} {obj} = $a.{}.$(v0) {obj}",
                        info.name
                    );
                    let emitted = macros::emit_macro_call(
                        names,
                        f,
                        obj,
                        macro_next,
                        &[index_holder],
                        &template,
                        MacroCall::Cmd,
                        out,
                    );
                    out_map.insert(emitted.loc, vec![emitted.file_line]);
                }
            }
        }
        InstKind::ArrayStore {
            array,
            index,
            value,
            in_bounds,
        } => {
            let info = &arrays[array.0 as usize];
            if let Some(&c) = consts.get(index) {
                if c >= 0 && (c as u32) < info.len {
                    let elem = Names::element(&info.name, c);
                    if let Some(&cv) = consts.get(value) {
                        out.push(format!("scoreboard players set {elem} {obj} {cv}"));
                    } else {
                        let val = names.value(f, *value);
                        out.push(format!(
                            "scoreboard players operation {elem} {obj} = {val} {obj}"
                        ));
                    }
                }
            } else {
                let index_holder = names.value(f, *index);
                let body = if let Some(&cv) = consts.get(value) {
                    format!(
                        "scoreboard players set $a.{}.$(v0) {obj} {cv}",
                        info.name
                    )
                } else {
                    let val = names.value(f, *value);
                    format!(
                        "scoreboard players operation $a.{}.$(v0) {obj} = {val} {obj}",
                        info.name
                    )
                };
                let template = if *in_bounds {
                    body
                } else {
                    format!(
                        "execute if score {index_holder} {obj} matches 0..{} run {body}",
                        info.len - 1
                    )
                };
                let emitted = macros::emit_macro_call(
                    names,
                    f,
                    obj,
                    macro_next,
                    &[index_holder],
                    &template,
                    MacroCall::Cmd,
                    out,
                );
                out_map.insert(emitted.loc, vec![emitted.file_line]);
            }
        }
        InstKind::RawCmd(parts) => match macros::resolve_raw(parts, consts) {
            RawText::Plain(text) => out.push(text),
            RawText::Macro { values, template } => {
                let holders: Vec<String> =
                    values.iter().map(|&v| names.value(f, v)).collect();
                let emitted = macros::emit_macro_call(
                    names,
                    f,
                    obj,
                    macro_next,
                    &holders,
                    &template,
                    MacroCall::Cmd,
                    out,
                );
                out_map.insert(emitted.loc, vec![emitted.file_line]);
            }
        },
        InstKind::RawTest(parts) => {
            if let Some(v) = res {
                match macros::resolve_raw(parts, consts) {
                    RawText::Plain(text) => {
                        out.push(format!("execute store success score {v} {obj} if {text}"));
                    }
                    RawText::Macro { values, template } => {
                        let holders: Vec<String> =
                            values.iter().map(|&v| names.value(f, v)).collect();
                        let emitted = macros::emit_macro_call(
                            names,
                            f,
                            obj,
                            macro_next,
                            &holders,
                            &template,
                            MacroCall::Test { dest: &v },
                            out,
                        );
                        out_map.insert(emitted.loc, vec![emitted.file_line]);
                    }
                }
            }
        }
    }
}

fn bin_op(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+=",
        BinOp::Sub => "-=",
        BinOp::Mul => "*=",
        BinOp::Div => "/=",
        BinOp::Rem => "%=",
        BinOp::Min => "<",
        BinOp::Max => ">",
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_term(
    term: &Terminator,
    func: &Function,
    f: FuncId,
    obj: &str,
    names: &Names,
    out_map: &mut Lowered,
    edge_next: &mut u32,
    out: &mut Vec<String>,
) {
    match term {
        Terminator::Jump(call) => {
            copy_block_args(func, f, obj, names, call, out);
            out.push(format!("function {}", names.block_fn(f, call.block)));
        }
        Terminator::Branch { cond, then, els } => {
            let then_name = edge_target(func, f, obj, names, then, out_map, edge_next);
            let els_name = edge_target(func, f, obj, names, els, out_map, edge_next);
            let c = names.value(f, *cond);
            out.push(format!(
                "execute if score {c} {obj} matches 1 run return run function {then_name}"
            ));
            out.push(format!("function {els_name}"));
        }
        Terminator::Return(Some(v)) => {
            let v = names.value(f, *v);
            copy(out, obj, &names.ret(f), &v);
        }
        Terminator::Return(None) | Terminator::Unreachable => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn edge_target(
    func: &Function,
    f: FuncId,
    obj: &str,
    names: &Names,
    call: &BlockCall,
    out_map: &mut Lowered,
    edge_next: &mut u32,
) -> String {
    if call.args.is_empty() {
        return names.block_fn(f, call.block);
    }
    let name = names.edge_fn(f, *edge_next);
    *edge_next += 1;
    let mut lines = Vec::new();
    copy_block_args(func, f, obj, names, call, &mut lines);
    lines.push(format!("function {}", names.block_fn(f, call.block)));
    out_map.insert(name.clone(), lines);
    name
}

fn copy_block_args(
    func: &Function,
    f: FuncId,
    obj: &str,
    names: &Names,
    call: &BlockCall,
    out: &mut Vec<String>,
) {
    let target = &func.blocks[call.block.0 as usize];
    let pairs: Vec<(String, String)> = call
        .args
        .iter()
        .zip(target.params.iter())
        .map(|(arg, param)| (names.value(f, *param), names.value(f, *arg)))
        .collect();
    emit_parallel_copy(f, obj, names, &pairs, out);
}

pub(crate) fn emit_parallel_copy(
    f: FuncId,
    obj: &str,
    names: &Names,
    pairs: &[(String, String)],
    out: &mut Vec<String>,
) {
    let copies: Vec<&(String, String)> = pairs.iter().filter(|(d, s)| d != s).collect();
    let mut temps: Vec<Option<u32>> = Vec::with_capacity(copies.len());
    let mut next_temp = 0u32;
    for (i, (_, src)) in copies.iter().enumerate() {
        let conflict = copies[..i].iter().any(|(dest, _)| dest == src);
        if conflict {
            temps.push(Some(next_temp));
            next_temp += 1;
        } else {
            temps.push(None);
        }
    }
    if next_temp > 0 {
        for (i, pair) in copies.iter().enumerate() {
            if let Some(k) = temps[i] {
                copy(out, obj, &names.temp(f, k), &pair.1);
            }
        }
    }
    for (i, pair) in copies.iter().enumerate() {
        match temps[i] {
            Some(k) => copy(out, obj, &pair.0, &names.temp(f, k)),
            None => copy(out, obj, &pair.0, &pair.1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use scorch_syntax::lexer;
    use scorch_syntax::parser;
    use scorch_syntax::span::SourceMap;

    const NS: &str = "d";

    fn compile(src: &str) -> BTreeMap<String, Vec<String>> {
        let mut map = SourceMap::default();
        let file = map.add(PathBuf::from("main.sco"), src.to_string());
        let tokens = lexer::lex(file, src).expect("lex");
        let mut next_id = 0u32;
        let ast = parser::parse_file(file, &tokens, &mut next_id).expect("parse");
        let files = vec![ast];
        let sema = scorch_sema::analyze(&files).expect("sema");
        let module = scorch_ir::build::build_module(&files, &sema);
        assert_eq!(scorch_ir::verify::verify(&module), Ok(()));
        let names = Names::new(NS, &module);
        lower_module(&module, &names, &map)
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

    fn comments(out: &BTreeMap<String, Vec<String>>) -> Vec<String> {
        out.values()
            .flatten()
            .filter(|line| line.starts_with('#'))
            .cloned()
            .collect()
    }

    #[test]
    fn lowers_sum_squares() {
        let src = r#"
fn sum_squares(n: int) -> int {
    var total = 0;
    for i in 0..n { total += i * i; }
    return total;
}
"#;
        let out = compile(src);
        insta::assert_snapshot!(render(&out));
    }

    #[test]
    fn edge_function_for_branch_args() {
        let src = r#"
fn both(a: bool, b: bool) -> bool {
    return a && b;
}
"#;
        let out = compile(src);
        insta::assert_snapshot!(render(&out));
    }

    #[test]
    fn parallel_copy_swap() {
        let src = r#"
fn swap(n: int) -> int {
    var a = 0;
    var b = 1;
    var i = 0;
    while i < n {
        let t = a;
        a = b;
        b = t;
        i += 1;
    }
    return a;
}
"#;
        let out = compile(src);
        insta::assert_snapshot!(render(&out));
    }

    #[test]
    fn exported_names() {
        let src = r#"
export fn main() -> int {
    return 42;
}
"#;
        let out = compile(src);
        assert!(out.contains_key("d:main"));
        assert!(!out.contains_key("d:__/f0/b0"));
        let ret_lines: Vec<&String> = out["d:main"]
            .iter()
            .filter(|line| line.contains("$main.ret"))
            .collect();
        assert_eq!(ret_lines.len(), 1);
        assert!(!out["d:main"].iter().any(|line| line.contains("$f0.ret")));
    }

    #[test]
    fn line_comments() {
        let src = r#"
fn f(a: int) -> int {
    let x = a + 1;
    let y = x * 2; let z = y - 3;
    let w = z + 1;
    return w;
}
"#;
        let out = compile(src);
        insta::assert_snapshot!(render(&out));
        assert_eq!(
            comments(&out),
            vec![
                "# main.sco:3".to_string(),
                "# main.sco:4".to_string(),
                "# main.sco:5".to_string(),
            ]
        );
    }

    #[test]
    fn interp_literal_braces_verbatim() {
        let src = r#"
fn f() {
    run "tellraw @a {\"text\":\"hi\"}";
    run "data merge storage t:x {Count:1b}";
}
"#;
        let out = compile(src);
        insta::assert_snapshot!(render(&out));
    }

    #[test]
    fn macro_constant_splice() {
        let src = r#"
const W: int = 7;
fn f() {
    run "say {W}";
}
"#;
        let out = compile(src);
        assert!(!out.keys().any(|k| k.contains("/m")), "{out:?}");
        assert!(out.values().flatten().any(|l| l == "say 7"), "{out:?}");
        insta::assert_snapshot!("macro_constant_splice", render(&out));
    }

    #[test]
    fn macro_calls_one_and_two_values() {
        let src = r#"
fn one(a: int) {
    run "say {a}";
}
fn two(a: int, b: int) {
    run "tp @s {a} 64 {b} {a}";
}
"#;
        let out = compile(src);
        assert_eq!(out["d:__/f0/m0"], vec!["$say $(v0)".to_string()]);
        assert_eq!(
            out["d:__/f1/m0"],
            vec!["$tp @s $(v0) 64 $(v1) $(v0)".to_string()]
        );
        let one_stores = out["d:__/f0/b0"]
            .iter()
            .filter(|l| l.contains("storage d:__ m.v"))
            .count();
        let two_stores = out["d:__/f1/b0"]
            .iter()
            .filter(|l| l.contains("storage d:__ m.v"))
            .count();
        assert_eq!(one_stores, 1, "{out:?}");
        assert_eq!(two_stores, 2, "{out:?}");
        insta::assert_snapshot!("macro_calls_one_and_two_values", render(&out));
    }

    #[test]
    fn macro_test_call_lines() {
        let src = r#"
fn f(n: int) {
    if test("score #k res matches {n}") {
        run "say 1";
    }
}
"#;
        let out = compile(src);
        assert_eq!(
            out["d:__/f0/m0"],
            vec!["$return run execute if score #k res matches $(v0)".to_string()]
        );
        assert!(
            out.values().flatten().any(|l| {
                l.starts_with("execute store result score $f0.")
                    && l.ends_with("run function d:__/f0/m0 with storage d:__ m")
            }),
            "{out:?}"
        );
    }
}
