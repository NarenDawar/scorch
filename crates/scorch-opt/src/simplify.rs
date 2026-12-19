use std::collections::HashMap;

use scorch_ir::{BinOp, CmpOp, Function, InstKind, Module, Value};

use crate::{Pass, const_map, count_uses, replace_all_uses};

pub struct Simplify;

impl Pass for Simplify {
    fn name(&self) -> &'static str {
        "simplify"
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

fn simplify_function(f: &mut Function) -> bool {
    let mut any = false;
    loop {
        let consts = const_map(f);
        let uses = count_uses(f);
        let mut neg_of: HashMap<Value, Value> = HashMap::new();
        let mut not_of: HashMap<Value, Value> = HashMap::new();
        for block in &f.blocks {
            for inst in &block.insts {
                if let Some(result) = inst.result {
                    match &inst.kind {
                        InstKind::Neg(v) => {
                            neg_of.insert(result, *v);
                        }
                        InstKind::Not(v) => {
                            not_of.insert(result, *v);
                        }
                        _ => {}
                    }
                }
            }
        }
        let mut replacements: HashMap<Value, Value> = HashMap::new();
        let mut changed = false;
        for block in &mut f.blocks {
            for inst in &mut block.insts {
                let Some(result) = inst.result else {
                    continue;
                };
                let mut new_kind = None;
                let mut repl = None;
                match &inst.kind {
                    InstKind::Binary(BinOp::Add, a, b) => {
                        if consts.get(b) == Some(&0) {
                            repl = Some(*a);
                        } else if consts.get(a) == Some(&0) {
                            repl = Some(*b);
                        }
                    }
                    InstKind::Binary(BinOp::Sub, a, b) => {
                        if consts.get(b) == Some(&0) {
                            repl = Some(*a);
                        } else if a == b {
                            new_kind = Some(InstKind::Iconst(0));
                        }
                    }
                    InstKind::Binary(BinOp::Mul, a, b) => {
                        if consts.get(b) == Some(&1) {
                            repl = Some(*a);
                        } else if consts.get(a) == Some(&1) {
                            repl = Some(*b);
                        } else if consts.get(b) == Some(&0) || consts.get(a) == Some(&0) {
                            new_kind = Some(InstKind::Iconst(0));
                        }
                    }
                    InstKind::Binary(BinOp::Div, a, b) => {
                        if consts.get(b) == Some(&1) {
                            repl = Some(*a);
                        } else if consts.get(b) == Some(&-1) {
                            new_kind = Some(InstKind::Neg(*a));
                        }
                    }
                    InstKind::Binary(BinOp::Rem, _, b) => {
                        if consts.get(b) == Some(&1) {
                            new_kind = Some(InstKind::Iconst(0));
                        }
                    }
                    InstKind::Binary(BinOp::Min, a, b) | InstKind::Binary(BinOp::Max, a, b) => {
                        if a == b {
                            repl = Some(*a);
                        }
                    }
                    InstKind::Neg(a) => {
                        if let Some(&inner) = neg_of.get(a) {
                            repl = Some(inner);
                        }
                    }
                    InstKind::Not(a) => {
                        if let Some(&inner) = not_of.get(a) {
                            repl = Some(inner);
                        }
                    }
                    InstKind::Cmp(op, a, b) => {
                        if a == b {
                            let value = match op {
                                CmpOp::Eq | CmpOp::Le | CmpOp::Ge => 1,
                                CmpOp::Ne | CmpOp::Lt | CmpOp::Gt => 0,
                            };
                            new_kind = Some(InstKind::Iconst(value));
                        }
                    }
                    _ => {}
                }
                if let Some(kind) = new_kind {
                    inst.kind = kind;
                    changed = true;
                } else if let Some(with) = repl
                    && uses.get(&result).copied().unwrap_or(0) > 0
                {
                    replacements.insert(result, with);
                }
            }
        }
        let mut applied = false;
        for &old in replacements.keys() {
            let mut target = replacements[&old];
            let mut guard = 0;
            while let Some(&next) = replacements.get(&target) {
                target = next;
                guard += 1;
                if guard > replacements.len() {
                    break;
                }
            }
            if target != old {
                replace_all_uses(f, old, target);
                applied = true;
            }
        }
        if applied {
            changed = true;
        }
        if !changed {
            return any;
        }
        any = true;
    }
}

#[cfg(test)]
mod tests {
    use crate::Pass;
    use crate::test_support::{before_after, compile, print_module};

    use super::*;

    fn simplify_src(src: &str) -> (bool, String, String) {
        let mut m = compile(src);
        let before = print_module(&m);
        let mut pass = Simplify;
        let changed = pass.run(&mut m);
        let after = print_module(&m);
        (changed, before, after)
    }

