//! Shared 32-bit arithmetic semantics (see `docs/semantics.md` Q1, Q2, Q4).

pub fn floor_div(a: i32, b: i32) -> i32 {
    if b == 0 {
        return a;
    }
    if a == i32::MIN && b == -1 {
        return i32::MIN;
    }
    let q = a / b;
    let r = a % b;
    if r != 0 && ((r < 0) != (b < 0)) {
        q - 1
    } else {
        q
    }
}

pub fn floor_mod(a: i32, b: i32) -> i32 {
    if b == 0 {
        return a;
    }
    if a == i32::MIN && b == -1 {
        return 0;
    }
    let r = a % b;
    if r != 0 && ((r < 0) != (b < 0)) {
        r + b
    } else {
        r
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArithOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Min,
    Max,
}

pub fn apply(op: ArithOp, a: i32, b: i32) -> i32 {
    match op {
        ArithOp::Add => a.wrapping_add(b),
        ArithOp::Sub => a.wrapping_sub(b),
        ArithOp::Mul => a.wrapping_mul(b),
        ArithOp::Div => floor_div(a, b),
        ArithOp::Rem => floor_mod(a, b),
        ArithOp::Min => a.min(b),
        ArithOp::Max => a.max(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_div_floor_mod_table() {
        let div_cases = [
            (-7, 2, -4),
            (7, -2, -4),
            (5, 0, 5),
            (0, 0, 0),
            (i32::MIN, -1, i32::MIN),
            (7, 2, 3),
            (-7, -2, 3),
        ];
        for (a, b, expected) in div_cases {
            assert_eq!(floor_div(a, b), expected, "floor_div({a}, {b})");
        }
        let mod_cases = [
            (-7, 2, 1),
            (7, -2, -1),
            (5, 0, 5),
            (i32::MIN, -1, 0),
            (7, 2, 1),
            (-7, -2, -1),
        ];
        for (a, b, expected) in mod_cases {
            assert_eq!(floor_mod(a, b), expected, "floor_mod({a}, {b})");
        }
    }

    #[test]
    fn apply_table() {
        let cases = [
            (ArithOp::Add, i32::MAX, 1, i32::MIN),
            (ArithOp::Sub, i32::MIN, 1, i32::MAX),
            (ArithOp::Mul, 65536, 65536, 0),
            (ArithOp::Div, -7, 2, -4),
            (ArithOp::Rem, 7, -2, -1),
            (ArithOp::Min, 3, -2, -2),
            (ArithOp::Max, 3, -2, 3),
        ];
        for (op, a, b, expected) in cases {
            assert_eq!(apply(op, a, b), expected, "apply({op:?}, {a}, {b})");
        }
    }
}
