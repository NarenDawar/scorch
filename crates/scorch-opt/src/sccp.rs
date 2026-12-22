use scorch_ir::cfg_utils::remove_unreachable;
use scorch_ir::{BinOp, BlockId, CmpOp, Function, Inst, InstKind, Module, Terminator, Value};
use scorch_sema::arith::{self, ArithOp};
use scorch_syntax::span::{FileId, Span};

use crate::{Pass, count_uses, replace_all_uses};

pub struct Sccp;

impl Pass for Sccp {
    fn name(&self) -> &'static str {
        "sccp"
    }

    fn run(&mut self, m: &mut Module) -> bool {
        let mut changed = false;
        for f in &mut m.funcs {
            if sccp_function(f) {
                changed = true;
            }
        }
        changed
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lat {
    Top,
    Const(i32),
    Bottom,
}

fn combine(a: Lat, b: Lat) -> Lat {
    match (a, b) {
        (Lat::Bottom, _) | (_, Lat::Bottom) => Lat::Bottom,
        (Lat::Top, x) | (x, Lat::Top) => x,
        (Lat::Const(x), Lat::Const(y)) if x == y => Lat::Const(x),
        (Lat::Const(_), Lat::Const(_)) => Lat::Bottom,
    }
}

fn map_bin(op: BinOp) -> ArithOp {
    match op {
        BinOp::Add => ArithOp::Add,
        BinOp::Sub => ArithOp::Sub,
        BinOp::Mul => ArithOp::Mul,
        BinOp::Div => ArithOp::Div,
        BinOp::Rem => ArithOp::Rem,
        BinOp::Min => ArithOp::Min,
        BinOp::Max => ArithOp::Max,
    }
}

fn compare(op: CmpOp, a: i32, b: i32) -> i32 {
    let result = match op {
        CmpOp::Eq => a == b,
        CmpOp::Ne => a != b,
        CmpOp::Lt => a < b,
        CmpOp::Le => a <= b,
        CmpOp::Gt => a > b,
        CmpOp::Ge => a >= b,
    };
    i32::from(result)
}

fn eval_inst(kind: &InstKind, values: &[Lat]) -> Option<Lat> {
    let lat = |v: Value| values[v.0 as usize];
    match kind {
        InstKind::Iconst(n) => Some(Lat::Const(*n)),
        InstKind::Binary(op, a, b) => Some(match (lat(*a), lat(*b)) {
            (Lat::Const(x), Lat::Const(y)) => Lat::Const(arith::apply(map_bin(*op), x, y)),
            (Lat::Bottom, _) | (_, Lat::Bottom) => Lat::Bottom,
            _ => Lat::Top,
        }),
        InstKind::Cmp(op, a, b) => Some(match (lat(*a), lat(*b)) {
            (Lat::Const(x), Lat::Const(y)) => Lat::Const(compare(*op, x, y)),
            (Lat::Bottom, _) | (_, Lat::Bottom) => Lat::Bottom,
            _ => Lat::Top,
        }),
        InstKind::Neg(a) => Some(match lat(*a) {
            Lat::Const(x) => Lat::Const(x.wrapping_neg()),
            Lat::Bottom => Lat::Bottom,
            Lat::Top => Lat::Top,
        }),
        InstKind::Not(a) => Some(match lat(*a) {
            Lat::Const(x) => Lat::Const(1 - x),
            Lat::Bottom => Lat::Bottom,
            Lat::Top => Lat::Top,
        }),
        InstKind::Copy(a) => Some(lat(*a)),
        InstKind::Call(..)
        | InstKind::ScoreLoad { .. }
        | InstKind::ArrayLoad { .. }
        | InstKind::RawTest(_) => Some(Lat::Bottom),
        InstKind::ScoreStore { .. } | InstKind::ArrayStore { .. } | InstKind::RawCmd(_) => None,
    }
}

fn is_volatile(kind: &InstKind) -> bool {
    matches!(
        kind,
        InstKind::Call(..)
            | InstKind::ScoreLoad { .. }
            | InstKind::ScoreStore { .. }
            | InstKind::ArrayLoad { .. }
            | InstKind::ArrayStore { .. }
            | InstKind::RawCmd(_)
            | InstKind::RawTest(_)
    )
}

fn sccp_function(f: &mut Function) -> bool {
    let nb = f.blocks.len();
    if nb == 0 {
        return false;
    }
    let mut values = vec![Lat::Top; f.value_types.len()];
    let mut exec_block = vec![false; nb];
    let mut exec_edge = vec![[false; 2]; nb];
    exec_block[0] = true;
    for &p in &f.blocks[0].params {
        values[p.0 as usize] = Lat::Bottom;
    }

    let mut changed = true;
    while changed {
        changed = false;
        for bi in 0..nb {
            if !exec_block[bi] {
                continue;
            }
            let params = f.blocks[bi].params.clone();
            let mut acc = vec![Lat::Top; params.len()];
            let bid = BlockId(bi as u32);
            for src in 0..nb {
                if !exec_block[src] {
                    continue;
                }
                match &f.blocks[src].term {
                    Terminator::Jump(call) => {
                        if call.block == bid && exec_edge[src][0] {
                            for (i, &arg) in call.args.iter().enumerate() {
                                acc[i] = combine(acc[i], values[arg.0 as usize]);
                            }
                        }
                    }
                    Terminator::Branch { then, els, .. } => {
                        if then.block == bid && exec_edge[src][0] {
                            for (i, &arg) in then.args.iter().enumerate() {
                                acc[i] = combine(acc[i], values[arg.0 as usize]);
                            }
                        }
                        if els.block == bid && exec_edge[src][1] {
                            for (i, &arg) in els.args.iter().enumerate() {
                                acc[i] = combine(acc[i], values[arg.0 as usize]);
                            }
                        }
                    }
                    Terminator::Return(_) | Terminator::Unreachable => {}
                }
            }
            for (&param, lat) in params.iter().zip(acc) {
                let new = combine(values[param.0 as usize], lat);
                if new != values[param.0 as usize] {
                    values[param.0 as usize] = new;
                    changed = true;
                }
            }
            for inst in &f.blocks[bi].insts {
                if let Some(r) = inst.result
                    && let Some(lat) = eval_inst(&inst.kind, &values)
                {
                    let new = combine(values[r.0 as usize], lat);
                    if new != values[r.0 as usize] {
                        values[r.0 as usize] = new;
                        changed = true;
                    }
                }
            }
            let mut mark_edge = |src: usize, slot: usize, target: BlockId| {
                if !exec_edge[src][slot] {
                    exec_edge[src][slot] = true;
                    changed = true;
                }
                let t = target.0 as usize;
                if !exec_block[t] {
                    exec_block[t] = true;
                    changed = true;
                }
            };
            match &f.blocks[bi].term {
                Terminator::Jump(call) => {
                    let target = call.block;
                    mark_edge(bi, 0, target);
                }
                Terminator::Branch { cond, then, els } => {
                    let then_target = then.block;
                    let els_target = els.block;
                    match values[cond.0 as usize] {
                        Lat::Const(n) => {
                            if n != 0 {
                                mark_edge(bi, 0, then_target);
                            } else {
                                mark_edge(bi, 1, els_target);
                            }
                        }
                        Lat::Bottom => {
                            mark_edge(bi, 0, then_target);
                            mark_edge(bi, 1, els_target);
                        }
                        Lat::Top => {}
                    }
                }
                Terminator::Return(_) | Terminator::Unreachable => {}
            }
        }
    }

    let mut changed = false;

    for (bi, block) in f.blocks.iter_mut().enumerate() {
        if !exec_block[bi] {
            continue;
        }
        let replacement = match &block.term {
            Terminator::Branch { cond, then, els } => match values[cond.0 as usize] {
                Lat::Const(n) => Some(if n != 0 { then.clone() } else { els.clone() }),
                _ => None,
            },
            _ => None,
        };
        if let Some(call) = replacement {
            block.term = Terminator::Jump(call);
            changed = true;
        }
    }

    for (bi, block) in f.blocks.iter_mut().enumerate() {
        if !exec_block[bi] {
            continue;
        }
        for inst in &mut block.insts {
            let Some(r) = inst.result else {
                continue;
            };
            let Lat::Const(n) = values[r.0 as usize] else {
                continue;
            };
            if is_volatile(&inst.kind) || matches!(inst.kind, InstKind::Iconst(m) if m == n) {
                continue;
            }
            inst.kind = InstKind::Iconst(n);
            changed = true;
        }
    }

    for (bi, block) in f.blocks.iter_mut().enumerate() {
        if !exec_block[bi] && !matches!(block.term, Terminator::Unreachable) {
            block.term = Terminator::Unreachable;
            changed = true;
        }
    }

    let uses = count_uses(f);
    let mut guards: Vec<(usize, Value, i32, scorch_sema::Ty)> = Vec::new();
    for (bi, block) in f.blocks.iter().enumerate() {
        if !exec_block[bi] {
            continue;
        }
        for &param in &block.params {
            if uses.get(&param).copied().unwrap_or(0) == 0 {
                continue;
            }
            if let Lat::Const(n) = values[param.0 as usize] {
                guards.push((bi, param, n, f.value_types[param.0 as usize]));
            }
        }
    }
    if !guards.is_empty() {
        changed = true;
        let mut inserted = vec![Vec::new(); nb];
        let span = Span {
            file: FileId(0),
            start: 0,
            end: 0,
        };
        for (bi, param, n, ty) in guards {
            let new = Value(f.value_types.len() as u32);
            f.value_types.push(ty);
            inserted[bi].push(Inst {
                result: Some(new),
                kind: InstKind::Iconst(n),
                span,
            });
            replace_all_uses(f, param, new);
        }
        for (bi, mut new_insts) in inserted.into_iter().enumerate() {
            if !new_insts.is_empty() {
                new_insts.append(&mut f.blocks[bi].insts);
                f.blocks[bi].insts = new_insts;
            }
        }
    }

    if remove_unreachable(f) {
        changed = true;
    }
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

    fn sccp_src(src: &str) -> (bool, String, String) {
        let before = compile(src);
        let mut after = before.clone();
        let mut pass = Sccp;
        let changed = pass.run(&mut after);
        assert_eq!(verify(&after), Ok(()));
        assert_eq!(run_all(&before), run_all(&after));
        let before = print_module(&before);
        let after = print_module(&after);
        (changed, before, after)
    }

    #[test]
    fn sccp_loop_invariant_constant() {
        let (changed, before, after) = sccp_src(
            r#"
fn f() -> int {
    var x = 7;
    var i = 0;
    while i < 3 {
        x = 7;
        i += 1;
    }
    return x;
}
"#,
        );
        assert!(changed);
        insta::assert_snapshot!(
            "sccp_loop_invariant_constant",
            before_after(&before, &after)
        );
    }

    #[test]
    fn sccp_dead_branch() {
        let (changed, before, after) = sccp_src(
            r##"
fn f() {
    if 1 > 2 {
        score("#a", "o") = 1;
    }
}
"##,
        );
        assert!(changed);
        insta::assert_snapshot!("sccp_dead_branch", before_after(&before, &after));
    }

    #[test]
    fn sccp_keeps_score_load_unknown() {
        let (changed, before, after) = sccp_src(
            r##"
fn f() -> int {
    let x = score("#a", "o");
    if x > 5 {
        return 1;
    }
    return x + 1;
}
"##,
        );
        assert!(!changed);
        insta::assert_snapshot!(
            "sccp_keeps_score_load_unknown",
            before_after(&before, &after)
        );
    }
}
