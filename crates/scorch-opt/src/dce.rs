use scorch_ir::{Function, InstKind, Module, Terminator};

use crate::{Pass, count_uses, purity::pure_functions};

pub struct Dce;

impl Pass for Dce {
    fn name(&self) -> &'static str {
        "dce"
    }

    fn run(&mut self, m: &mut Module) -> bool {
        let pure = pure_functions(m);
        let mut changed = false;
        for f in &mut m.funcs {
            if dce_function(f, &pure) {
                changed = true;
            }
        }
        changed
    }
}

fn is_volatile(kind: &InstKind, pure: &[bool]) -> bool {
    match kind {
        InstKind::ScoreLoad { .. }
        | InstKind::ScoreStore { .. }
        | InstKind::ArrayStore { .. }
        | InstKind::RawCmd(_)
        | InstKind::RawTest(_) => true,
        InstKind::Call(fid, _) => !pure.get(fid.0 as usize).copied().unwrap_or(false),
        _ => false,
    }
}

fn dce_function(f: &mut Function, pure: &[bool]) -> bool {
    let mut changed = false;
    loop {
        let uses = count_uses(f);
        let mut progressed = false;
        for block in &mut f.blocks {
            if let Some(idx) = block.insts.iter().position(|inst| {
                if is_volatile(&inst.kind, pure) {
                    return false;
                }
                match inst.result {
                    Some(r) => uses.get(&r).copied().unwrap_or(0) == 0,
                    None => true,
                }
            }) {
                block.insts.remove(idx);
                progressed = true;
                changed = true;
                break;
            }
        }
        if progressed {
            continue;
        }
        let mut removed_param = false;
        for bi in 1..f.blocks.len() {
            let Some(pi) = f.blocks[bi]
                .params
                .iter()
                .position(|p| uses.get(p).copied().unwrap_or(0) == 0)
            else {
                continue;
            };
            f.blocks[bi].params.remove(pi);
            for block in &mut f.blocks {
                match &mut block.term {
                    Terminator::Jump(call) => {
                        if call.block.0 as usize == bi {
                            call.args.remove(pi);
                        }
                    }
                    Terminator::Branch { then, els, .. } => {
                        if then.block.0 as usize == bi {
                            then.args.remove(pi);
                        }
                        if els.block.0 as usize == bi {
                            els.args.remove(pi);
                        }
                    }
                    Terminator::Return(_) | Terminator::Unreachable => {}
                }
            }
            removed_param = true;
            changed = true;
            break;
        }
        if removed_param {
            continue;
        }
        return changed;
    }
}

#[cfg(test)]
mod tests {
    use crate::Pass;
    use crate::test_support::{before_after, compile, print_module};

    use super::*;

    fn dce_src(src: &str) -> (bool, String, String) {
        let mut m = compile(src);
        let before = print_module(&m);
        let mut pass = Dce;
        let changed = pass.run(&mut m);
        let after = print_module(&m);
        (changed, before, after)
    }

    #[test]
    fn dce_keeps_score_store_and_raw() {
        let (changed, before, after) = dce_src(
            r##"
fn f() {
    score("#a", "o") = 1;
    run "say hi";
    let x = score("#a", "o");
    let y = test("entity @s");
}
"##,
        );
        assert!(!changed);
        insta::assert_snapshot!(
            "dce_keeps_score_store_and_raw",
            before_after(&before, &after)
        );
    }

    #[test]
    fn dce_removes_pure_call() {
        let (changed, before, after) = dce_src(
            r#"
fn pure(x: int) -> int {
    return x + 1;
}

fn side() {
}

fn f() -> int {
    let x = pure(2);
    side();
    return 0;
}
"#,
        );
        assert!(changed);
        insta::assert_snapshot!("dce_removes_pure_call", before_after(&before, &after));
    }

    #[test]
    fn dce_keeps_impure_call() {
        let (changed, before, after) = dce_src(
            r##"
fn impure() -> int {
    score("#a", "o") = 1;
    return 2;
}

fn f() {
    let x = impure();
}
"##,
        );
        assert!(!changed);
        insta::assert_snapshot!("dce_keeps_impure_call", before_after(&before, &after));
    }

    #[test]
    fn dce_drops_unused_block_param() {
        let (changed, before, after) = dce_src(
            r#"
fn f(c: bool) -> int {
    var x = 0;
    if c {
        x = 1;
    } else {
        x = 2;
    }
    let y = x + 1;
    return 0;
}
"#,
        );
        assert!(changed);
        insta::assert_snapshot!(
            "dce_drops_unused_block_param",
            before_after(&before, &after)
        );
    }

    #[test]
    fn dce_removes_unused_array_load_keeps_store() {
        let mut m = compile(
            r#"
var a: [int; 2];
fn f() {
    let x = a[0];
    a[1] = 2;
}
"#,
        );
        let mut pass = Dce;
        assert!(pass.run(&mut m));
        let f = m.funcs.iter().find(|f| f.name == "f").expect("f");
        let kinds: Vec<&InstKind> = f
            .blocks
            .iter()
            .flat_map(|b| &b.insts)
            .map(|i| &i.kind)
            .collect();
        assert!(
            !kinds
                .iter()
                .any(|k| matches!(k, InstKind::ArrayLoad { .. })),
            "unused array load should be removed"
        );
        assert!(
            kinds
                .iter()
                .any(|k| matches!(k, InstKind::ArrayStore { .. })),
            "array store must stay"
        );
    }

    #[test]
    fn dce_keeps_call_that_only_stores_array() {
        let mut m = compile(
            r#"
var a: [int; 2];
fn set() {
    a[0] = 1;
}
fn f() {
    set();
}
"#,
        );
        let mut pass = Dce;
        assert!(!pass.run(&mut m));
        let f = m.funcs.iter().find(|f| f.name == "f").expect("f");
        assert!(
            f.blocks
                .iter()
                .flat_map(|b| &b.insts)
                .any(|i| matches!(i.kind, InstKind::Call(..))),
            "call to array-writing function must stay"
        );
    }
}
