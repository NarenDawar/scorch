use std::collections::HashMap;

use scorch_ir::cfg_utils::remove_unreachable;
use scorch_ir::{
    BinOp, Block, BlockCall, BlockId, CmpOp, Function, Inst, InstKind, Module, Terminator, Value,
};
use scorch_sema::Ty;
use scorch_sema::arith::{self, ArithOp};
use scorch_syntax::span::{FileId, Span};

use crate::{Pass, const_map};

pub struct Thread;

impl Pass for Thread {
    fn name(&self) -> &'static str {
        "thread"
    }

    fn run(&mut self, m: &mut Module) -> bool {
        let mut changed = false;
        for f in &mut m.funcs {
            if thread_function(f) {
                changed = true;
            }
        }
        changed
    }
}

const MAX_REWRITES: usize = 64;

fn thread_function(f: &mut Function) -> bool {
    let mut any = false;
    for _ in 0..MAX_REWRITES {
        if !thread_once(f) {
            break;
        }
        remove_unreachable(f);
        any = true;
    }
    any
}

#[derive(Clone, Copy)]
enum Side {
    Then,
    Else,
}

#[derive(Clone, Copy)]
struct InstInfo {
    ty: Ty,
    known: Option<i32>,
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

fn term_edges(term: &Terminator, j_id: BlockId) -> Vec<(BlockCall, Option<(Value, Side)>)> {
    let mut edges = Vec::new();
    match term {
        Terminator::Jump(call) if call.block == j_id => edges.push((call.clone(), None)),
        Terminator::Branch { cond, then, els } => {
            if then.block == j_id {
                edges.push((then.clone(), Some((*cond, Side::Then))));
            }
            if els.block == j_id {
                edges.push((els.clone(), Some((*cond, Side::Else))));
            }
        }
        _ => {}
    }
    edges
}

fn edge_known(
    j: &Block,
    edge: &BlockCall,
    branch_cond: Option<(Value, Side)>,
    consts: &HashMap<Value, i32>,
) -> HashMap<Value, i32> {
    let mut known = HashMap::new();
    for (i, &param) in j.params.iter().enumerate() {
        let arg = edge.args[i];
        if let Some(&n) = consts.get(&arg) {
            known.insert(param, n);
        } else if let Some((cond, side)) = branch_cond
            && arg == cond
        {
            known.insert(
                param,
                match side {
                    Side::Then => 1,
                    Side::Else => 0,
                },
            );
        }
    }
    known
}

fn eval_j(
    j: &Block,
    value_types: &[Ty],
    known: &mut HashMap<Value, i32>,
) -> HashMap<Value, InstInfo> {
    let mut infos = HashMap::new();
    for inst in &j.insts {
        let computed = match &inst.kind {
            InstKind::Iconst(n) => Some(*n),
            InstKind::Binary(op, a, b) => match (known.get(a), known.get(b)) {
                (Some(&x), Some(&y)) => Some(arith::apply(map_bin(*op), x, y)),
                _ => None,
            },
            InstKind::Cmp(op, a, b) => match (known.get(a), known.get(b)) {
                (Some(&x), Some(&y)) => Some(compare(*op, x, y)),
                _ => None,
            },
            InstKind::Neg(a) => known.get(a).map(|&x| x.wrapping_neg()),
            InstKind::Not(a) => known.get(a).map(|&x| 1 - x),
            InstKind::Copy(a) => known.get(a).copied(),
            _ => None,
        };
        if let Some(r) = inst.result {
            if let Some(v) = computed {
                known.insert(r, v);
            }
            let ty = value_types[r.0 as usize];
            infos.insert(
                r,
                InstInfo {
                    ty,
                    known: computed,
                },
            );
        }
    }
    infos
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

fn mapped_param(j: &Block, edge: &BlockCall, value: Value) -> Option<Value> {
    j.params
        .iter()
        .position(|&p| p == value)
        .map(|i| edge.args[i])
}

fn push_use(uses: &mut Vec<Value>, v: Value) {
    if !uses.contains(&v) {
        uses.push(v);
    }
}

fn block_uses(block: &Block) -> Vec<Value> {
    let mut uses = Vec::new();
    for inst in &block.insts {
        match &inst.kind {
            InstKind::Binary(_, a, b) | InstKind::Cmp(_, a, b) => {
                push_use(&mut uses, *a);
                push_use(&mut uses, *b);
            }
            InstKind::Neg(a) | InstKind::Not(a) | InstKind::Copy(a) => push_use(&mut uses, *a),
            InstKind::Call(_, args) => {
                for &a in args {
                    push_use(&mut uses, a);
                }
            }
            InstKind::ScoreStore { value, .. } => push_use(&mut uses, *value),
            InstKind::ArrayLoad { index, .. } => push_use(&mut uses, *index),
            InstKind::ArrayStore { index, value, .. } => {
                push_use(&mut uses, *index);
                push_use(&mut uses, *value);
            }
            InstKind::RawCmd(parts) | InstKind::RawTest(parts) => {
                for v in scorch_ir::RawPart::values(parts) {
                    push_use(&mut uses, v);
                }
            }
            InstKind::Iconst(_) | InstKind::ScoreLoad { .. } => {}
        }
    }
    match &block.term {
        Terminator::Jump(call) => {
            for &a in &call.args {
                push_use(&mut uses, a);
            }
        }
        Terminator::Branch { cond, then, els } => {
            push_use(&mut uses, *cond);
            for &a in &then.args {
                push_use(&mut uses, a);
            }
            for &a in &els.args {
                push_use(&mut uses, a);
            }
        }
        Terminator::Return(Some(v)) => push_use(&mut uses, *v),
        Terminator::Return(None) | Terminator::Unreachable => {}
    }
    uses
}

fn successor_ids(term: &Terminator) -> Vec<BlockId> {
    match term {
        Terminator::Jump(call) => vec![call.block],
        Terminator::Branch { then, els, .. } => vec![then.block, els.block],
        Terminator::Return(_) | Terminator::Unreachable => Vec::new(),
    }
}

fn j_uses_local(f: &Function, j_idx: usize) -> bool {
    let j = &f.blocks[j_idx];
    let defs: Vec<Value> = j
        .params
        .iter()
        .copied()
        .chain(j.insts.iter().filter_map(|i| i.result))
        .collect();
    if defs.is_empty() {
        return true;
    }
    for (bi, block) in f.blocks.iter().enumerate() {
        if bi == j_idx {
            continue;
        }
        if block_uses(block).iter().any(|u| defs.contains(u)) {
            return false;
        }
    }
    true
}

fn bypass_region(f: &Function, s_idx: usize, j_id: BlockId) -> Vec<bool> {
    let mut seen = vec![false; f.blocks.len()];
    let mut stack = vec![s_idx];
    while let Some(b) = stack.pop() {
        if seen[b] || BlockId(b as u32) == j_id {
            continue;
        }
        seen[b] = true;
        for next in successor_ids(&f.blocks[b].term) {
            let next = next.0 as usize;
            if next != j_id.0 as usize && !seen[next] {
                stack.push(next);
            }
        }
    }
    seen
}

fn calls_block(term: &Terminator, target: BlockId) -> bool {
    match term {
        Terminator::Jump(call) => call.block == target,
        Terminator::Branch { then, els, .. } => {
            then.block == target || els.block == target
        }
        Terminator::Return(_) | Terminator::Unreachable => false,
    }
}

enum ArgPlan {
    Fixed(Value),
    Insert { n: i32, ty: Ty },
}

fn apply_thread(
    f: &mut Function,
    e_idx: usize,
    edge: &BlockCall,
    branch_cond: Option<(Value, Side)>,
    j_id: BlockId,
    s_call: &BlockCall,
    infos: &HashMap<Value, InstInfo>,
) -> bool {
    let j = f.blocks[j_id.0 as usize].clone();
    let s_idx = s_call.block.0 as usize;
    if s_idx == e_idx || s_idx == 0 {
        return false;
    }
    let mut plans = Vec::with_capacity(s_call.args.len());
    for &arg in &s_call.args {
        if let Some(v) = mapped_param(&j, edge, arg) {
            plans.push(ArgPlan::Fixed(v));
        } else if let Some(info) = infos.get(&arg) {
            match info.known {
                Some(n) => plans.push(ArgPlan::Insert { n, ty: info.ty }),
                None => return false,
            }
        } else {
            plans.push(ArgPlan::Fixed(arg));
        }
    }

    let region = bypass_region(f, s_idx, j_id);
    for (bi, &seen) in region.iter().enumerate() {
        if seen && calls_block(&f.blocks[bi].term, s_call.block) {
            return false;
        }
    }

    let span = Span {
        file: FileId(0),
        start: 0,
        end: 0,
    };
    let mut new_args = Vec::with_capacity(plans.len());
    for plan in plans {
        match plan {
            ArgPlan::Fixed(v) => new_args.push(v),
            ArgPlan::Insert { n, ty } => {
                let new_value = Value(f.value_types.len() as u32);
                f.value_types.push(ty);
                f.blocks[e_idx].insts.push(Inst {
                    result: Some(new_value),
                    kind: InstKind::Iconst(n),
                    span,
                });
                new_args.push(new_value);
            }
        }
    }
    let new_call = BlockCall {
        block: s_call.block,
        args: new_args,
    };
    match &mut f.blocks[e_idx].term {
        Terminator::Jump(call) => *call = new_call,
        Terminator::Branch { then, els, .. } => {
            match branch_cond.expect("branch edge has side").1 {
                Side::Then => *then = new_call,
                Side::Else => *els = new_call,
            }
        }
        Terminator::Return(_) | Terminator::Unreachable => unreachable!(),
    }
    true
}

fn copy_empty_branch(f: &mut Function, e_idx: usize, edge: &BlockCall, j: &Block) -> bool {
    let Terminator::Branch { cond, then, els } = &j.term else {
        return false;
    };
    if then.block == BlockId(0) || els.block == BlockId(0) {
        return false;
    }
    let map = |v: Value| mapped_param(j, edge, v).unwrap_or(v);
    f.blocks[e_idx].term = Terminator::Branch {
        cond: map(*cond),
        then: BlockCall {
            block: then.block,
            args: then.args.iter().map(|&a| map(a)).collect(),
        },
        els: BlockCall {
            block: els.block,
            args: els.args.iter().map(|&a| map(a)).collect(),
        },
    };
    true
}

fn thread_once(f: &mut Function) -> bool {
    let consts = const_map(f);
    let n = f.blocks.len();
    for j_idx in 1..n {
        let j_block = &f.blocks[j_idx];
        let Terminator::Branch { .. } = &j_block.term else {
            continue;
        };
        if j_block.insts.len() > 4 || !j_block.insts.iter().all(|i| is_pure(&i.kind)) {
            continue;
        }
        if !j_uses_local(f, j_idx) {
            continue;
        }
        let j = j_block.clone();
        let j_id = BlockId(j_idx as u32);
        let Terminator::Branch {
            cond: j_cond,
            then: j_then,
            els: j_els,
        } = &j.term
        else {
            unreachable!();
        };
        for e_idx in 0..n {
            if e_idx == j_idx {
                continue;
            }
            let e_term = f.blocks[e_idx].term.clone();
            for (edge, branch_cond) in term_edges(&e_term, j_id) {
                if edge.args.len() != j.params.len() {
                    continue;
                }
                let mut known = edge_known(&j, &edge, branch_cond, &consts);
                let infos = eval_j(&j, &f.value_types, &mut known);
                if let Some(&cond) = known.get(j_cond) {
                    let s_call = if cond != 0 { j_then } else { j_els };
                    if s_call.block == j_id {
                        continue;
                    }
                    if apply_thread(f, e_idx, &edge, branch_cond, j_id, s_call, &infos) {
                        return true;
                    }
                } else if j.insts.is_empty()
                    && matches!(&e_term, Terminator::Jump(call) if call.block == j_id)
                    && copy_empty_branch(f, e_idx, &edge, &j)
                {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use scorch_ir::interp::{Env, InterpError, call};
    use scorch_ir::verify::verify;
    use scorch_ir::{
        Block, BlockCall, BlockId, CmpOp, Function, Inst, InstKind, Module, Terminator, Value,
    };
    use scorch_sema::{FuncId, Ty};
    use scorch_syntax::span::{FileId, Span};

    use crate::test_support::{before_after, compile, print_module};
    use crate::{OptLevel, Pass, optimize};

    use super::Thread;

    type RunResult = (
        Result<Option<i32>, InterpError>,
        Vec<((String, String), i32)>,
        Vec<String>,
    );

    fn run(m: &Module, name: &str, args: &[i32], scores: &[(&str, &str, i32)]) -> RunResult {
        let index = m
            .funcs
            .iter()
            .position(|f| f.name == name)
            .expect("function");
        let mut env = Env::new(1_000_000);
        for &(holder, obj, value) in scores {
            env.scores
                .insert((holder.to_string(), obj.to_string()), value);
        }
        let result = call(m, FuncId(index as u32), args, &mut env);
        let mut scores: Vec<_> = env.scores.into_iter().collect();
        scores.sort();
        (result, scores, env.raw_log)
    }

    fn thread_src(src: &str) -> (bool, String, String) {
        let before = compile(src);
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = Thread;
        let changed = pass.run(&mut after);
        assert_eq!(verify(&after), Ok(()));
        let before = print_module(&before);
        let after = print_module(&after);
        (changed, before, after)
    }

    fn o2(src: &str) -> Module {
        let mut m = compile(src);
        assert_eq!(verify(&m), Ok(()));
        optimize(&mut m, OptLevel::O2);
        assert_eq!(verify(&m), Ok(()));
        m
    }

    fn assert_no_bool_params(m: &Module) {
        for f in &m.funcs {
            for (bi, block) in f.blocks.iter().enumerate() {
                for &p in &block.params {
                    assert_ne!(
                        f.value_types[p.0 as usize],
                        Ty::Bool,
                        "{} b{bi} param v{} is bool",
                        f.name,
                        p.0
                    );
                }
            }
        }
    }

    fn term_targets(term: &Terminator) -> Vec<usize> {
        match term {
            Terminator::Jump(call) => vec![call.block.0 as usize],
            Terminator::Branch { then, els, .. } => {
                vec![then.block.0 as usize, els.block.0 as usize]
            }
            Terminator::Return(_) | Terminator::Unreachable => Vec::new(),
        }
    }

    fn loop_test_block(f: &Function) -> usize {
        f.blocks
            .iter()
            .position(|b| {
                matches!(b.term, Terminator::Branch { .. })
                    && b.insts
                        .iter()
                        .any(|inst| matches!(inst.kind, InstKind::Cmp(CmpOp::Lt, _, _)))
            })
            .expect("loop test block")
    }

    const AND_SRC: &str = r##"
fn f() -> int {
    let a = score("#a", "o");
    let b = score("#b", "o");
    var r = 0;
    if a > 0 && b > 0 {
        run "say x";
        r = 1;
    }
    return r;
}
"##;

    #[test]
    fn thread_and_removes_join() {
        let (changed, before, after) = thread_src(AND_SRC);
        assert!(changed);
        insta::assert_snapshot!("thread_and_removes_join", before_after(&before, &after));

        let before_m = compile(AND_SRC);
        let after_m = o2(AND_SRC);
        assert_no_bool_params(&after_m);
        for (a, b) in [(-1, -1), (-1, 1), (1, -1), (1, 1)] {
            let input = [("#a", "o", a), ("#b", "o", b)];
            let rb = run(&before_m, "f", &[], &input);
            let ra = run(&after_m, "f", &[], &input);
            assert_eq!(rb, ra, "a={a} b={b}");
            let positive = a > 0 && b > 0;
            assert_eq!(ra.0, Ok(if positive { Some(1) } else { Some(0) }));
            let log = if positive {
                vec!["say x".to_string()]
            } else {
                Vec::new()
            };
            assert_eq!(ra.2, log);
        }
    }

    const OR_SRC: &str = r##"
fn f() -> int {
    let a = score("#a", "o");
    let b = score("#b", "o");
    var r = 0;
    if a > 0 || b > 0 {
        run "say x";
        r = 1;
    }
    return r;
}
"##;

    #[test]
    fn thread_or_removes_join() {
        let (changed, before, after) = thread_src(OR_SRC);
        assert!(changed);
        insta::assert_snapshot!("thread_or_removes_join", before_after(&before, &after));

        let before_m = compile(OR_SRC);
        let after_m = o2(OR_SRC);
        assert_no_bool_params(&after_m);
        for (a, b) in [(-1, -1), (-1, 1), (1, -1), (1, 1)] {
            let input = [("#a", "o", a), ("#b", "o", b)];
            let rb = run(&before_m, "f", &[], &input);
            let ra = run(&after_m, "f", &[], &input);
            assert_eq!(rb, ra, "a={a} b={b}");
            let positive = a > 0 || b > 0;
            assert_eq!(ra.0, Ok(if positive { Some(1) } else { Some(0) }));
            let log = if positive {
                vec!["say x".to_string()]
            } else {
                Vec::new()
            };
            assert_eq!(ra.2, log);
        }
    }

    const LOOP_SRC: &str = r##"
fn f() -> int {
    var i = 0;
    while i < 10 {
        i = score("#i", "o");
        run "say x";
    }
    score("#r", "o") = 45;
    return 45;
}
"##;

    #[test]
    fn thread_loop_entry_constant() {
        let (changed, before, after) = thread_src(LOOP_SRC);
        assert!(changed);
        insta::assert_snapshot!(
            "thread_loop_entry_constant",
            before_after(&before, &after)
        );
        let plain = compile(LOOP_SRC);
        let mut threaded = plain.clone();
        let mut pass = Thread;
        pass.run(&mut threaded);
        let input = [("#i", "o", 20)];
        assert_eq!(
            run(&plain, "f", &[], &input),
            run(&threaded, "f", &[], &input)
        );

        let before_m = compile(LOOP_SRC);
        let after_m = o2(LOOP_SRC);
        assert_eq!(
            run(&before_m, "f", &[], &input),
            run(&after_m, "f", &[], &input)
        );
        let out = run(&after_m, "f", &[], &input);
        assert_eq!(out.0, Ok(Some(45)));
        assert!(out.1.contains(&(("#r".to_string(), "o".to_string()), 45)));
        let test_before = loop_test_block(&plain.funcs[0]);
        assert!(term_targets(&plain.funcs[0].blocks[0].term).contains(&test_before));
        let test_after = loop_test_block(&threaded.funcs[0]);
        assert!(!term_targets(&threaded.funcs[0].blocks[0].term).contains(&test_after));
    }

    const UNKNOWN_SRC: &str = r##"
fn f() -> int {
    var i = score("#a", "o");
    var t = 0;
    while i < 10 {
        t += i;
        i += 1;
    }
    return t;
}
"##;

    #[test]
    fn thread_skips_unknown() {
        let (changed, before, after) = thread_src(UNKNOWN_SRC);
        assert!(!changed);
        assert_eq!(before, after);
        insta::assert_snapshot!("thread_skips_unknown", before_after(&before, &after));
        let before_m = compile(UNKNOWN_SRC);
        let mut after_m = before_m.clone();
        let mut pass = Thread;
        assert!(!pass.run(&mut after_m));
        for value in [0, 3, 10] {
            let input = [("#a", "o", value)];
            assert_eq!(
                run(&before_m, "f", &[], &input),
                run(&after_m, "f", &[], &input)
            );
        }
    }

    fn both_sides_module() -> Module {
        let cond = Value(0);
        let param = Value(1);
        let then_param = Value(2);
        let else_param = Value(3);
        Module {
            funcs: vec![Function {
                name: "f".to_string(),
                export: false,
                tick: false,
                load: false,
                ret: Ty::Bool,
                value_types: vec![Ty::Bool, Ty::Bool, Ty::Bool, Ty::Bool],
                blocks: vec![
                    Block {
                        params: vec![cond],
                        insts: Vec::new(),
                        term: Terminator::Branch {
                            cond,
                            then: BlockCall {
                                block: BlockId(1),
                                args: vec![cond],
                            },
                            els: BlockCall {
                                block: BlockId(1),
                                args: vec![cond],
                            },
                        },
                    },
                    Block {
                        params: vec![param],
                        insts: Vec::new(),
                        term: Terminator::Branch {
                            cond: param,
                            then: BlockCall {
                                block: BlockId(2),
                                args: vec![param],
                            },
                            els: BlockCall {
                                block: BlockId(3),
                                args: vec![param],
                            },
                        },
                    },
                    Block {
                        params: vec![then_param],
                        insts: Vec::new(),
                        term: Terminator::Return(Some(then_param)),
                    },
                    Block {
                        params: vec![else_param],
                        insts: Vec::new(),
                        term: Terminator::Return(Some(else_param)),
                    },
                ],
            }],
            arrays: Vec::new(),
        }
    }

    #[test]
    fn thread_both_sides_same_block() {
        let before = both_sides_module();
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = Thread;
        assert!(pass.run(&mut after));
        assert_eq!(verify(&after), Ok(()));
        insta::assert_snapshot!(
            "thread_both_sides_same_block",
            before_after(&print_module(&before), &print_module(&after))
        );
        for arg in [0, 1] {
            assert_eq!(
                run(&before, "f", &[arg], &[]),
                run(&after, "f", &[arg], &[])
            );
        }
    }

    fn test_span() -> Span {
        Span {
            file: FileId(0),
            start: 0,
            end: 0,
        }
    }

    fn assert_not_threaded(before: Module, inputs: &[i32]) {
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = Thread;
        assert!(
            !pass.run(&mut after),
            "thread must leave ineligible blocks alone"
        );
        assert_eq!(verify(&after), Ok(()));
        assert_eq!(before, after);
        for &arg in inputs {
            assert_eq!(
                run(&before, "f", &[arg], &[]),
                run(&after, "f", &[arg], &[]),
                "arg={arg}"
            );
        }
    }

    fn successor_uses_j_param_module() -> Module {
        let v0 = Value(0);
        let v1 = Value(1);
        Module {
            funcs: vec![Function {
                name: "f".to_string(),
                export: false,
                tick: false,
                load: false,
                ret: Ty::Bool,
                value_types: vec![Ty::Bool, Ty::Bool],
                blocks: vec![
                    Block {
                        params: vec![v0],
                        insts: Vec::new(),
                        term: Terminator::Jump(BlockCall {
                            block: BlockId(1),
                            args: vec![v0],
                        }),
                    },
                    Block {
                        params: vec![v1],
                        insts: Vec::new(),
                        term: Terminator::Branch {
                            cond: v1,
                            then: BlockCall {
                                block: BlockId(2),
                                args: Vec::new(),
                            },
                            els: BlockCall {
                                block: BlockId(3),
                                args: Vec::new(),
                            },
                        },
                    },
                    Block {
                        params: Vec::new(),
                        insts: Vec::new(),
                        term: Terminator::Return(Some(v1)),
                    },
                    Block {
                        params: Vec::new(),
                        insts: Vec::new(),
                        term: Terminator::Return(Some(v0)),
                    },
                ],
            }],
            arrays: Vec::new(),
        }
    }

    #[test]
    fn no_thread_when_successor_uses_j_param() {
        assert_not_threaded(successor_uses_j_param_module(), &[0, 1]);
    }

    fn successor_uses_j_result_module() -> Module {
        let v0 = Value(0);
        let v1 = Value(1);
        let v2 = Value(2);
        let v3 = Value(3);
        let v4 = Value(4);
        Module {
            funcs: vec![Function {
                name: "f".to_string(),
                export: false,
                tick: false,
                load: false,
                ret: Ty::Bool,
                value_types: vec![Ty::Int, Ty::Int, Ty::Int, Ty::Int, Ty::Bool],
                blocks: vec![
                    Block {
                        params: vec![v0],
                        insts: vec![Inst {
                            result: Some(v1),
                            kind: InstKind::Iconst(1),
                            span: test_span(),
                        }],
                        term: Terminator::Jump(BlockCall {
                            block: BlockId(1),
                            args: vec![v1],
                        }),
                    },
                    Block {
                        params: vec![v2],
                        insts: vec![
                            Inst {
                                result: Some(v3),
                                kind: InstKind::Iconst(0),
                                span: test_span(),
                            },
                            Inst {
                                result: Some(v4),
                                kind: InstKind::Cmp(CmpOp::Gt, v2, v3),
                                span: test_span(),
                            },
                        ],
                        term: Terminator::Branch {
                            cond: v4,
                            then: BlockCall {
                                block: BlockId(2),
                                args: Vec::new(),
                            },
                            els: BlockCall {
                                block: BlockId(3),
                                args: Vec::new(),
                            },
                        },
                    },
                    Block {
                        params: Vec::new(),
                        insts: Vec::new(),
                        term: Terminator::Return(Some(v4)),
                    },
                    Block {
                        params: Vec::new(),
                        insts: Vec::new(),
                        term: Terminator::Return(Some(v4)),
                    },
                ],
            }],
            arrays: Vec::new(),
        }
    }

    #[test]
    fn no_thread_when_successor_uses_j_result() {
        assert_not_threaded(successor_uses_j_result_module(), &[-1, 0, 1, 7]);
    }
}
