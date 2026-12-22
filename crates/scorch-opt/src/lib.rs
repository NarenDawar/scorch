use std::collections::HashMap;

use scorch_ir::{Function, InstKind, Module, RawPart, Terminator, Value};

pub mod cfg;
pub mod dce;
pub mod fold;
pub mod forward;
pub mod inline;
pub mod manager;
pub mod purity;
pub mod range;
pub mod rotate;
pub mod sccp;
pub mod simplify;
pub mod ssa_update;
pub mod strength;
pub mod taildup;
pub mod thread;
pub mod unroll;

pub use cfg::SimplifyCfg;
pub use dce::Dce;
pub use fold::Fold;
pub use forward::Forward;
pub use inline::Inline;
pub use range::mark_in_bounds;
pub use rotate::Rotate;
pub use sccp::Sccp;
pub use simplify::Simplify;
pub use strength::Strength;
pub use taildup::TailDup;
pub use thread::Thread;
pub use unroll::Unroll;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptLevel {
    O0,
    O1,
    O2,
}

pub trait Pass {
    fn name(&self) -> &'static str;
    fn run(&mut self, m: &mut Module) -> bool;
}

pub fn optimize(m: &mut Module, level: OptLevel) {
    optimize_traced(m, level, &mut |_, _| {});
}

pub fn optimize_traced(
    m: &mut Module,
    level: OptLevel,
    on_change: &mut dyn FnMut(&str, &Module),
) {
    manager::run(m, level, on_change);
}

fn sub(v: &mut Value, old: Value, new: Value) {
    if *v == old {
        *v = new;
    }
}

fn sub_args(args: &mut [Value], old: Value, new: Value) {
    for v in args {
        sub(v, old, new);
    }
}

pub fn replace_all_uses(f: &mut Function, old: Value, new: Value) {
    if old == new {
        return;
    }
    for block in &mut f.blocks {
        for inst in &mut block.insts {
            match &mut inst.kind {
                InstKind::Binary(_, a, b) | InstKind::Cmp(_, a, b) => {
                    sub(a, old, new);
                    sub(b, old, new);
                }
                InstKind::Neg(a) | InstKind::Not(a) | InstKind::Copy(a) => sub(a, old, new),
                InstKind::Call(_, args) => sub_args(args, old, new),
                InstKind::ScoreStore { value, .. } => sub(value, old, new),
                InstKind::ArrayLoad { index, .. } => sub(index, old, new),
                InstKind::ArrayStore { index, value, .. } => {
                    sub(index, old, new);
                    sub(value, old, new);
                }
                InstKind::RawCmd(parts) | InstKind::RawTest(parts) => {
                    for part in parts {
                        if let RawPart::Val(v) = part {
                            sub(v, old, new);
                        }
                    }
                }
                InstKind::Iconst(_) | InstKind::ScoreLoad { .. } => {}
            }
        }
        match &mut block.term {
            Terminator::Jump(call) => sub_args(&mut call.args, old, new),
            Terminator::Branch { cond, then, els } => {
                sub(cond, old, new);
                sub_args(&mut then.args, old, new);
                sub_args(&mut els.args, old, new);
            }
            Terminator::Return(Some(v)) => sub(v, old, new),
            Terminator::Return(None) | Terminator::Unreachable => {}
        }
    }
}

pub(crate) fn count_uses(f: &Function) -> HashMap<Value, usize> {
    let mut counts: HashMap<Value, usize> = HashMap::new();
    let mut bump = |v: Value| {
        *counts.entry(v).or_insert(0) += 1;
    };
    for block in &f.blocks {
        for inst in &block.insts {
            match &inst.kind {
                InstKind::Binary(_, a, b) | InstKind::Cmp(_, a, b) => {
                    bump(*a);
                    bump(*b);
                }
                InstKind::Neg(a) | InstKind::Not(a) | InstKind::Copy(a) => bump(*a),
                InstKind::Call(_, args) => {
                    for &a in args {
                        bump(a);
                    }
                }
                InstKind::ScoreStore { value, .. } => bump(*value),
                InstKind::ArrayLoad { index, .. } => bump(*index),
                InstKind::ArrayStore { index, value, .. } => {
                    bump(*index);
                    bump(*value);
                }
                InstKind::RawCmd(parts) | InstKind::RawTest(parts) => {
                    for v in RawPart::values(parts) {
                        bump(v);
                    }
                }
                InstKind::Iconst(_) | InstKind::ScoreLoad { .. } => {}
            }
        }
        match &block.term {
            Terminator::Jump(call) => {
                for &a in &call.args {
                    bump(a);
                }
            }
            Terminator::Branch { cond, then, els } => {
                bump(*cond);
                for &a in &then.args {
                    bump(a);
                }
                for &a in &els.args {
                    bump(a);
                }
            }
            Terminator::Return(Some(v)) => bump(*v),
            Terminator::Return(None) | Terminator::Unreachable => {}
        }
    }
    counts
}

