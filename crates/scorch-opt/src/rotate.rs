use std::collections::{HashMap, HashSet};

use scorch_ir::dom::{dominates, idoms};
use scorch_ir::{Block, BlockCall, BlockId, Function, Inst, InstKind, Module, RawPart, Terminator, Value};

use crate::Pass;
use crate::ssa_update::{block_uses_value, rewrite_uses};

pub struct Rotate;

impl Pass for Rotate {
    fn name(&self) -> &'static str {
        "rotate"
    }

    fn run(&mut self, m: &mut Module) -> bool {
        let mut changed = false;
        for f in &mut m.funcs {
            if rotate_function(f) {
                changed = true;
            }
        }
        changed
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Jump,
    Then,
    Else,
}

fn is_pure(kind: &InstKind) -> bool {
    matches!(
        kind,
        InstKind::Iconst(_)
            | InstKind::Binary(..)
            | InstKind::Cmp(..)
            | InstKind::Neg(_)
            | InstKind::Not(_)
            | InstKind::Copy(_)
    )
}

fn retarget(term: &mut Terminator, slot: Slot, new_block: BlockId) {
    match (term, slot) {
        (Terminator::Jump(call), Slot::Jump) => {
            call.block = new_block;
            call.args.clear();
        }
        (Terminator::Branch { then, .. }, Slot::Then) => {
            then.block = new_block;
            then.args.clear();
        }
        (Terminator::Branch { els, .. }, Slot::Else) => {
            els.block = new_block;
            els.args.clear();
        }
        _ => unreachable!("edge slot does not match terminator"),
    }
}

fn map_value(map: &HashMap<Value, Value>, v: Value) -> Value {
    map.get(&v).copied().unwrap_or(v)
}

fn map_call(call: &BlockCall, map: &HashMap<Value, Value>) -> BlockCall {
    BlockCall {
        block: call.block,
        args: call.args.iter().map(|&a| map_value(map, a)).collect(),
    }
}

fn map_parts(parts: &[RawPart], map: &HashMap<Value, Value>) -> Vec<RawPart> {
    parts
        .iter()
        .map(|part| match part {
            RawPart::Lit(text) => RawPart::Lit(text.clone()),
            RawPart::Val(v) => RawPart::Val(map_value(map, *v)),
        })
        .collect()
}

pub(crate) fn map_kind(kind: &InstKind, map: &HashMap<Value, Value>) -> InstKind {
    match kind {
        InstKind::Iconst(n) => InstKind::Iconst(*n),
        InstKind::Binary(op, a, b) => {
            InstKind::Binary(*op, map_value(map, *a), map_value(map, *b))
        }
        InstKind::Cmp(op, a, b) => InstKind::Cmp(*op, map_value(map, *a), map_value(map, *b)),
        InstKind::Neg(a) => InstKind::Neg(map_value(map, *a)),
        InstKind::Not(a) => InstKind::Not(map_value(map, *a)),
        InstKind::Copy(a) => InstKind::Copy(map_value(map, *a)),
        InstKind::Call(fid, args) => InstKind::Call(
            *fid,
            args.iter().map(|&a| map_value(map, a)).collect(),
        ),
        InstKind::ScoreLoad { holder, obj } => InstKind::ScoreLoad {
            holder: holder.clone(),
            obj: obj.clone(),
        },
        InstKind::ScoreStore {
            holder,
            obj,
            value,
        } => InstKind::ScoreStore {
            holder: holder.clone(),
            obj: obj.clone(),
            value: map_value(map, *value),
        },
        InstKind::ArrayLoad {
            array,
            index,
            in_bounds,
        } => InstKind::ArrayLoad {
            array: *array,
            index: map_value(map, *index),
            in_bounds: *in_bounds,
        },
        InstKind::ArrayStore {
            array,
            index,
            value,
            in_bounds,
        } => InstKind::ArrayStore {
            array: *array,
            index: map_value(map, *index),
            value: map_value(map, *value),
            in_bounds: *in_bounds,
        },
        InstKind::RawCmd(parts) => InstKind::RawCmd(map_parts(parts, map)),
        InstKind::RawTest(parts) => InstKind::RawTest(map_parts(parts, map)),
    }
}

