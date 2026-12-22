use scorch_ir::callgraph::scc_ids;
use scorch_ir::cfg_utils::remove_unreachable;
use scorch_ir::{
    Block, BlockCall, BlockId, Function, Inst, InstKind, Module, RawPart, Terminator, Value,
};

use crate::Pass;

const MAX_INLINES_PER_RUN: usize = 64;

pub struct Inline {
    pub budget: usize,
}

impl Default for Inline {
    fn default() -> Self {
        Self { budget: 12 }
    }
}

impl Pass for Inline {
    fn name(&self) -> &'static str {
        "inline"
    }

    fn run(&mut self, m: &mut Module) -> bool {
        let scc = scc_ids(m);
        let mut changed = false;
        for _ in 0..MAX_INLINES_PER_RUN {
            let Some((caller, block, inst, callee)) = find_site(m, &scc, self.budget) else {
                break;
            };
            let callee = m.funcs[callee].clone();
            inline_call(&mut m.funcs[caller], &callee, block, inst);
            changed = true;
        }
        changed
    }
}

fn find_site(
    m: &Module,
    scc: &[Option<usize>],
    budget: usize,
) -> Option<(usize, usize, usize, usize)> {
    let mut calls = vec![0usize; m.funcs.len()];
    for f in &m.funcs {
        for block in &f.blocks {
            for inst in &block.insts {
                if let InstKind::Call(fid, _) = &inst.kind
                    && let Some(count) = calls.get_mut(fid.0 as usize)
                {
                    *count += 1;
                }
            }
        }
    }
    for (fi, f) in m.funcs.iter().enumerate() {
        for (bi, block) in f.blocks.iter().enumerate() {
            for (ii, inst) in block.insts.iter().enumerate() {
                let InstKind::Call(fid, _) = &inst.kind else {
                    continue;
                };
                let g = fid.0 as usize;
                if g == fi || g >= m.funcs.len() || scc[g].is_some() {
                    continue;
                }
                let callee = &m.funcs[g];
                let size: usize = callee.blocks.iter().map(|b| b.insts.len()).sum();
                if calls[g] == 1 || size <= budget {
                    return Some((fi, bi, ii, g));
                }
            }
        }
    }
    None
}

fn inline_call(f: &mut Function, g: &Function, block_index: usize, inst_index: usize) {
    let old_len = f.blocks.len();
    let ng = g.blocks.len();
    let continuation = BlockId((old_len + ng) as u32);
    let base = f.value_types.len() as u32;
    let block_offset = old_len as u32;

    let old_block = &mut f.blocks[block_index];
    let mut tail = old_block.insts.split_off(inst_index);
    let call_inst = tail.remove(0);
    let result = call_inst.result;
    let InstKind::Call(_, args) = call_inst.kind else {
        unreachable!("call site is not a call");
    };
    let rest_insts = tail;
    let original_term = old_block.term.clone();
    old_block.term = Terminator::Jump(BlockCall {
        block: BlockId(old_len as u32),
        args,
    });

    f.value_types.extend(g.value_types.iter().copied());
    let copied: Vec<Block> = g
        .blocks
        .iter()
        .map(|block| Block {
            params: block
                .params
                .iter()
                .map(|&v| map_value(v, base))
                .collect(),
            insts: block
                .insts
                .iter()
                .map(|inst| remap_inst(inst, base))
                .collect(),
            term: remap_term(&block.term, base, block_offset, continuation),
        })
        .collect();
    f.blocks.extend(copied);
    f.blocks.push(Block {
        params: result.into_iter().collect(),
        insts: rest_insts,
        term: original_term,
    });
    remove_unreachable(f);
}

fn map_value(v: Value, base: u32) -> Value {
    Value(v.0 + base)
}

fn remap_args(args: &[Value], base: u32) -> Vec<Value> {
    args.iter().map(|&v| map_value(v, base)).collect()
}