    fn simplify_after(src: &str) -> String {
        let (changed, _, after) = simplify_src(src);
        assert!(changed);
        after
    }

    #[test]
    fn simplify_identities() {
        let (changed, before, after) = simplify_src(
            r#"
const NEG: int = -1;

fn add_zero(x: int) -> int {
    return (x + 0) + (0 + x) + (x - 0);
}

fn mul_one(x: int) -> int {
    return (x * 1) + (1 * x) + (x / 1);
}

fn zero_ops(x: int) -> int {
    return (x - x) + (x * 0) + (0 * x) + (x % 1);
}

fn div_neg_one(x: int) -> int {
    return x / NEG;
}

fn minmax(x: int) -> int {
    return min(x, x) + max(x, x);
}

fn double_neg(x: int) -> int {
    return -(-x);
}

fn double_not(b: bool) -> bool {
    return !(!b);
}

fn self_cmp(x: int) -> bool {
    return (x == x) && (x <= x) && (x >= x) && (x != x) && (x < x) && (x > x);
}
"#,
        );
        assert!(changed);
        insta::assert_snapshot!("simplify_identities", before_after(&before, &after));
    }

    #[test]
    fn simplify_keeps_x_div_x() {
        let (changed, before, after) = simplify_src(
            r#"
fn f(x: int) -> int {
    return x / x + (x % x);
}
"#,
        );
        assert!(!changed);
        insta::assert_snapshot!(
            "simplify_keeps_x_div_x",
            before_after(&before, &after)
        );
    }

    #[test]
    fn simplify_add_zero_left() {
        insta::assert_snapshot!(simplify_after(
            "fn f(x: int) -> int { return 0 + x; }"
        ));
    }

    #[test]
    fn simplify_add_zero_right() {
        insta::assert_snapshot!(simplify_after(
            "fn f(x: int) -> int { return x + 0; }"
        ));
    }

    #[test]
    fn simplify_sub_zero() {
        insta::assert_snapshot!(simplify_after(
            "fn f(x: int) -> int { return x - 0; }"
        ));
    }

    #[test]
    fn simplify_sub_self() {
        insta::assert_snapshot!(simplify_after(
            "fn f(x: int) -> int { return x - x; }"
        ));
    }

    #[test]
    fn simplify_mul_one_left() {
        insta::assert_snapshot!(simplify_after(
            "fn f(x: int) -> int { return 1 * x; }"
        ));
    }

    #[test]
    fn simplify_mul_one_right() {
        insta::assert_snapshot!(simplify_after(
            "fn f(x: int) -> int { return x * 1; }"
        ));
    }

    #[test]
    fn simplify_mul_zero_left() {
        insta::assert_snapshot!(simplify_after(
            "fn f(x: int) -> int { return 0 * x; }"
        ));
    }

    #[test]
    fn simplify_mul_zero_right() {
        insta::assert_snapshot!(simplify_after(
            "fn f(x: int) -> int { return x * 0; }"
        ));
    }

    #[test]
    fn simplify_div_one() {
        insta::assert_snapshot!(simplify_after(
            "fn f(x: int) -> int { return x / 1; }"
        ));
    }

    #[test]
    fn simplify_rem_one() {
        insta::assert_snapshot!(simplify_after(
            "fn f(x: int) -> int { return x % 1; }"
        ));
    }

    #[test]
    fn simplify_div_neg_one() {
        insta::assert_snapshot!(simplify_after(
            "const NEG: int = -1; fn f(x: int) -> int { return x / NEG; }"
        ));
    }

    #[test]
    fn simplify_min_self() {
        insta::assert_snapshot!(simplify_after(
            "fn f(x: int) -> int { return min(x, x); }"
        ));
    }

    #[test]
    fn simplify_max_self() {
        insta::assert_snapshot!(simplify_after(
            "fn f(x: int) -> int { return max(x, x); }"
        ));
    }

    #[test]
    fn simplify_neg_neg() {
        insta::assert_snapshot!(simplify_after(
            "fn f(x: int) -> int { return -(-x); }"
        ));
    }

    #[test]
    fn simplify_not_not() {
        insta::assert_snapshot!(simplify_after(
            "fn f(b: bool) -> bool { return !(!b); }"
        ));
    }

    #[test]
    fn simplify_cmp_self() {
        insta::assert_snapshot!(simplify_after(
            r#"
fn f(x: int) -> bool {
    return (x == x) && (x <= x) && (x >= x) && (x != x) && (x < x) && (x > x);
}
"#
        ));
    }
}