pub(crate) fn map_term(term: &Terminator, map: &HashMap<Value, Value>) -> Terminator {
    match term {
        Terminator::Jump(call) => Terminator::Jump(map_call(call, map)),
        Terminator::Branch { cond, then, els } => Terminator::Branch {
            cond: map_value(map, *cond),
            then: map_call(then, map),
            els: map_call(els, map),
        },
        Terminator::Return(Some(v)) => Terminator::Return(Some(map_value(map, *v))),
        Terminator::Return(None) => Terminator::Return(None),
        Terminator::Unreachable => Terminator::Unreachable,
    }
}

fn has_use_outside(
    f: &Function,
    value: Value,
    j_idx: usize,
    new_blocks: &HashSet<BlockId>,
) -> bool {
    for (idx, block) in f.blocks.iter().enumerate() {
        if idx == j_idx || new_blocks.contains(&BlockId(idx as u32)) {
            continue;
        }
        if block_uses_value(block, value) {
            return true;
        }
    }
    false
}

const MAX_ROTATIONS: usize = 16;

fn rotate_function(f: &mut Function) -> bool {
    let mut any = false;
    let mut rotations = 0usize;
    let block_count = f.blocks.len();
    let mut doms = idoms(f);
    let mut idx = 1usize;
    while idx < block_count && rotations < MAX_ROTATIONS {
        if rotate_block(f, idx, &doms) {
            any = true;
            rotations += 1;
            doms = idoms(f);
        }
        idx += 1;
    }
    any
}

fn rotate_block(f: &mut Function, j_idx: usize, doms: &[Option<BlockId>]) -> bool {
    let j_id = BlockId(j_idx as u32);
    {
        let j = &f.blocks[j_idx];
        let Terminator::Branch { then, els, .. } = &j.term else {
            return false;
        };
        if then.block == j_id || els.block == j_id {
            return false;
        }
        if j.insts.len() > 4 || !j.insts.iter().all(|inst| is_pure(&inst.kind)) {
            return false;
        }
    }

    let mut incoming: Vec<(usize, Slot, Vec<Value>)> = Vec::new();
    for (src_idx, block) in f.blocks.iter().enumerate() {
        match &block.term {
            Terminator::Jump(call) if call.block == j_id => {
                incoming.push((src_idx, Slot::Jump, call.args.clone()));
            }
            Terminator::Jump(_) => {}
            Terminator::Branch { then, els, .. } => {
                if then.block == j_id {
                    incoming.push((src_idx, Slot::Then, then.args.clone()));
                }
                if els.block == j_id {
                    incoming.push((src_idx, Slot::Else, els.args.clone()));
                }
            }
            Terminator::Return(_) | Terminator::Unreachable => {}
        }
    }
    let mut back_preds = Vec::new();
    let mut has_non_back = false;
    for &(src_idx, _, _) in &incoming {
        if dominates(doms, j_id, BlockId(src_idx as u32)) {
            back_preds.push(src_idx);
        } else {
            has_non_back = true;
        }
    }
    if back_preds.is_empty() || !has_non_back {
        return false;
    }
    for &src_idx in &back_preds {
        match &f.blocks[src_idx].term {
            Terminator::Jump(call) if call.block == j_id => {}
            _ => return false,
        }
    }

    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); f.blocks.len()];
    for (src_idx, block) in f.blocks.iter().enumerate() {
        match &block.term {
            Terminator::Jump(call) => {
                if let Some(list) = preds.get_mut(call.block.0 as usize) {
                    list.push(src_idx);
                }
            }
            Terminator::Branch { then, els, .. } => {
                for target in [then.block, els.block] {
                    if let Some(list) = preds.get_mut(target.0 as usize) {
                        list.push(src_idx);
                    }
                }
            }
            Terminator::Return(_) | Terminator::Unreachable => {}
        }
    }
    let mut loop_blocks: HashSet<usize> = HashSet::new();
    loop_blocks.insert(j_idx);
    let mut worklist: Vec<usize> = Vec::new();
    for &p in &back_preds {
        if loop_blocks.insert(p) {
            worklist.push(p);
        }
    }
    while let Some(b) = worklist.pop() {
        for &p in &preds[b] {
            if p == j_idx {
                continue;
            }
            if loop_blocks.insert(p) {
                worklist.push(p);
            }
        }
    }
    let (then_in, els_in) = {
        let Terminator::Branch { then, els, .. } = &f.blocks[j_idx].term else {
            unreachable!("rotate: expected branch")
        };
        (
            loop_blocks.contains(&(then.block.0 as usize)),
            loop_blocks.contains(&(els.block.0 as usize)),
        )
    };
    if then_in == els_in {
        return false;
    }

    let j = f.blocks[j_idx].clone();
    let j_values: Vec<Value> = j
        .params
        .iter()
        .copied()
        .chain(j.insts.iter().filter_map(|inst| inst.result))
        .collect();
    let mut clones: Vec<(BlockId, HashMap<Value, Value>)> = Vec::new();
    let mut new_blocks: HashSet<BlockId> = HashSet::new();

    for (src_idx, slot, args) in incoming {
        if dominates(doms, j_id, BlockId(src_idx as u32)) {
            continue;
        }
        assert_eq!(
            args.len(),
            j.params.len(),
            "rotate: malformed edge into b{j_idx}"
        );
        let mut map: HashMap<Value, Value> = HashMap::new();
        for (&param, &arg) in j.params.iter().zip(args.iter()) {
            map.insert(param, arg);
        }
        let mut insts = Vec::with_capacity(j.insts.len());
        for inst in &j.insts {
            let kind = map_kind(&inst.kind, &map);
            let result = inst.result.map(|old| {
                let ty = f.value_types[old.0 as usize];
                let fresh = Value(f.value_types.len() as u32);
                f.value_types.push(ty);
                map.insert(old, fresh);
                fresh
            });
            insts.push(Inst {
                result,
                kind,
                span: inst.span,
            });
        }
        let term = map_term(&j.term, &map);
        let new_id = BlockId(f.blocks.len() as u32);
        f.blocks.push(Block {
            params: Vec::new(),
            insts,
            term,
        });
        retarget(&mut f.blocks[src_idx].term, slot, new_id);
        clones.push((new_id, map));
        new_blocks.insert(new_id);
    }

    for value in j_values {
        if !has_use_outside(f, value, j_idx, &new_blocks) {
            continue;
        }
        let mut defs = Vec::with_capacity(1 + clones.len());
        defs.push((j_id, value));
        for (new_id, map) in &clones {
            defs.push((*new_id, map[&value]));
        }
        rewrite_uses(f, value, &defs);
    }
    true
}

