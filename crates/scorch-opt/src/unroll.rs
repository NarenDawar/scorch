use std::collections::{HashMap, HashSet};

use scorch_ir::callgraph::{is_recursive_call, scc_ids};
use scorch_ir::cfg_utils::{predecessors, remove_unreachable};
use scorch_ir::dom::{dominates, idoms};
use scorch_ir::{
    BinOp, Block, BlockCall, BlockId, CmpOp, Function, Inst, InstKind, Module, Terminator, Value,
};
use scorch_sema::FuncId;
use scorch_sema::arith::{self, ArithOp};

use crate::Pass;
use crate::rotate::{map_kind, map_term};
use crate::ssa_update::{block_uses_value, rewrite_uses};

pub struct Unroll {
    pub max_trip: u32,
    pub max_insts: usize,
}

impl Default for Unroll {
    fn default() -> Self {
        Unroll {
            max_trip: 16,
            max_insts: 200,
        }
    }
}

impl Pass for Unroll {
    fn name(&self) -> &'static str {
        "unroll"
    }

    fn run(&mut self, m: &mut Module) -> bool {
        let sccs = scc_ids(m);
        let mut changed = false;
        for (fi, f) in m.funcs.iter_mut().enumerate() {
            if unroll_function(f, fi, &sccs, self) {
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

fn term_edges(term: &Terminator) -> Vec<(Slot, BlockId)> {
    match term {
        Terminator::Jump(call) => vec![(Slot::Jump, call.block)],
        Terminator::Branch { then, els, .. } => {
            vec![(Slot::Then, then.block), (Slot::Else, els.block)]
        }
        Terminator::Return(_) | Terminator::Unreachable => Vec::new(),
    }
}

fn edge_call(term: &Terminator, slot: Slot) -> &BlockCall {
    match (term, slot) {
        (Terminator::Jump(call), Slot::Jump) => call,
        (Terminator::Branch { then, .. }, Slot::Then) => then,
        (Terminator::Branch { els, .. }, Slot::Else) => els,
        _ => unreachable!("edge slot does not match terminator"),
    }
}

fn set_edge_target(term: &mut Terminator, slot: Slot, new_block: BlockId) {
    match (term, slot) {
        (Terminator::Jump(call), Slot::Jump) => call.block = new_block,
        (Terminator::Branch { then, .. }, Slot::Then) => then.block = new_block,
        (Terminator::Branch { els, .. }, Slot::Else) => els.block = new_block,
        _ => unreachable!("edge slot does not match terminator"),
    }
}

fn incoming_edges(f: &Function, target: BlockId) -> (Vec<(BlockId, Slot)>, bool) {
    let mut edges = Vec::new();
    let mut double = false;
    for (si, block) in f.blocks.iter().enumerate() {
        let src = BlockId(si as u32);
        match &block.term {
            Terminator::Jump(call) => {
                if call.block == target {
                    edges.push((src, Slot::Jump));
                }
            }
            Terminator::Branch { then, els, .. } => {
                if then.block == target {
                    edges.push((src, Slot::Then));
                }
                if els.block == target {
                    edges.push((src, Slot::Else));
                }
                if then.block == target && els.block == target {
                    double = true;
                }
            }
            Terminator::Return(_) | Terminator::Unreachable => {}
        }
    }
    (edges, double)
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

fn cmp_result(op: CmpOp, a: i32, b: i32) -> i32 {
    let yes = match op {
        CmpOp::Eq => a == b,
        CmpOp::Ne => a != b,
        CmpOp::Lt => a < b,
        CmpOp::Le => a <= b,
        CmpOp::Gt => a > b,
        CmpOp::Ge => a >= b,
    };
    if yes { 1 } else { 0 }
}

fn eval(
    f: &Function,
    defs: &HashMap<Value, (usize, usize)>,
    env: &HashMap<Value, i32>,
    v: Value,
    depth: u32,
) -> Option<i32> {
    if let Some(&n) = env.get(&v) {
        return Some(n);
    }
    if depth > 32 {
        return None;
    }
    let &(bi, ii) = defs.get(&v)?;
    match &f.blocks[bi].insts[ii].kind {
        InstKind::Iconst(n) => Some(*n),
        InstKind::Copy(a) => eval(f, defs, env, *a, depth + 1),
        InstKind::Neg(a) => eval(f, defs, env, *a, depth + 1).map(|x| x.wrapping_neg()),
        InstKind::Not(a) => {
            eval(f, defs, env, *a, depth + 1).map(|x| if x == 0 { 1 } else { 0 })
        }
        InstKind::Binary(op, a, b) => {
            let x = eval(f, defs, env, *a, depth + 1)?;
            let y = eval(f, defs, env, *b, depth + 1)?;
            Some(arith::apply(map_bin(*op), x, y))
        }
        InstKind::Cmp(op, a, b) => {
            let x = eval(f, defs, env, *a, depth + 1)?;
            let y = eval(f, defs, env, *b, depth + 1)?;
            Some(cmp_result(*op, x, y))
        }
        _ => None,
    }
}

fn build_defs(f: &Function) -> HashMap<Value, (usize, usize)> {
    let mut defs = HashMap::new();
    for (bi, block) in f.blocks.iter().enumerate() {
        for (ii, inst) in block.insts.iter().enumerate() {
            if let Some(result) = inst.result {
                defs.insert(result, (bi, ii));
            }
        }
    }
    defs
}

#[allow(clippy::too_many_arguments)]
fn evaluate(
    f: &Function,
    defs: &HashMap<Value, (usize, usize)>,
    h_idx: usize,
    entry_args: &[Value],
    back_args: &[Value],
    c_idx: usize,
    loop_blocks: &HashSet<usize>,
    c_is_l: bool,
    max_trip: u32,
) -> Option<u32> {
    let h = &f.blocks[h_idx];
    let Terminator::Branch { cond, then, els } = &f.blocks[c_idx].term else {
        return None;
    };
    let then_outside = !loop_blocks.contains(&(then.block.0 as usize));
    let outside_target = if then_outside { then.block } else { els.block };
    let empty = HashMap::new();
    let mut env = HashMap::new();
    for (&param, &arg) in h.params.iter().zip(entry_args.iter()) {
        if let Some(v) = eval(f, defs, &empty, arg, 0) {
            env.insert(param, v);
        }
    }
    let limit = if c_is_l {
        max_trip as u64
    } else {
        max_trip as u64 + 1
    };
    let mut k: u64 = 0;
    loop {
        if k + 1 > limit {
            return None;
        }
        let cond_value = eval(f, defs, &env, *cond, 0)?;
        let chosen = if cond_value != 0 { then.block } else { els.block };
        if chosen == outside_target {
            return Some((k + 1) as u32);
        }
        let mut next = HashMap::new();
        for (&param, &arg) in h.params.iter().zip(back_args.iter()) {
            if let Some(v) = eval(f, defs, &env, arg, 0) {
                next.insert(param, v);
            }
        }
        env = next;
        k += 1;
    }
}

fn map_target(
    call: &mut BlockCall,
    c: usize,
    copies: usize,
    h_id: BlockId,
    loop_blocks: &HashSet<usize>,
    block_map: &[HashMap<BlockId, BlockId>],
) {
    let target = call.block;
    if target == h_id {
        if c + 1 < copies {
            call.block = block_map[c + 1][&h_id];
        }
    } else if loop_blocks.contains(&(target.0 as usize)) {
        call.block = block_map[c][&target];
    }
}

fn fix_edges(
    term: &mut Terminator,
    c: usize,
    copies: usize,
    h_id: BlockId,
    loop_blocks: &HashSet<usize>,
    block_map: &[HashMap<BlockId, BlockId>],
) {
    match term {
        Terminator::Jump(call) => {
            map_target(call, c, copies, h_id, loop_blocks, block_map)
        }
        Terminator::Branch { then, els, .. } => {
            map_target(then, c, copies, h_id, loop_blocks, block_map);
            map_target(els, c, copies, h_id, loop_blocks, block_map);
        }
        Terminator::Return(_) | Terminator::Unreachable => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn clone_loop(
    f: &mut Function,
    h_idx: usize,
    l_idx: usize,
    c_idx: usize,
    copies: u32,
    entry_src: BlockId,
    entry_slot: Slot,
    loop_list: &[usize],
    loop_blocks: &HashSet<usize>,
) {
    let copy_count = copies as usize;
    let orig_len = f.blocks.len();
    let mut maps: Vec<HashMap<Value, Value>> = vec![HashMap::new(); copy_count];
    let mut block_map: Vec<HashMap<BlockId, BlockId>> = vec![HashMap::new(); copy_count];
    let mut next_block = orig_len as u32;
    for c in 0..copy_count {
        for &b_idx in loop_list {
            let b_id = BlockId(b_idx as u32);
            let values: Vec<Value> = {
                let b = &f.blocks[b_idx];
                b.params
                    .iter()
                    .copied()
                    .chain(b.insts.iter().filter_map(|inst| inst.result))
                    .collect()
            };
            for old in values {
                let ty = f.value_types[old.0 as usize];
                let fresh = Value(f.value_types.len() as u32);
                f.value_types.push(ty);
                maps[c].insert(old, fresh);
            }
            block_map[c].insert(b_id, BlockId(next_block));
            next_block += 1;
        }
    }
    let h_id = BlockId(h_idx as u32);
    for c in 0..copy_count {
        for &b_idx in loop_list {
            let b_id = BlockId(b_idx as u32);
            debug_assert_eq!(block_map[c][&b_id].0 as usize, f.blocks.len());
            let orig = f.blocks[b_idx].clone();
            let map = &maps[c];
            let params: Vec<Value> = orig.params.iter().map(|p| map[p]).collect();
            let insts: Vec<Inst> = orig
                .insts
                .iter()
                .map(|inst| Inst {
                    result: inst.result.map(|r| map[&r]),
                    kind: map_kind(&inst.kind, map),
                    span: inst.span,
                })
                .collect();
            let mut term = map_term(&orig.term, map);
            if b_idx == c_idx {
                let Terminator::Branch { then, .. } = &orig.term else {
                    unreachable!("controlling block must branch");
                };
                let then_inside = loop_blocks.contains(&(then.block.0 as usize));
                let Terminator::Branch {
                    then: mapped_then,
                    els: mapped_els,
                    ..
                } = term
                else {
                    unreachable!("mapped controlling term must branch");
                };
                let mut chosen = if c + 1 < copy_count {
                    if then_inside { mapped_then } else { mapped_els }
                } else if then_inside {
                    mapped_els
                } else {
                    mapped_then
                };
                map_target(&mut chosen, c, copy_count, h_id, loop_blocks, &block_map);
                term = Terminator::Jump(chosen);
            } else {
                fix_edges(&mut term, c, copy_count, h_id, loop_blocks, &block_map);
            }
            if c + 1 == copy_count && l_idx != c_idx && b_idx == l_idx {
                term = Terminator::Unreachable;
            }
            f.blocks.push(Block {
                params,
                insts,
                term,
            });
        }
    }
    let first_h = block_map[0][&h_id];
    set_edge_target(
        &mut f.blocks[entry_src.0 as usize].term,
        entry_slot,
        first_h,
    );
    let mut outside: Vec<(Value, usize)> = Vec::new();
    for &b_idx in loop_list {
        let values: Vec<Value> = {
            let b = &f.blocks[b_idx];
            b.params
                .iter()
                .copied()
                .chain(b.insts.iter().filter_map(|inst| inst.result))
                .collect()
        };
        for v in values {
            let mut used = false;
            for b2 in 0..orig_len {
                if loop_blocks.contains(&b2) {
                    continue;
                }
                if block_uses_value(&f.blocks[b2], v) {
                    used = true;
                    break;
                }
            }
            if used {
                outside.push((v, b_idx));
            }
        }
    }
    for &b_idx in loop_list {
        let block = &mut f.blocks[b_idx];
        block.params.clear();
        block.insts.clear();
        block.term = Terminator::Unreachable;
    }
    disarm_unreachable(f);
    for (v, d_idx) in outside {
        let d_id = BlockId(d_idx as u32);
        let defs: Vec<(BlockId, Value)> = (0..copy_count)
            .map(|c| (block_map[c][&d_id], maps[c][&v]))
            .collect();
        rewrite_uses(f, v, &defs);
    }
    remove_unreachable(f);
}

fn disarm_unreachable(f: &mut Function) {
    let count = f.blocks.len();
    let mut reachable = vec![false; count];
    reachable[0] = true;
    let mut stack = vec![0usize];
    while let Some(b) = stack.pop() {
        let mut targets = Vec::new();
        match &f.blocks[b].term {
            Terminator::Jump(call) => targets.push(call.block.0 as usize),
            Terminator::Branch { then, els, .. } => {
                targets.push(then.block.0 as usize);
                targets.push(els.block.0 as usize);
            }
            Terminator::Return(_) | Terminator::Unreachable => {}
        }
        for target in targets {
            if !reachable[target] {
                reachable[target] = true;
                stack.push(target);
            }
        }
    }
    for (index, &live) in reachable.iter().enumerate() {
        if !live {
            let block = &mut f.blocks[index];
            block.params.clear();
            block.insts.clear();
            block.term = Terminator::Unreachable;
        }
    }
}

fn unroll_once(
    f: &mut Function,
    fi: usize,
    sccs: &[Option<usize>],
    max_trip: u32,
    max_insts: usize,
) -> bool {
    let doms = idoms(f);
    let defs = build_defs(f);
    let preds = predecessors(f);
    let mut back_headers: HashSet<usize> = HashSet::new();
    for (li, block) in f.blocks.iter().enumerate() {
        let src = BlockId(li as u32);
        for (_, target) in term_edges(&block.term) {
            if dominates(&doms, target, src) {
                back_headers.insert(target.0 as usize);
            }
        }
    }
    let block_count = f.blocks.len();
    for h_idx in 0..block_count {
        let h_id = BlockId(h_idx as u32);
        let (incoming, double) = incoming_edges(f, h_id);
        if double || incoming.len() != 2 {
            continue;
        }
        let back: Vec<_> = incoming
            .iter()
            .copied()
            .filter(|(src, _)| dominates(&doms, h_id, *src))
            .collect();
        let entry: Vec<_> = incoming
            .iter()
            .copied()
            .filter(|(src, _)| !dominates(&doms, h_id, *src))
            .collect();
        if back.len() != 1 || entry.len() != 1 {
            continue;
        }
        let (l_id, l_slot) = back[0];
        let (entry_src, entry_slot) = entry[0];
        let l_idx = l_id.0 as usize;
        let mut loop_blocks: HashSet<usize> = HashSet::new();
        loop_blocks.insert(h_idx);
        let mut worklist = Vec::new();
        if loop_blocks.insert(l_idx) {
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
        if loop_blocks
            .iter()
            .any(|&b| b != h_idx && back_headers.contains(&b))
        {
            continue;
        }
        let mut recursive = false;
        'check: for &b_idx in &loop_blocks {
            for inst in &f.blocks[b_idx].insts {
                if let InstKind::Call(callee, _) = &inst.kind
                    && is_recursive_call(sccs, FuncId(fi as u32), *callee)
                {
                    recursive = true;
                    break 'check;
                }
            }
        }
        if recursive {
            continue;
        }
        let mut loop_list: Vec<usize> = loop_blocks.iter().copied().collect();
        loop_list.sort_unstable();
        let instructions: usize = loop_list
            .iter()
            .map(|&b| f.blocks[b].insts.len())
            .sum();
        let entry_args = edge_call(&f.blocks[entry_src.0 as usize].term, entry_slot)
            .args
            .clone();
        let back_args = edge_call(&f.blocks[l_idx].term, l_slot).args.clone();
        let mut selected = None;
        for &c_idx in &loop_list {
            let c_id = BlockId(c_idx as u32);
            if !dominates(&doms, c_id, l_id) {
                continue;
            }
            let Terminator::Branch { then, els, .. } = &f.blocks[c_idx].term else {
                continue;
            };
            let then_in = loop_blocks.contains(&(then.block.0 as usize));
            let els_in = loop_blocks.contains(&(els.block.0 as usize));
            if then_in == els_in {
                continue;
            }
            let Some(copies) = evaluate(
                f,
                &defs,
                h_idx,
                &entry_args,
                &back_args,
                c_idx,
                &loop_blocks,
                c_idx == l_idx,
                max_trip,
            ) else {
                continue;
            };
            if (copies as u64) * (instructions as u64) > max_insts as u64 {
                continue;
            }
            selected = Some((c_idx, copies));
            break;
        }
        let Some((c_idx, copies)) = selected else {
            continue;
        };
        clone_loop(
            f,
            h_idx,
            l_idx,
            c_idx,
            copies,
            entry_src,
            entry_slot,
            &loop_list,
            &loop_blocks,
        );
        return true;
    }
    false
}

fn unroll_function(f: &mut Function, fi: usize, sccs: &[Option<usize>], opts: &Unroll) -> bool {
    let mut changed = false;
    for _ in 0..16 {
        if !unroll_once(f, fi, sccs, opts.max_trip, opts.max_insts) {
            break;
        }
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use scorch_ir::dom::{dominates, idoms};
    use scorch_ir::interp::{Env, InterpError, call};
    use scorch_ir::verify::verify;
    use scorch_ir::{BlockId, Function, Module, Terminator};
    use scorch_sema::FuncId;

    use crate::test_support::compile;
    use crate::{OptLevel, Pass, optimize};

    use super::Unroll;

    fn run(
        m: &Module,
        name: &str,
        args: &[i32],
    ) -> (Result<Option<i32>, InterpError>, Vec<String>) {
        let index = m
            .funcs
            .iter()
            .position(|f| f.name == name)
            .expect("function");
        let mut env = Env::new(1_000_000);
        let result = call(m, FuncId(index as u32), args, &mut env);
        (result, env.raw_log)
    }

    fn unroll_once(src: &str) -> (Module, Module, bool) {
        let before = compile(src);
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = Unroll::default();
        let changed = pass.run(&mut after);
        assert_eq!(verify(&after), Ok(()));
        (before, after, changed)
    }

    fn back_edges(f: &Function) -> Vec<(BlockId, BlockId)> {
        let doms = idoms(f);
        let mut edges = Vec::new();
        for (li, block) in f.blocks.iter().enumerate() {
            let source = BlockId(li as u32);
            let mut targets = Vec::new();
            match &block.term {
                Terminator::Jump(call) => targets.push(call.block),
                Terminator::Branch { then, els, .. } => {
                    targets.push(then.block);
                    targets.push(els.block);
                }
                Terminator::Return(_) | Terminator::Unreachable => {}
            }
            for target in targets {
                if dominates(&doms, target, source) {
                    edges.push((source, target));
                }
            }
        }
        edges
    }

    fn for_src(bound: i32) -> String {
        format!(
            r#"
fn f() -> int {{
    var total = 0;
    for i in 0..{bound} {{
        total += i;
    }}
    return total;
}}
"#
        )
    }

    #[test]
    fn unrolls_constant_for_loops_up_to_limit() {
        for (bound, expect_changed) in [(0, true), (1, true), (16, true), (17, false)] {
            let (before, after, changed) = unroll_once(&for_src(bound));
            assert_eq!(changed, expect_changed, "N = {bound}");
            let edges = back_edges(&after.funcs[0]);
            if expect_changed {
                assert!(edges.is_empty(), "N = {bound} left back edges: {edges:?}");
            } else {
                assert!(!edges.is_empty(), "N = {bound} should keep its loop");
            }
            assert_eq!(
                run(&before, "f", &[]).0,
                run(&after, "f", &[]).0,
                "N = {bound}"
            );
        }
    }

    #[test]
    fn o2_unrolls_constant_for_loops_up_to_limit() {
        for (bound, unrolled) in [(0, true), (1, true), (16, true), (17, false)] {
            let before = compile(&for_src(bound));
            let mut after = before.clone();
            optimize(&mut after, OptLevel::O2);
            assert_eq!(verify(&after), Ok(()));
            let edges = back_edges(&after.funcs[0]);
            if unrolled {
                assert!(edges.is_empty(), "N = {bound} left back edges: {edges:?}");
            } else {
                assert!(!edges.is_empty(), "N = {bound} should keep its loop");
            }
            assert_eq!(
                run(&before, "f", &[]).0,
                run(&after, "f", &[]).0,
                "N = {bound}"
            );
        }
    }

    #[test]
    fn unroll_preserves_down_counting_step_three_and_wrap() {
        let cases = [
            (
                r#"
fn f() -> int {
    var total = 0;
    var i = 5;
    while i > 0 {
        total += i;
        i -= 1;
    }
    return total;
}
"#,
                15,
            ),
            (
                r#"
fn f() -> int {
    var total = 0;
    var i = 0;
    while i < 10 {
        total += i;
        i += 3;
    }
    return total;
}
"#,
                18,
            ),
            (
                r#"
fn f() -> int {
    var total = 0;
    var i = 2147483645;
    while i > 0 {
        total += 1;
        i += 1;
    }
    return total;
}
"#,
                3,
            ),
        ];
        for (src, expected) in cases {
            let (before, after, changed) = unroll_once(src);
            assert!(changed, "loop was not unrolled:\n{src}");
            assert!(back_edges(&after.funcs[0]).is_empty());
            assert_eq!(run(&before, "f", &[]).0, Ok(Some(expected)));
            assert_eq!(run(&after, "f", &[]).0, Ok(Some(expected)));
        }
    }

    #[test]
    fn unroll_preserves_break_and_loop_values() {
        let break_src = r#"
fn f(limit: int) -> int {
    var total = 0;
    var i = 0;
    while i < 6 {
        if i == limit {
            break;
        }
        total += i;
        i += 1;
    }
    return total;
}
"#;
        let (before, after, changed) = unroll_once(break_src);
        assert!(changed, "constant trip loop with runtime break should unroll");
        assert!(back_edges(&after.funcs[0]).is_empty());
        for limit in [-1, 0, 1, 3, 5, 6, 10] {
            assert_eq!(
                run(&before, "f", &[limit]).0,
                run(&after, "f", &[limit]).0,
                "limit={limit}"
            );
        }

        let value_src = r#"
fn f(x: int) -> int {
    var last = 0;
    for i in 0..5 {
        last = i * 2 + x;
    }
    return last;
}
"#;
        let (before, after, changed) = unroll_once(value_src);
        assert!(changed, "loop should unroll although it uses x");
        assert!(back_edges(&after.funcs[0]).is_empty());
        for x in [0, 7, -3] {
            assert_eq!(
                run(&before, "f", &[x]).0,
                run(&after, "f", &[x]).0,
                "x={x}"
            );
        }
    }

    #[test]
    fn unroll_handles_nested_loops() {
        let inner_only = r#"
fn f(n: int) -> int {
    var total = 0;
    for i in 0..n {
        for j in 0..3 {
            total += i + j;
        }
    }
    return total;
}
"#;
        let (before, after, changed) = unroll_once(inner_only);
        assert!(changed);
        let edges = back_edges(&after.funcs[0]);
        assert_eq!(edges.len(), 1, "only inner loop should unroll: {edges:?}");
        for n in [0, 1, 5] {
            assert_eq!(
                run(&before, "f", &[n]).0,
                run(&after, "f", &[n]).0,
                "n={n}"
            );
        }

        let nested = r#"
fn f() -> int {
    var total = 0;
    for i in 0..3 {
        for j in 0..2 {
            total += i * j;
        }
    }
    return total;
}
"#;
        let (before, after, changed) = unroll_once(nested);
        assert!(changed);
        assert!(back_edges(&after.funcs[0]).is_empty());
        assert_eq!(run(&before, "f", &[]).0, Ok(Some(3)));
        assert_eq!(run(&after, "f", &[]).0, Ok(Some(3)));
    }

    #[test]
    fn unroll_respects_instruction_budget() {
        let raws: String = (0..9)
            .map(|k| format!("        run \"a{k}\";\n"))
            .collect();
        let src = format!(
            r#"
fn f() -> int {{
    var total = 0;
    var i = 0;
    while i < 16 {{
        total += i;
{raws}        i += 1;
    }}
    return total;
}}
"#
        );
        let (before, after, changed) = unroll_once(&src);
        assert!(!changed, "over-budget loop must stay");
        assert_eq!(before, after);
        assert!(!back_edges(&after.funcs[0]).is_empty());

        let mut m = compile(&src);
        optimize(&mut m, OptLevel::O2);
        assert_eq!(verify(&m), Ok(()));
        assert!(
            !back_edges(&m.funcs[0]).is_empty(),
            "O2 must not unroll an over-budget loop"
        );

        let mut generous = compile(&src);
        let mut pass = Unroll {
            max_trip: 16,
            max_insts: 1000,
        };
        assert!(pass.run(&mut generous));
        assert_eq!(verify(&generous), Ok(()));
        assert!(back_edges(&generous.funcs[0]).is_empty());
    }

    #[test]
    fn unroll_preserves_raw_command_order() {
        let src = r#"
fn f() -> int {
    var total = 0;
    for i in 0..4 {
        total += i * i;
        run "say {i} {total}";
    }
    run "say done {total}";
    return total;
}
"#;
        let (before, after, changed) = unroll_once(src);
        assert!(changed);
        let (rb, log_b) = run(&before, "f", &[]);
        let (ra, log_a) = run(&after, "f", &[]);
        assert_eq!(rb, ra);
        assert_eq!(log_b.len(), 5);
        assert_eq!(log_b, log_a);
    }

    #[test]
    fn unroll_is_idempotent() {
        let mut m = compile(&for_src(3));
        let mut pass = Unroll::default();
        assert!(pass.run(&mut m));
        assert_eq!(verify(&m), Ok(()));
        let after = m.clone();
        assert!(!pass.run(&mut m));
        assert_eq!(m, after);

        let runtime = r#"
fn f(n: int) -> int {
    var total = 0;
    var i = 0;
    while i < n {
        total += i;
        i += 1;
    }
    return total;
}
"#;
        let mut m = compile(runtime);
        let before = m.clone();
        assert!(!pass.run(&mut m));
        assert_eq!(m, before);
    }
}
