use std::collections::HashMap;

use scorch_ir::{Function, InstKind, Module, RawPart, Terminator, Value};

pub mod cfg;
pub mod dce;
pub mod fold;
pub mod inline;
pub mod manager;
pub mod purity;
pub mod rotate;
pub mod sccp;
pub mod simplify;
pub mod ssa_update;
pub mod taildup;
pub mod thread;

pub use cfg::SimplifyCfg;
pub use dce::Dce;
pub use fold::Fold;
pub use inline::Inline;
pub use rotate::Rotate;
pub use sccp::Sccp;
pub use simplify::Simplify;
pub use taildup::TailDup;
pub use thread::Thread;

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