#[cfg(test)]
mod tests {
    use scorch_ir::interp::{Env, InterpError, call};
    use scorch_ir::print::print_function;
    use scorch_ir::verify::verify;
    use scorch_ir::{InstKind, Module};
    use scorch_sema::FuncId;

    use crate::test_support::compile;
    use crate::{OptLevel, Pass, optimize};

    use super::Rotate;

    const LOOP_SRC: &str = r#"
fn sum_squares(n: int) -> int {
    var total = 0;
    for i in 0..n {
        total += i * i;
    }
    return total;
}

fn fib_iter(n: int) -> int {
    var a = 0;
    var b = 1;
    var i = 0;
    while i < n {
        let t = a + b;
        a = b;
        b = t;
        i += 1;
    }
    return a;
}

fn is_prime(n: int) -> int {
    if n < 2 {
        return 0;
    }
    var d = 2;
    while d * d <= n {
        if n % d == 0 {
            return 0;
        }
        d += 1;
    }
    return 1;
}

fn header_uses_before(n: int) -> int {
    let limit = n * 2;
    var i = 0;
    var total = 0;
    while i < limit {
        total += i;
        i += 1;
    }
    return total;
}

fn break_loop(n: int) -> int {
    var i = 0;
    var total = 0;
    while i < n {
        if i == 3 {
            break;
        }
        total += i;
        i += 1;
    }
    return total;
}
"#;

    fn run(m: &Module, name: &str, args: &[i32]) -> Result<Option<i32>, InterpError> {
        let index = m
            .funcs
            .iter()
            .position(|f| f.name == name)
            .expect("function");
        let mut env = Env::new(1_000_000);
        call(m, FuncId(index as u32), args, &mut env)
    }

    #[test]
    fn rotate_is_idempotent() {
        let before = compile(LOOP_SRC);
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = Rotate;
        assert!(pass.run(&mut after), "expected rotate to change loops");
        assert_eq!(verify(&after), Ok(()));
        assert!(
            !pass.run(&mut after),
            "second rotate run must be a no-op"
        );
        assert_eq!(verify(&after), Ok(()));
    }

