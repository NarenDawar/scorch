use std::collections::{HashMap, HashSet};

use scorch_ir::cfg_utils::predecessors;
use scorch_ir::dom::{dominates, idoms};
use scorch_ir::{
    BinOp, BlockCall, BlockId, Function, Inst, InstKind, Module, RawPart, Terminator, Value,
};
use scorch_sema::Ty;
use scorch_syntax::span::Span;

use crate::{Pass, const_map, replace_all_uses};

pub struct Strength;

impl Pass for Strength {
    fn name(&self) -> &'static str {
        "strength"
    }

    fn run(&mut self, m: &mut Module) -> bool {
        let mut changed = false;
        for f in &mut m.funcs {
            if strength_function(f) {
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

fn call_ref(term: &Terminator, slot: Slot) -> &BlockCall {
    match (term, slot) {
        (Terminator::Jump(call), Slot::Jump) => call,
        (Terminator::Branch { then, .. }, Slot::Then) => then,
        (Terminator::Branch { els, .. }, Slot::Else) => els,
        _ => unreachable!("edge slot does not match terminator"),
    }
}

fn call_mut(term: &mut Terminator, slot: Slot) -> &mut BlockCall {
    match (term, slot) {
        (Terminator::Jump(call), Slot::Jump) => call,
        (Terminator::Branch { then, .. }, Slot::Then) => then,
        (Terminator::Branch { els, .. }, Slot::Else) => els,
        _ => unreachable!("edge slot does not match terminator"),
    }
}

fn incoming_edges(f: &Function, target: BlockId) -> Vec<(BlockId, Slot)> {
    let mut edges = Vec::new();
    for (index, block) in f.blocks.iter().enumerate() {
        let source = BlockId(index as u32);
        match &block.term {
            Terminator::Jump(call) => {
                if call.block == target {
                    edges.push((source, Slot::Jump));
                }
            }
            Terminator::Branch { then, els, .. } => {
                if then.block == target {
                    edges.push((source, Slot::Then));
                }
                if els.block == target {
                    edges.push((source, Slot::Else));
                }
            }
            Terminator::Return(_) | Terminator::Unreachable => {}
        }
    }
    edges
}

#[derive(Clone)]
struct Def {
    block: usize,
    kind: InstKind,
}

fn snapshot_defs(f: &Function) -> HashMap<Value, Def> {
    let mut defs = HashMap::new();
    for (bi, block) in f.blocks.iter().enumerate() {
        for inst in &block.insts {
            if let Some(result) = inst.result {
                defs.insert(
                    result,
                    Def {
                        block: bi,
                        kind: inst.kind.clone(),
                    },
                );
            }
        }
    }
    defs
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Linear {
    k: i32,
    b: i32,
}

fn linear(
    defs: &HashMap<Value, Def>,
    loop_blocks: &HashSet<usize>,
    consts: &HashMap<Value, i32>,
    i: Value,
    v: Value,
    depth: u32,
) -> Option<Linear> {
    if v == i {
        return Some(Linear { k: 1, b: 0 });
    }
    if depth > 32 {
        return None;
    }
    let def = defs.get(&v)?;
    if !loop_blocks.contains(&def.block) {
        return None;
    }
    match &def.kind {
        InstKind::Copy(a) => linear(defs, loop_blocks, consts, i, *a, depth + 1),
        InstKind::Neg(a) => linear(defs, loop_blocks, consts, i, *a, depth + 1).map(|l| Linear {
            k: l.k.wrapping_neg(),
            b: l.b.wrapping_neg(),
        }),
        InstKind::Binary(op, a, b) => match op {
            BinOp::Add => {
                if let Some(&n) = consts.get(b) {
                    let l = linear(defs, loop_blocks, consts, i, *a, depth + 1)?;
                    Some(Linear {
                        k: l.k,
                        b: l.b.wrapping_add(n),
                    })
                } else if let Some(&n) = consts.get(a) {
                    let l = linear(defs, loop_blocks, consts, i, *b, depth + 1)?;
                    Some(Linear {
                        k: l.k,
                        b: l.b.wrapping_add(n),
                    })
                } else {
                    None
                }
            }
            BinOp::Sub => {
                if let Some(&n) = consts.get(b) {
                    let l = linear(defs, loop_blocks, consts, i, *a, depth + 1)?;
                    Some(Linear {
                        k: l.k,
                        b: l.b.wrapping_sub(n),
                    })
                } else if let Some(&n) = consts.get(a) {
                    let l = linear(defs, loop_blocks, consts, i, *b, depth + 1)?;
                    Some(Linear {
                        k: l.k.wrapping_neg(),
                        b: n.wrapping_sub(l.b),
                    })
                } else {
                    None
                }
            }
            BinOp::Mul => {
                if let Some(&n) = consts.get(b) {
                    let l = linear(defs, loop_blocks, consts, i, *a, depth + 1)?;
                    Some(Linear {
                        k: l.k.wrapping_mul(n),
                        b: l.b.wrapping_mul(n),
                    })
                } else if let Some(&n) = consts.get(a) {
                    let l = linear(defs, loop_blocks, consts, i, *b, depth + 1)?;
                    Some(Linear {
                        k: l.k.wrapping_mul(n),
                        b: l.b.wrapping_mul(n),
                    })
                } else {
                    None
                }
            }
            _ => None,
        },
        _ => None,
    }
}

fn inst_uses_value(kind: &InstKind, v: Value) -> bool {
    match kind {
        InstKind::Iconst(_) | InstKind::ScoreLoad { .. } => false,
        InstKind::Binary(_, a, b) | InstKind::Cmp(_, a, b) => *a == v || *b == v,
        InstKind::Neg(a) | InstKind::Not(a) | InstKind::Copy(a) => *a == v,
        InstKind::Call(_, args) => args.contains(&v),
        InstKind::ScoreStore { value, .. } => *value == v,
        InstKind::ArrayLoad { index, .. } => *index == v,
        InstKind::ArrayStore { index, value, .. } => *index == v || *value == v,
        InstKind::RawCmd(parts) | InstKind::RawTest(parts) => {
            RawPart::values(parts).any(|part| part == v)
        }
    }
}

fn term_uses_value(term: &Terminator, v: Value) -> bool {
    match term {
        Terminator::Jump(call) => call.args.contains(&v),
        Terminator::Branch { cond, then, els } => {
            *cond == v || then.args.contains(&v) || els.args.contains(&v)
        }
        Terminator::Return(Some(value)) => *value == v,
        Terminator::Return(None) | Terminator::Unreachable => false,
    }
}

fn has_qualifying_use(
    f: &Function,
    defs: &HashMap<Value, Def>,
    loop_blocks: &HashSet<usize>,
    consts: &HashMap<Value, i32>,
    i: Value,
    d: Value,
) -> bool {
    for block in &f.blocks {
        for inst in &block.insts {
            if !inst_uses_value(&inst.kind, d) {
                continue;
            }
            let covered = match inst.result {
                Some(result) => linear(defs, loop_blocks, consts, i, result, 0).is_some(),
                None => false,
            };
            if !covered {
                return true;
            }
        }
        if term_uses_value(&block.term, d) {
            return true;
        }
    }
    false
}

fn used_as_array_index(f: &Function, d: Value) -> bool {
    f.blocks.iter().flat_map(|block| &block.insts).any(|inst| {
        matches!(
            &inst.kind,
            InstKind::ArrayLoad { index, .. } | InstKind::ArrayStore { index, .. }
                if *index == d
        )
    })
}

struct Candidate {
    d: Value,
    i: Value,
    pos: usize,
    c: i32,
    linear: Linear,
    case_b: bool,
    span: Span,
}

struct LoopEdges {
    latch: usize,
    back_slot: Slot,
    others: Vec<(BlockId, Slot)>,
}

fn fresh_value(f: &mut Function, ty: Ty) -> Value {
    let value = Value(f.value_types.len() as u32);
    f.value_types.push(ty);
    value
}

fn emit(
    f: &mut Function,
    block_idx: usize,
    kind: InstKind,
    ty: Ty,
    span: Span,
) -> Value {
    let result = fresh_value(f, ty);
    f.blocks[block_idx].insts.push(Inst {
        result: Some(result),
        kind,
        span,
    });
    result
}

#[allow(clippy::too_many_arguments)]
fn entry_arg(
    f: &mut Function,
    block_idx: usize,
    e0: Value,
    linear: Linear,
    span: Span,
    ty: Ty,
    consts: &HashMap<Value, i32>,
    defs: &HashMap<Value, Def>,
) -> Value {
    if let Some(&n) = consts.get(&e0) {
        let value = linear.k.wrapping_mul(n).wrapping_add(linear.b);
        return emit(f, block_idx, InstKind::Iconst(value), ty, span);
    }
    let mut e = e0;
    let mut b = linear.b;
    loop {
        let Some(def) = defs.get(&e) else {
            break;
        };
        match &def.kind {
            InstKind::Copy(x) => e = *x,
            InstKind::Binary(BinOp::Add, a, bv) => {
                if let Some(&n) = consts.get(bv) {
                    e = *a;
                    b = b.wrapping_add(linear.k.wrapping_mul(n));
                } else if let Some(&n) = consts.get(a) {
                    e = *bv;
                    b = b.wrapping_add(linear.k.wrapping_mul(n));
                } else {
                    break;
                }
            }
            InstKind::Binary(BinOp::Sub, a, bv) => {
                if let Some(&n) = consts.get(bv) {
                    e = *a;
                    b = b.wrapping_sub(linear.k.wrapping_mul(n));
                } else {
                    break;
                }
            }
            _ => break,
        }
    }
    let mut value = e;
    if linear.k != 1 {
        let kc = emit(f, block_idx, InstKind::Iconst(linear.k), ty, span);
        value = emit(
            f,
            block_idx,
            InstKind::Binary(BinOp::Mul, value, kc),
            ty,
            span,
        );
    }
    if b != 0 {
        let bc = emit(f, block_idx, InstKind::Iconst(b), ty, span);
        value = emit(
            f,
            block_idx,
            InstKind::Binary(BinOp::Add, value, bc),
            ty,
            span,
        );
    }
    value
}

fn create_stepped_param(
    f: &mut Function,
    h_idx: usize,
    edges: &LoopEdges,
    cand: &Candidate,
    consts: &HashMap<Value, i32>,
    defs: &HashMap<Value, Def>,
) -> Value {
    let ty = f.value_types[cand.i.0 as usize];
    let p = fresh_value(f, ty);
    f.blocks[h_idx].params.push(p);
    let span = cand.span;
    let l_idx = edges.latch;
    if cand.case_b {
        call_mut(&mut f.blocks[l_idx].term, edges.back_slot)
            .args
            .push(cand.i);
    } else {
        let step = cand.linear.k.wrapping_mul(cand.c);
        let n = emit(f, l_idx, InstKind::Iconst(step), ty, span);
        let next = emit(
            f,
            l_idx,
            InstKind::Binary(BinOp::Add, p, n),
            ty,
            span,
        );
        call_mut(&mut f.blocks[l_idx].term, edges.back_slot)
            .args
            .push(next);
    }
    for &(src, slot) in &edges.others {
        let e = call_ref(&f.blocks[src.0 as usize].term, slot).args[cand.pos];
        let arg = entry_arg(
            f,
            src.0 as usize,
            e,
            cand.linear,
            span,
            ty,
            consts,
            defs,
        );
        call_mut(&mut f.blocks[src.0 as usize].term, slot)
            .args
            .push(arg);
    }
    p
}

fn remove_def(f: &mut Function, d: Value) {
    for block in &mut f.blocks {
        if let Some(pos) = block
            .insts
            .iter()
            .position(|inst| inst.result == Some(d))
        {
            block.insts.remove(pos);
            return;
        }
    }
}

fn strength_function(f: &mut Function) -> bool {
    let mut changed = false;
    let mut changed_headers = 0usize;
    while changed_headers < 100 {
        let doms = idoms(f);
        let preds = predecessors(f);
        let consts = const_map(f);
        let defs = snapshot_defs(f);
        let mut processed = false;
        for h_idx in 1..f.blocks.len() {
            if process_header(f, h_idx, &doms, &preds, &consts, &defs) {
                processed = true;
                break;
            }
        }
        if !processed {
            break;
        }
        changed = true;
        changed_headers += 1;
    }
    changed
}

fn process_header(
    f: &mut Function,
    h_idx: usize,
    doms: &[Option<BlockId>],
    preds: &[Vec<BlockId>],
    consts: &HashMap<Value, i32>,
    defs: &HashMap<Value, Def>,
) -> bool {
    let h_id = BlockId(h_idx as u32);
    let incoming = incoming_edges(f, h_id);
    let back: Vec<(BlockId, Slot)> = incoming
        .iter()
        .copied()
        .filter(|&(src, _)| dominates(doms, h_id, src))
        .collect();
    if back.len() != 1 {
        return false;
    }
    let (l_id, l_slot) = back[0];
    let l_idx = l_id.0 as usize;

    let mut loop_blocks: HashSet<usize> = HashSet::new();
    loop_blocks.insert(h_idx);
    let mut worklist = Vec::new();
    if l_idx != h_idx && loop_blocks.insert(l_idx) {
        worklist.push(l_idx);
    }
    while let Some(b) = worklist.pop() {
        for &p in &preds[b] {
            let pi = p.0 as usize;
            if pi == h_idx {
                continue;
            }
            if loop_blocks.insert(pi) {
                worklist.push(pi);
            }
        }
    }

    let params = f.blocks[h_idx].params.clone();
    let back_args: Vec<Value> = call_ref(&f.blocks[l_idx].term, l_slot).args.clone();
    if params.len() != back_args.len() {
        return false;
    }

    let mut loop_vars: Vec<(Value, usize, i32)> = Vec::new();
    for (pos, &i) in params.iter().enumerate() {
        if let Some(l) = linear(defs, &loop_blocks, consts, i, back_args[pos], 0)
            && l.k == 1
            && l.b != 0
        {
            loop_vars.push((i, pos, l.b));
        }
    }
    if loop_vars.is_empty() {
        return false;
    }

    let back_arg_set: HashSet<Value> = back_args.iter().copied().collect();
    let mut candidates = Vec::new();
    let mut block_indices: Vec<usize> = loop_blocks.iter().copied().collect();
    block_indices.sort_unstable();
    for bi in block_indices {
        if !dominates(doms, BlockId(bi as u32), l_id) {
            continue;
        }
        for inst in &f.blocks[bi].insts {
            let Some(d) = inst.result else {
                continue;
            };
            if back_arg_set.contains(&d) {
                continue;
            }
            for &(i, pos, c) in &loop_vars {
                let Some(l) = linear(defs, &loop_blocks, consts, i, d, 0) else {
                    continue;
                };
                let qualifies = if l.k != 0 && l.k != 1 && l.k != -1 {
                    has_qualifying_use(f, defs, &loop_blocks, consts, i, d)
                } else if l.k == 1 && l.b == c.wrapping_neg() {
                    used_as_array_index(f, d)
                } else {
                    false
                };
                if qualifies {
                    candidates.push(Candidate {
                        d,
                        i,
                        pos,
                        c,
                        linear: l,
                        case_b: l.k == 1,
                        span: inst.span,
                    });
                    break;
                }
            }
        }
    }
    if candidates.is_empty() {
        return false;
    }

    let others: Vec<(BlockId, Slot)> = incoming
        .into_iter()
        .filter(|&(src, slot)| !(src == l_id && slot == l_slot))
        .collect();
    let edges = LoopEdges {
        latch: l_idx,
        back_slot: l_slot,
        others,
    };
    let mut groups: HashMap<(Value, i32, i32), Value> = HashMap::new();
    for cand in candidates {
        let key = (cand.i, cand.linear.k, cand.linear.b);
        let p = if let Some(&p) = groups.get(&key) {
            p
        } else {
            let p = create_stepped_param(f, h_idx, &edges, &cand, consts, defs);
            groups.insert(key, p);
            p
        };
        replace_all_uses(f, cand.d, p);
        remove_def(f, cand.d);
    }
    for (&(i, k, b), &p) in &groups {
        if k == 1 {
            reuse_after_loop(f, &loop_blocks, i, b, p);
        }
    }
    keep_test_last(f, l_idx);
    for (source, _) in edges.others {
        keep_test_last(f, source.0 as usize);
    }
    true
}

/// `p` is `i + b` inside a loop. A block after the loop that takes the last `i` as a
/// param `q` and only computes `q + b` from it takes that value instead, if it exists
/// already on every way in.
fn reuse_after_loop(
    f: &mut Function,
    loop_blocks: &HashSet<usize>,
    i: Value,
    b: i32,
    p: Value,
) {
    let consts = const_map(f);
    let defs = snapshot_defs(f);
    for x in (1..f.blocks.len()).filter(|x| !loop_blocks.contains(x)) {
        let edges = incoming_edges(f, BlockId(x as u32));
        if !edges.iter().any(|(source, _)| loop_blocks.contains(&(source.0 as usize))) {
            continue;
        }
        for pos in 0..f.blocks[x].params.len() {
            let q = f.blocks[x].params[pos];
            let mut users = f
                .blocks
                .iter()
                .flat_map(|block| &block.insts)
                .filter(|inst| inst_uses_value(&inst.kind, q));
            let (Some(user), None) = (users.next(), users.next()) else {
                continue;
            };
            if f.blocks.iter().any(|block| term_uses_value(&block.term, q)) {
                continue;
            }
            let Some(d) = user.result else {
                continue;
            };
            if plus_const(&consts, &user.kind) != Some((q, b)) {
                continue;
            }
            let on_edge = |&(source, slot): &(BlockId, Slot)| {
                let arg = call_ref(&f.blocks[source.0 as usize].term, slot).args[pos];
                if arg == i {
                    return Some(p);
                }
                let (base, n) = plus_const(&consts, &defs.get(&arg)?.kind)?;
                (n.wrapping_add(b) == 0).then_some(base)
            };
            let Some(args) = edges.iter().map(on_edge).collect::<Option<Vec<Value>>>() else {
                continue;
            };
            for ((source, slot), arg) in edges.iter().zip(args) {
                call_mut(&mut f.blocks[source.0 as usize].term, *slot).args[pos] = arg;
            }
            replace_all_uses(f, d, q);
            remove_def(f, d);
        }
    }
}

/// `(x, n)` if an instruction computes `x + n` for a constant `n`.
fn plus_const(consts: &HashMap<Value, i32>, kind: &InstKind) -> Option<(Value, i32)> {
    match kind {
        InstKind::Binary(BinOp::Add, a, n) if consts.contains_key(n) => Some((*a, consts[n])),
        InstKind::Binary(BinOp::Add, n, a) if consts.contains_key(n) => Some((*a, consts[n])),
        InstKind::Binary(BinOp::Sub, a, n) if consts.contains_key(n) => {
            Some((*a, consts[n].wrapping_neg()))
        }
        _ => None,
    }
}

/// Moves a block's branch test behind the instructions added after it, because only
/// a test directly before the branch becomes part of it.
fn keep_test_last(f: &mut Function, block_idx: usize) {
    let block = &mut f.blocks[block_idx];
    let Terminator::Branch { cond, .. } = &block.term else {
        return;
    };
    let cond = *cond;
    let Some(at) = block.insts.iter().position(|inst| {
        inst.result == Some(cond) && matches!(inst.kind, InstKind::Cmp(..) | InstKind::Not(_))
    }) else {
        return;
    };
    if !block.insts[at + 1..].iter().any(|inst| inst_uses_value(&inst.kind, cond)) {
        block.insts[at..].rotate_left(1);
    }
}

#[cfg(test)]
mod tests {
    use scorch_ir::interp::{Env, InterpError, call};
    use scorch_ir::verify::verify;
    use scorch_ir::{BinOp, Function, InstKind, Module};
    use scorch_sema::FuncId;

    use super::Strength;
    use crate::dce::Dce;
    use crate::test_support::compile;
    use crate::{OptLevel, Pass, optimize};

    fn find_func<'a>(m: &'a Module, name: &str) -> &'a Function {
        m.funcs
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no function `{name}`"))
    }

    fn run_fn(m: &Module, name: &str, args: &[i32]) -> Result<Option<i32>, InterpError> {
        let index = m
            .funcs
            .iter()
            .position(|f| f.name == name)
            .unwrap_or_else(|| panic!("no function `{name}`"));
        let mut env = Env::new(1_000_000);
        call(m, FuncId(index as u32), args, &mut env)
    }

    #[test]
    fn multiplication_becomes_a_stepped_variable() {
        let src = r#"
fn f(n: int) -> int {
    var total = 0;
    for i in 0..n {
        total += i * 3 - 7;
    }
    return total;
}
"#;
        let before = compile(src);
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = Strength;
        assert!(pass.run(&mut after));
        let mut dce = Dce;
        dce.run(&mut after);
        assert_eq!(verify(&after), Ok(()));
        let muls = find_func(&after, "f")
            .blocks
            .iter()
            .flat_map(|block| &block.insts)
            .filter(|inst| matches!(inst.kind, InstKind::Binary(BinOp::Mul, ..)))
            .count();
        assert_eq!(muls, 0, "expected no Mul in loop after strength and dce");
        for n in [0, 1, 5, 40] {
            assert_eq!(
                run_fn(&before, "f", &[n]),
                run_fn(&after, "f", &[n]),
                "n = {n}"
            );
        }
    }

    #[test]
    fn wrapping_steps_match() {
        let src = r#"
fn f(n: int) -> int {
    var total = 0;
    for i in 0..n {
        total += i * 1000000007 + 5;
    }
    return total;
}
"#;
        let before = compile(src);
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = Strength;
        assert!(pass.run(&mut after));
        assert_eq!(verify(&after), Ok(()));
        for n in [0, 3, 50] {
            assert_eq!(
                run_fn(&before, "f", &[n]),
                run_fn(&after, "f", &[n]),
                "n = {n}"
            );
        }
    }

    #[test]
    fn stepped_index_is_reused_after_the_loop() {
        // `j + 1` is known on every way out of the first loop. The second one can
        // also be left with a `j` that never was a loop variable.
        for (start, reused) in [("n - 1", true), ("n * 2", false)] {
            let src = format!(
                r#"
var a: [int; 8];

export fn main(n: int) -> int {{
    a[2] = 5;
    a[1] = 9;
    var j = {start};
    while j >= 0 && a[j] > 3 {{
        a[j + 1] = a[j];
        j -= 1;
    }}
    a[j + 1] = 7;
    return a[0] + a[1] * 10 + a[2] * 100 + a[3] * 1000;
}}
"#
            );
            let mut plain = compile(&src);
            optimize(&mut plain, OptLevel::O1);
            let mut opt = compile(&src);
            optimize(&mut opt, OptLevel::O2);
            for n in [-1, 0, 1, 2, 3, 4, 20] {
                assert_eq!(
                    run_fn(&plain, "main", &[n]),
                    run_fn(&opt, "main", &[n]),
                    "n = {n}"
                );
            }
            let f = &opt.funcs[0];
            let consts = crate::const_map(f);
            let adds_one = f
                .blocks
                .iter()
                .flat_map(|b| &b.insts)
                .filter(|inst| super::plus_const(&consts, &inst.kind).is_some_and(|(_, n)| n == 1))
                .count();
            assert_eq!(adds_one == 0, reused, "{start}");
        }
    }

    #[test]
    fn previous_index_is_reused() {
        let src = r#"
var a: [int; 6];

fn sort_hash() -> int {
    a[0] = 5;
    a[1] = 2;
    a[2] = 4;
    a[3] = 1;
    a[4] = 3;
    a[5] = 0;
    var i = 1;
    while i < 6 {
        let key = a[i];
        var j = i - 1;
        while j >= 0 && a[j] > key {
            a[j + 1] = a[j];
            j -= 1;
        }
        a[j + 1] = key;
        i += 1;
    }
    var h = 0;
    for k in 0..6 {
        h = h * 31 + a[k];
    }
    return h;
}
"#;
        let before = compile(src);
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = Strength;
        let changed = pass.run(&mut after);
        assert_eq!(verify(&after), Ok(()));
        assert!(changed, "expected strength to change the sort loop");
        assert_eq!(
            run_fn(&before, "sort_hash", &[]),
            run_fn(&after, "sort_hash", &[])
        );
    }

    #[test]
    fn value_in_a_conditional_block_is_left_alone() {
        let src = r#"
fn f(n: int, x: int) -> int {
    var r = 0;
    for i in 0..n {
        if x > i {
            r += i * 3;
        }
    }
    return r;
}
"#;
        let mut m = compile(src);
        assert_eq!(verify(&m), Ok(()));
        let mut pass = Strength;
        assert!(!pass.run(&mut m));
        assert_eq!(verify(&m), Ok(()));
    }

    #[test]
    fn negative_and_reversed_steps() {
        let src = r#"
fn f(start: int, n: int) -> int {
    var total = 0;
    var i = start;
    var count = 0;
    while count < n {
        total += 10 - i * 4;
        i -= 2;
        count += 1;
    }
    return total;
}
"#;
        let before = compile(src);
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = Strength;
        assert!(pass.run(&mut after));
        assert_eq!(verify(&after), Ok(()));
        for start in [-3, 0, 2, 7] {
            for n in [0, 1, 4, 9] {
                assert_eq!(
                    run_fn(&before, "f", &[start, n]),
                    run_fn(&after, "f", &[start, n]),
                    "start = {start}, n = {n}"
                );
            }
        }
    }

    #[test]
    fn loop_with_continue_is_correct() {
        let src = r#"
fn f(n: int) -> int {
    var total = 0;
    for i in 0..n {
        if i % 2 == 0 {
            continue;
        }
        total += i * 5;
    }
    return total;
}
"#;
        let before = compile(src);
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = Strength;
        pass.run(&mut after);
        assert_eq!(verify(&after), Ok(()));
        for n in [0, 1, 2, 7, 20] {
            assert_eq!(
                run_fn(&before, "f", &[n]),
                run_fn(&after, "f", &[n]),
                "n = {n}"
            );
        }
    }
}
