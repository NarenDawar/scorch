use scorch_ir::{BinOp, CmpOp, Function, InstKind, Module};
use scorch_sema::arith::{self, ArithOp};

use crate::{Pass, const_map};

pub struct Fold;

impl Pass for Fold {
    fn name(&self) -> &'static str {
        "fold"
    }

    fn run(&mut self, m: &mut Module) -> bool {
        let mut changed = false;
        for f in &mut m.funcs {
            if fold_function(f) {
                changed = true;
            }
        }
        changed
    }
}

fn fold_function(f: &mut Function) -> bool {
    let mut any = false;
    loop {
        let consts = const_map(f);
        let mut changed = false;
        for block in &mut f.blocks {
            for inst in &mut block.insts {
                if inst.result.is_none() {
                    continue;
                }
                let folded = match &inst.kind {
                    InstKind::Binary(op, a, b) => match (consts.get(a), consts.get(b)) {
                        (Some(&x), Some(&y)) => {
                            Some(InstKind::Iconst(arith::apply(map_bin(*op), x, y)))
                        }
                        _ => None,
                    },
                    InstKind::Cmp(op, a, b) => match (consts.get(a), consts.get(b)) {
                        (Some(&x), Some(&y)) => Some(InstKind::Iconst(compare(*op, x, y))),
                        _ => None,
                    },
                    InstKind::Neg(a) => consts
                        .get(a)
                        .map(|&x| InstKind::Iconst(x.wrapping_neg())),
                    InstKind::Not(a) => consts.get(a).map(|&x| InstKind::Iconst(1 - x)),
                    _ => None,
                };
                if let Some(kind) = folded {
                    inst.kind = kind;
                    changed = true;
                }
            }
        }
        if !changed {
            return any;
        }
        any = true;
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

#[cfg(test)]
mod tests {
    use crate::Pass;
    use crate::test_support::{before_after, compile, print_module};

    use super::*;

    fn fold_src(src: &str) -> (String, String) {
        let mut m = compile(src);
        let before = print_module(&m);
        let mut pass = Fold;
        assert!(pass.run(&mut m));
        let after = print_module(&m);
        (before, after)
    }

    #[test]
    fn fold_arith() {
        let (before, after) = fold_src(
            r#"
fn f(a: int) -> int {
    let b = (2 + 3) * 4 - 1;
    let c = -b;
    return b + c + a;
}

fn g() -> bool {
    return !(2 < 3);
}
"#,
        );
        insta::assert_snapshot!("fold_arith", before_after(&before, &after));
    }

    #[test]
    fn fold_div_zero() {
        let (before, after) = fold_src(
            r#"
fn f() -> int {
    return 7 / 0;
}

fn g() -> int {
    return 0 / 0;
}
"#,
        );
        insta::assert_snapshot!("fold_div_zero", before_after(&before, &after));
    }

    #[test]
    fn fold_floor() {
        let (before, after) = fold_src(
            r#"
fn f() -> int {
    return -7 / 2;
}

fn g() -> int {
    return 7 % -2;
}
"#,
        );
        insta::assert_snapshot!("fold_floor", before_after(&before, &after));
    }
}