    #[test]
    fn rotate_rewrites_interpolated_uses() {
        let src = r#"
fn walk(n: int) {
    var i = 0;
    while i < n {
        run "say {i}";
        i += 1;
    }
    run "say done {i}";
}
"#;
        let before = compile(src);
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        assert!(Rotate.run(&mut after));
        assert_eq!(verify(&after), Ok(()));
        let index = before.funcs.iter().position(|f| f.name == "walk").expect("walk");
        for n in [0, 1, 3] {
            let mut env_before = Env::new(1_000_000);
            call(&before, FuncId(index as u32), &[n], &mut env_before).expect("before");
            let mut env_after = Env::new(1_000_000);
            call(&after, FuncId(index as u32), &[n], &mut env_after).expect("after");
            assert_eq!(env_before.raw_log, env_after.raw_log, "n = {n}");
        }
    }

    #[test]
    fn rotate_keeps_semantics() {
        let before = compile(LOOP_SRC);
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = Rotate;
        assert!(pass.run(&mut after));
        assert_eq!(verify(&after), Ok(()));

        let cases: &[(&str, &[i32])] = &[
            ("sum_squares", &[0, 1, 2, 5, 10, -3]),
            ("fib_iter", &[0, 1, 2, 5, 10]),
            ("is_prime", &[0, 1, 2, 3, 4, 5, 7, 9, 15, 17, 25, 49]),
            ("header_uses_before", &[0, 1, 3, 5, -2]),
            ("break_loop", &[0, 1, 3, 4, 7, 10]),
        ];
        for &(name, _) in cases {
            let before_fn = before.funcs.iter().find(|f| f.name == name).expect("fn");
            let after_fn = after.funcs.iter().find(|f| f.name == name).expect("fn");
            assert_ne!(
                print_function(before_fn),
                print_function(after_fn),
                "{name} was not rotated"
            );
        }
        for &(name, args) in cases {
            for &arg in args {
                let expected = run(&before, name, &[arg]);
                let got = run(&after, name, &[arg]);
                assert_eq!(got, expected, "{name}({arg})");
            }
        }
    }

    const IS_PRIME_SRC: &str = r#"
fn is_prime(n: int) -> int {
    if n < 2 {
        return 0;
    }
    var d = 2;
    while d * d <= n {
        if n % d == 0 {
            return 0;
        }
        d += 1;
    }
    return 1;
}
"#;

    #[test]
    fn rotate_does_not_peel_body() {
        let rem_blocks = |m: &Module| {
            m.funcs[0]
                .blocks
                .iter()
                .filter(|b| {
                    b.insts.iter().any(|inst| {
                        matches!(
                            inst.kind,
                            InstKind::Binary(scorch_ir::BinOp::Rem, _, _)
                        )
                    })
                })
                .count()
        };

        let mut m = compile(IS_PRIME_SRC);
        assert_eq!(verify(&m), Ok(()));
        let mut pass = Rotate;
        assert!(pass.run(&mut m));
        assert_eq!(verify(&m), Ok(()));
        assert!(!pass.run(&mut m));
        assert_eq!(verify(&m), Ok(()));
        assert_eq!(rem_blocks(&m), 1, "loop body was duplicated");

        let mut opt = compile(IS_PRIME_SRC);
        optimize(&mut opt, OptLevel::O2);
        assert_eq!(verify(&opt), Ok(()));
        assert_eq!(rem_blocks(&opt), 1, "O2 duplicated the loop body");
    }

    #[test]
    fn rotate_folds_entry() {
        let mut m = compile(IS_PRIME_SRC);
        assert_eq!(verify(&m), Ok(()));
        optimize(&mut m, OptLevel::O2);
        assert_eq!(verify(&m), Ok(()));
        let f = &m.funcs[0];
        let text = print_function(f);
        assert!(
            text.contains("iconst 4"),
            "entry header test should fold 2 * 2 to 4:\n{text}"
        );
        let folded_blocks: Vec<_> = f
            .blocks
            .iter()
            .filter(|b| {
                b.insts
                    .iter()
                    .any(|inst| matches!(inst.kind, InstKind::Iconst(4)))
            })
            .collect();
        assert!(!folded_blocks.is_empty());
        for block in folded_blocks {
            assert!(
                !block
                    .insts
                    .iter()
                    .any(|inst| matches!(inst.kind, InstKind::Binary(scorch_ir::BinOp::Mul, ..))),
                "folded entry check still multiplies:\n{text}"
            );
        }
    }
}