fn remap_inst(inst: &Inst, base: u32) -> Inst {
    let kind = match &inst.kind {
        InstKind::Iconst(n) => InstKind::Iconst(*n),
        InstKind::Binary(op, a, b) => {
            InstKind::Binary(*op, map_value(*a, base), map_value(*b, base))
        }
        InstKind::Cmp(op, a, b) => {
            InstKind::Cmp(*op, map_value(*a, base), map_value(*b, base))
        }
        InstKind::Neg(v) => InstKind::Neg(map_value(*v, base)),
        InstKind::Not(v) => InstKind::Not(map_value(*v, base)),
        InstKind::Copy(v) => InstKind::Copy(map_value(*v, base)),
        InstKind::Call(fid, args) => InstKind::Call(*fid, remap_args(args, base)),
        InstKind::ScoreLoad { holder, obj } => InstKind::ScoreLoad {
            holder: holder.clone(),
            obj: obj.clone(),
        },
        InstKind::ScoreStore { holder, obj, value } => InstKind::ScoreStore {
            holder: holder.clone(),
            obj: obj.clone(),
            value: map_value(*value, base),
        },
        InstKind::ArrayLoad {
            array,
            index,
            in_bounds,
        } => InstKind::ArrayLoad {
            array: *array,
            index: map_value(*index, base),
            in_bounds: *in_bounds,
        },
        InstKind::ArrayStore {
            array,
            index,
            value,
            in_bounds,
        } => InstKind::ArrayStore {
            array: *array,
            index: map_value(*index, base),
            value: map_value(*value, base),
            in_bounds: *in_bounds,
        },
        InstKind::RawCmd(parts) => InstKind::RawCmd(remap_parts(parts, base)),
        InstKind::RawTest(parts) => InstKind::RawTest(remap_parts(parts, base)),
    };
    Inst {
        result: inst.result.map(|r| map_value(r, base)),
        kind,
        span: inst.span,
    }
}

fn remap_parts(parts: &[RawPart], base: u32) -> Vec<RawPart> {
    parts
        .iter()
        .map(|part| match part {
            RawPart::Lit(s) => RawPart::Lit(s.clone()),
            RawPart::Val(v) => RawPart::Val(map_value(*v, base)),
        })
        .collect()
}

fn remap_block_call(call: &BlockCall, base: u32, block_offset: u32) -> BlockCall {
    BlockCall {
        block: BlockId(call.block.0 + block_offset),
        args: remap_args(&call.args, base),
    }
}

fn remap_term(
    term: &Terminator,
    base: u32,
    block_offset: u32,
    continuation: BlockId,
) -> Terminator {
    match term {
        Terminator::Jump(call) => Terminator::Jump(remap_block_call(call, base, block_offset)),
        Terminator::Branch { cond, then, els } => Terminator::Branch {
            cond: map_value(*cond, base),
            then: remap_block_call(then, base, block_offset),
            els: remap_block_call(els, base, block_offset),
        },
        Terminator::Return(Some(v)) => Terminator::Jump(BlockCall {
            block: continuation,
            args: vec![map_value(*v, base)],
        }),
        Terminator::Return(None) => Terminator::Jump(BlockCall {
            block: continuation,
            args: Vec::new(),
        }),
        Terminator::Unreachable => Terminator::Unreachable,
    }
}

#[cfg(test)]
mod tests {
    use scorch_ir::interp::{Env, InterpError, call, run_entry};
    use scorch_ir::verify::verify;
    use scorch_sema::FuncId;

    use crate::Pass;
    use crate::test_support::{before_after, compile, print_module};

    use super::*;

    type FunResult = (
        Result<Option<i32>, InterpError>,
        Vec<((String, String), i32)>,
        Vec<String>,
    );

    fn run_all(m: &Module) -> Vec<FunResult> {
        let mut results = Vec::new();
        for (index, func) in m.funcs.iter().enumerate() {
            let mut env = Env::new(10_000);
            let args = vec![0; func.blocks[0].params.len()];
            let result = call(m, FuncId(index as u32), &args, &mut env);
            let mut scores: Vec<_> = env.scores.into_iter().collect();
            scores.sort();
            results.push((result, scores, env.raw_log));
        }
        results
    }

    fn inline_src(src: &str) -> (bool, String, String) {
        let before = compile(src);
        let mut after = before.clone();
        let mut pass = Inline::default();
        let changed = pass.run(&mut after);
        assert_eq!(verify(&after), Ok(()));
        assert_eq!(run_all(&before), run_all(&after));
        let before = print_module(&before);
        let after = print_module(&after);
        (changed, before, after)
    }

    #[test]
    fn inline_single_call() {
        assert_eq!(Inline::default().budget, 12);
        assert_eq!(Inline::default().name(), "inline");
        let (changed, before, after) = inline_src(
            r#"
fn big(x: int) -> int {
    let a = x + 1;
    let b = a + 2;
    let c = b + 3;
    let d = c + 4;
    let e = d + 5;
    let f = e + 6;
    let g = f + 7;
    return g;
}
export fn main() -> int {
    return big(2);
}
"#,
        );
        assert!(changed);
        insta::assert_snapshot!("inline_single_call", before_after(&before, &after));
    }

    #[test]
    fn inline_small_function() {
        let (changed, before, after) = inline_src(
            r#"
fn add1(x: int) -> int {
    return x + 1;
}
export fn main() -> int {
    return add1(1) + add1(2) + add1(3);
}
"#,
        );
        assert!(changed);
        assert!(!after.contains("call "), "{after}");
        insta::assert_snapshot!("inline_small_function", before_after(&before, &after));
    }

