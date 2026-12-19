use scorch_ir::cfg_utils::{predecessors, remove_unreachable};
use scorch_ir::{BlockId, Function, Module, Terminator};

use crate::{Pass, const_map, replace_all_uses};

pub struct SimplifyCfg;

impl Pass for SimplifyCfg {
    fn name(&self) -> &'static str {
        "simplify_cfg"
    }

    fn run(&mut self, m: &mut Module) -> bool {
        let mut changed = false;
        for f in &mut m.funcs {
            if simplify_function(f) {
                changed = true;
            }
        }
        changed
    }
}

fn fold_branches(f: &mut Function) -> bool {
    let consts = const_map(f);
    let mut changed = false;
    for block in &mut f.blocks {
        let replacement = match &block.term {
            Terminator::Branch { cond, then, els } => {
                if let Some(&n) = consts.get(cond) {
                    Some(if n != 0 { then.clone() } else { els.clone() })
                } else if then == els {
                    Some(then.clone())
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(call) = replacement {
            block.term = Terminator::Jump(call);
            changed = true;
        }
    }
    changed
}

fn merge_blocks(f: &mut Function) -> bool {
    let mut changed = false;
    loop {
        let preds = predecessors(f);
        let candidate = (1..f.blocks.len()).find_map(|b| {
            if preds[b].len() != 1 {
                return None;
            }
            let a = preds[b][0].0 as usize;
            if a == b {
                return None;
            }
            match &f.blocks[a].term {
                Terminator::Jump(call) if call.block == BlockId(b as u32) => Some((a, b)),
                _ => None,
            }
        });
        let Some((a, b)) = candidate else {
            return changed;
        };
        let args = match &f.blocks[a].term {
            Terminator::Jump(call) => call.args.clone(),
            _ => unreachable!(),
        };
        let params = f.blocks[b].params.clone();
        for (&param, &arg) in params.iter().zip(&args) {
            replace_all_uses(f, param, arg);
        }
        let insts = std::mem::take(&mut f.blocks[b].insts);
        f.blocks[a].insts.extend(insts);
        f.blocks[a].term = f.blocks[b].term.clone();
        f.blocks[b].term = Terminator::Unreachable;
        remove_unreachable(f);
        changed = true;
    }
}

fn thread_jumps(f: &mut Function) -> bool {
    let mut changed = false;
    loop {
        let candidate = (1..f.blocks.len()).find_map(|e| {
            let block = &f.blocks[e];
            if !block.params.is_empty() || !block.insts.is_empty() {
                return None;
            }
            match &block.term {
                Terminator::Jump(call) if call.block != BlockId(e as u32) => {
                    Some((e, call.clone()))
                }
                _ => None,
            }
        });
        let Some((e, target)) = candidate else {
            return changed;
        };
        let from = BlockId(e as u32);
        for block in &mut f.blocks {
            match &mut block.term {
                Terminator::Jump(call) => {
                    if call.block == from {
                        *call = target.clone();
                    }
                }
                Terminator::Branch { then, els, .. } => {
                    if then.block == from {
                        *then = target.clone();
                    }
                    if els.block == from {
                        *els = target.clone();
                    }
                }
                Terminator::Return(_) | Terminator::Unreachable => {}
            }
        }
        remove_unreachable(f);
        changed = true;
    }
}

fn simplify_function(f: &mut Function) -> bool {
    let mut changed = fold_branches(f);
    changed |= remove_unreachable(f);
    changed |= merge_blocks(f);
    changed |= thread_jumps(f);
    changed
}

#[cfg(test)]
mod tests {
    use scorch_ir::interp::{Env, InterpError, call};
    use scorch_ir::verify::verify;
    use scorch_sema::FuncId;

    use crate::Pass;
    use crate::test_support::{before_after, compile, print_module};

    use super::*;

    fn run_all(m: &Module) -> Vec<Result<Option<i32>, InterpError>> {
        let mut results = Vec::new();
        for (index, func) in m.funcs.iter().enumerate() {
            let mut env = Env::new(1_000_000);
            let args = vec![0; func.blocks[0].params.len()];
            results.push(call(m, FuncId(index as u32), &args, &mut env));
        }
        results
    }

    fn check_equiv(before: &Module, after: &Module) {
        assert_eq!(verify(after), Ok(()));
        assert_eq!(run_all(before), run_all(after));
    }

    fn cfg_src(src: &str) -> (bool, String, String) {
        let before = compile(src);
        let mut after = before.clone();
        let mut pass = SimplifyCfg;
        let changed = pass.run(&mut after);
        check_equiv(&before, &after);
        let before = print_module(&before);
        let after = print_module(&after);
        (changed, before, after)
    }

    #[test]
    fn fold_constant_branch() {
        let (changed, before, after) = cfg_src(
            r#"
fn f() -> int {
    if true {
        return 1;
    } else {
        return 2;
    }
}
"#,
        );
        assert!(changed);
        insta::assert_snapshot!("fold_constant_branch", before_after(&before, &after));
    }

    #[test]
    fn remove_unreachable_after_fold() {
        let (changed, before, after) = cfg_src(
            r#"
fn f() -> int {
    if false {
        return 1;
    }
    return 2;
}
"#,
        );
        assert!(changed);
        insta::assert_snapshot!(
            "remove_unreachable_after_fold",
            before_after(&before, &after)
        );
    }

    #[test]
    fn merge_straight_line() {
        let (changed, before, after) = cfg_src(
            r#"
fn f() -> int {
    if true {
        let x = 1;
        return x + 2;
    }
    return 0;
}
"#,
        );
        assert!(changed);
        insta::assert_snapshot!("merge_straight_line", before_after(&before, &after));
    }

    #[test]
    fn thread_empty_jump() {
        let (changed, before, after) = cfg_src(
            r#"
fn f(c: bool) -> int {
    var x = 0;
    if c {
    } else {
        x = 1;
    }
    return x;
}
"#,
        );
        assert!(changed);
        insta::assert_snapshot!("thread_empty_jump", before_after(&before, &after));
    }
}