pub(crate) fn const_map(f: &Function) -> HashMap<Value, i32> {
    let mut map = HashMap::new();
    for block in &f.blocks {
        for inst in &block.insts {
            if let (Some(result), InstKind::Iconst(n)) = (inst.result, &inst.kind) {
                map.insert(result, *n);
            }
        }
    }
    map
}

#[cfg(test)]
pub(crate) mod test_support {
    use scorch_ir::Module;
    use scorch_ir::build::build_module;
    use scorch_ir::print::print_function;
    use scorch_sema::analyze;
    use scorch_syntax::lexer;
    use scorch_syntax::parser;
    use scorch_syntax::span::FileId;

    pub fn compile(src: &str) -> Module {
        let id = FileId(0);
        let tokens = lexer::lex(id, src).expect("lex");
        let mut next_id = 0u32;
        let file = parser::parse_file(id, &tokens, &mut next_id).expect("parse");
        let files = vec![file];
        let sema = analyze(&files).expect("sema");
        build_module(&files, &sema)
    }

    pub fn print_module(m: &Module) -> String {
        m.funcs
            .iter()
            .map(print_function)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn before_after(before: &str, after: &str) -> String {
        format!("=== before ===\n{before}=== after ===\n{after}")
    }
}

#[cfg(test)]
mod array_tests {
    use scorch_ir::interp::{Env, InterpError, call};
    use scorch_ir::verify::verify;
    use scorch_sema::FuncId;

    use super::*;
    use crate::test_support::compile;

    fn both(src: &str) -> [Module; 2] {
        let built = compile(src);
        assert_eq!(verify(&built), Ok(()));
        let mut optimized = built.clone();
        optimize(&mut optimized, OptLevel::O2);
        assert_eq!(verify(&optimized), Ok(()));
        [built, optimized]
    }

    fn func_id(m: &Module, name: &str) -> FuncId {
        let index = m
            .funcs
            .iter()
            .position(|f| f.name == name)
            .unwrap_or_else(|| panic!("no function `{name}`"));
        FuncId(index as u32)
    }

    fn run(
        m: &Module,
        name: &str,
        args: &[i32],
        env: &mut Env,
    ) -> Result<Option<i32>, InterpError> {
        call(m, func_id(m, name), args, env)
    }

    fn score(env: &Env, holder: &str, obj: &str) -> Option<i32> {
        env.scores
            .get(&(holder.to_string(), obj.to_string()))
            .copied()
    }

    const SWAP_SRC: &str = r##"
var a: [int; 4];
export fn setup() {
    a[0] = 10;
    a[1] = 20;
    a[2] = 30;
    a[3] = 40;
}
export fn swap(i: int, j: int) {
    let t = a[i];
    a[i] = a[j];
    a[j] = t;
}
export fn write_read(i: int, j: int) -> int {
    a[i] = 1;
    let x = a[j];
    score("#r", "o") = x;
    return x;
}"##;

    #[test]
    fn array_swap_aliasing() {
        for m in both(SWAP_SRC) {
            let mut env = Env::new(1_000_000);
            run(&m, "setup", &[], &mut env).unwrap();
            assert_eq!(env.arrays[0], vec![10, 20, 30, 40]);

            run(&m, "swap", &[1, 1], &mut env).unwrap();
            assert_eq!(env.arrays[0], vec![10, 20, 30, 40]);

            run(&m, "swap", &[0, 2], &mut env).unwrap();
            assert_eq!(env.arrays[0], vec![30, 20, 10, 40]);

            let mut env = Env::new(1_000_000);
            run(&m, "setup", &[], &mut env).unwrap();
            assert_eq!(run(&m, "write_read", &[1, 1], &mut env), Ok(Some(1)));
            assert_eq!(env.arrays[0][1], 1);
            assert_eq!(score(&env, "#r", "o"), Some(1));
        }
    }

    const BOUNDS_SRC: &str = r##"
var a: [int; 3];
export fn setup() {
    a[0] = 7;
    a[1] = 8;
    a[2] = 9;
}
export fn read() -> int {
    let i = score("#i", "o");
    let v = a[i];
    score("#r", "o") = v;
    return v;
}
export fn write(v: int) {
    let i = score("#i", "o");
    a[i] = v;
}
export fn read_overflow() -> int {
    let i = score("#i", "o") + 1;
    let v = a[i];
    score("#r", "o") = v;
    return v;
}
export fn write_overflow(v: int) {
    let i = score("#i", "o") + 1;
    a[i] = v;
}"##;