    #[test]
    fn no_inline_large_multi_call() {
        let (changed, before, after) = inline_src(
            r#"
fn wide(x: int) -> int {
    let a = x + 1;
    let b = a + 2;
    let c = b + 3;
    let d = c + 4;
    let e = d + 5;
    let f = e + 6;
    let g = f + 7;
    let h = g + 8;
    let i = h + 9;
    let j = i + 10;
    return j;
}
export fn main() -> int {
    return wide(1) + wide(2);
}
"#,
        );
        assert!(!changed);
        assert!(after.contains("call "), "{after}");
        insta::assert_snapshot!("no_inline_large_multi_call", before_after(&before, &after));
    }

    #[test]
    fn inline_void_call() {
        let (changed, before, after) = inline_src(
            r##"
fn bump() {
    score("#a", "o") = 1;
}
export fn main() -> int {
    bump();
    return 2;
}
"##,
        );
        assert!(changed);
        insta::assert_snapshot!("inline_void_call", before_after(&before, &after));
    }

    #[test]
    fn inline_callee_ending_unreachable() {
        let (changed, before, after) = inline_src(
            r#"
fn spin() -> int {
    while true {
    }
}
export fn main() -> int {
    let x = spin();
    return x + 1;
}
"#,
        );
        assert!(changed);
        insta::assert_snapshot!(
            "inline_callee_ending_unreachable",
            before_after(&before, &after)
        );
    }

    #[test]
    fn inline_nested() {
        let (changed, before, after) = inline_src(
            r#"
fn h(x: int) -> int {
    return x + 1;
}
fn g(x: int) -> int {
    return h(x) * 2;
}
fn f(x: int) -> int {
    return g(x) + 3;
}
export fn main() -> int {
    return f(4);
}
"#,
        );
        assert!(changed);
        assert!(!after.contains("call "), "{after}");
        insta::assert_snapshot!("inline_nested", before_after(&before, &after));
    }

    #[test]
    fn no_inline_recursive_callee() {
        let (changed, _, after) = inline_src(
            r#"
fn rec(n: int) -> int {
    if n <= 0 {
        return 0;
    }
    return 1 + rec(n - 1);
}
export fn main() -> int {
    return rec(3);
}
"#,
        );
        assert!(!changed);
        assert!(after.contains("call "), "{after}");
    }

    #[test]
    fn no_inline_recursive_sccs_but_inline_helper() {
        let before = compile(
            r#"
fn rec(n: int) -> int {
    if n <= 0 { return 0; }
    return rec(n - 1);
}
fn ping(n: int) -> int {
    if n <= 0 { return 0; }
    return pong(n - 1);
}
fn pong(n: int) -> int {
    if n <= 0 { return 0; }
    return ping(n - 1);
}
fn helper(x: int) -> int { return x + 1; }
export fn main() -> int {
    return helper(1) + rec(1) + ping(1);
}
"#,
        );
        let mut after = before.clone();
        assert!(Inline::default().run(&mut after));
        assert_eq!(verify(&after), Ok(()));
        let called = |m: &Module, caller: &str, callee: &str| {
            let callee_id = m
                .funcs
                .iter()
                .position(|f| f.name == callee)
                .expect("callee");
            m.funcs
                .iter()
                .find(|f| f.name == caller)
                .expect("caller")
                .blocks
                .iter()
                .flat_map(|b| &b.insts)
                .any(|inst| matches!(inst.kind, InstKind::Call(f, _) if f.0 as usize == callee_id))
        };
        assert!(!called(&after, "main", "helper"));
        assert!(called(&after, "main", "rec"));
        assert!(called(&after, "main", "ping"));
        assert!(called(&after, "rec", "rec"));
        assert!(called(&after, "ping", "pong"));
        assert!(called(&after, "pong", "ping"));
    }

    #[test]
    fn inline_preserves_side_effect_order() {
        let src = r#"
fn first() {
    run "a";
}
export fn main() {
    first();
    run "b";
}
"#;
        let before = compile(src);
        let mut after = before.clone();
        let mut pass = Inline::default();
        assert!(pass.run(&mut after));
        assert_eq!(verify(&after), Ok(()));
        assert_eq!(run_all(&before), run_all(&after));
        let index = after
            .funcs
            .iter()
            .position(|f| f.name == "main")
            .expect("main");
        let mut env_before = Env::new(10_000);
        run_entry(&before, FuncId(index as u32), &mut env_before).expect("before main");
        let mut env_after = Env::new(10_000);
        run_entry(&after, FuncId(index as u32), &mut env_after).expect("after main");
        let expected = vec!["a".to_string(), "b".to_string()];
        assert_eq!(env_before.raw_log, expected);
        assert_eq!(env_after.raw_log, expected);
        let before = print_module(&before);
        let after = print_module(&after);
        insta::assert_snapshot!(
            "inline_preserves_side_effect_order",
            before_after(&before, &after)
        );
    }
}