    #[test]
    fn array_out_of_range_reads_zero_and_writes_nothing() {
        for m in both(BOUNDS_SRC) {
            let mut env = Env::new(1_000_000);
            run(&m, "setup", &[], &mut env).unwrap();
            for idx in [-1, 3, i32::MIN] {
                env.scores.insert(("#i".to_string(), "o".to_string()), idx);
                assert_eq!(run(&m, "read", &[], &mut env), Ok(Some(0)), "idx {idx}");
                assert_eq!(score(&env, "#r", "o"), Some(0), "idx {idx}");
                run(&m, "write", &[100], &mut env).unwrap();
                assert_eq!(env.arrays[0], vec![7, 8, 9], "idx {idx}");
            }
            env.scores
                .insert(("#i".to_string(), "o".to_string()), i32::MAX);
            assert_eq!(run(&m, "read_overflow", &[], &mut env), Ok(Some(0)));
            assert_eq!(score(&env, "#r", "o"), Some(0));
            run(&m, "write_overflow", &[100], &mut env).unwrap();
            assert_eq!(env.arrays[0], vec![7, 8, 9]);
        }
    }

    const COMPOUND_INDEX_SRC: &str = r##"
var a: [int; 3];
fn f() -> int {
    score("#c", "o") += 1;
    return 1;
}
export fn bump() {
    a[f()] += 1;
}"##;

    #[test]
    fn array_compound_index_evaluated_once() {
        for m in both(COMPOUND_INDEX_SRC) {
            let mut env = Env::new(1_000_000);
            run(&m, "bump", &[], &mut env).unwrap();
            assert_eq!(score(&env, "#c", "o"), Some(1));
            assert_eq!(env.arrays[0], vec![0, 1, 0]);
            run(&m, "bump", &[], &mut env).unwrap();
            assert_eq!(score(&env, "#c", "o"), Some(2));
            assert_eq!(env.arrays[0], vec![0, 2, 0]);
        }
    }

    const COMPOUND_ORDER_SRC: &str = r#"
var a: [int; 2];
fn g() -> int {
    a[0] = 100;
    return 5;
}
export fn f() -> int {
    a[0] = 10;
    a[0] += g();
    return a[0];
}
"#;

    #[test]
    fn array_compound_loads_before_rhs() {
        for m in both(COMPOUND_ORDER_SRC) {
            let mut env = Env::new(1_000_000);
            assert_eq!(run(&m, "f", &[], &mut env), Ok(Some(15)));
            assert_eq!(env.arrays[0][0], 15);
        }
    }

    const INDIRECT_SRC: &str = r##"
var a: [int; 4];
export fn setup() {
    a[0] = 1;
    a[1] = 2;
    a[2] = 3;
    a[3] = 0;
}
export fn indirect() {
    let i = score("#i", "o");
    let j = score("#j", "o");
    a[a[i]] = a[a[j]];
}"##;

    #[test]
    fn array_indirect_indexes() {
        for m in both(INDIRECT_SRC) {
            let mut env = Env::new(1_000_000);
            run(&m, "setup", &[], &mut env).unwrap();
            env.scores.insert(("#i".to_string(), "o".to_string()), 0);
            env.scores.insert(("#j".to_string(), "o".to_string()), 2);
            run(&m, "indirect", &[], &mut env).unwrap();
            assert_eq!(env.arrays[0], vec![1, 0, 3, 0]);
        }
    }

    const PERSIST_SRC: &str = r#"
var a: [int; 2];
export fn add(v: int) {
    a[0] += v;
}
"#;

    #[test]
    fn array_contents_persist_across_calls() {
        for m in both(PERSIST_SRC) {
            let mut env = Env::new(1_000_000);
            run(&m, "add", &[5], &mut env).unwrap();
            assert_eq!(env.arrays[0], vec![5, 0]);
            run(&m, "add", &[7], &mut env).unwrap();
            assert_eq!(env.arrays[0], vec![12, 0]);

            let mut fresh = Env::new(1_000_000);
            run(&m, "add", &[1], &mut fresh).unwrap();
            assert_eq!(fresh.arrays[0], vec![1, 0]);
        }
    }

    const BOOL_COND_SRC: &str = r#"
var b: [bool; 2];
export fn check(x: int) -> int {
    b[0] = false;
    b[1] = true;
    if b[x] {
        return 1;
    }
    return 0;
}
"#;

    #[test]
    fn array_bool_condition() {
        for m in both(BOOL_COND_SRC) {
            let mut env = Env::new(1_000_000);
            assert_eq!(run(&m, "check", &[0], &mut env), Ok(Some(0)));
            assert_eq!(env.arrays[0], vec![0, 1]);
            assert_eq!(run(&m, "check", &[1], &mut env), Ok(Some(1)));
        }
    }
}
