use std::collections::HashMap;

use scorch_ir::cfg_utils::remove_unreachable;
use scorch_ir::{
    Block, BlockCall, BlockId, Function, Inst, InstKind, Module, RawPart, Terminator, Value,
};

use crate::{Pass, const_map};

pub struct TailDup;

impl Pass for TailDup {
    fn name(&self) -> &'static str {
        "taildup"
    }

    fn run(&mut self, m: &mut Module) -> bool {
        let mut changed = false;
        for f in &mut m.funcs {
            if taildup_function(f) {
                changed = true;
            }
        }
        changed
    }
}

const MAX_REWRITES: usize = 64;

fn taildup_function(f: &mut Function) -> bool {
    let mut any = false;
    for _ in 0..MAX_REWRITES {
        if !taildup_once(f) {
            break;
        }
        any = true;
    }
    any
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EdgeLoc {
    Jump,
    Then,
    Else,
}

fn find_const_edge(
    f: &Function,
    j_id: BlockId,
    consts: &HashMap<Value, i32>,
) -> Option<(usize, EdgeLoc)> {
    for (src_idx, block) in f.blocks.iter().enumerate() {
        match &block.term {
            Terminator::Jump(call)
                if call.block == j_id && call.args.iter().any(|a| consts.contains_key(a)) =>
            {
                return Some((src_idx, EdgeLoc::Jump));
            }
            Terminator::Branch { then, els, .. } => {
                if then.block == j_id && then.args.iter().any(|a| consts.contains_key(a)) {
                    return Some((src_idx, EdgeLoc::Then));
                }
                if els.block == j_id && els.args.iter().any(|a| consts.contains_key(a)) {
                    return Some((src_idx, EdgeLoc::Else));
                }
            }
            _ => {}
        }
    }
    None
}

fn edge_args(term: &Terminator, loc: EdgeLoc) -> Vec<Value> {
    match (term, loc) {
        (Terminator::Jump(call), EdgeLoc::Jump) => call.args.clone(),
        (Terminator::Branch { then, .. }, EdgeLoc::Then) => then.args.clone(),
        (Terminator::Branch { els, .. }, EdgeLoc::Else) => els.args.clone(),
        _ => unreachable!(),
    }
}

fn retarget(term: &mut Terminator, loc: EdgeLoc, new_id: BlockId) {
    match (term, loc) {
        (Terminator::Jump(call), EdgeLoc::Jump) => {
            call.block = new_id;
            call.args.clear();
        }
        (Terminator::Branch { then, .. }, EdgeLoc::Then) => {
            then.block = new_id;
            then.args.clear();
        }
        (Terminator::Branch { els, .. }, EdgeLoc::Else) => {
            els.block = new_id;
            els.args.clear();
        }
        _ => unreachable!(),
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

fn map_kind(kind: &InstKind, map: &HashMap<Value, Value>) -> InstKind {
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

fn map_parts(parts: &[RawPart], map: &HashMap<Value, Value>) -> Vec<RawPart> {
    parts
        .iter()
        .map(|part| match part {
            RawPart::Lit(s) => RawPart::Lit(s.clone()),
            RawPart::Val(v) => RawPart::Val(map_value(map, *v)),
        })
        .collect()
}

fn map_term(term: &Terminator, map: &HashMap<Value, Value>) -> Terminator {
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

fn taildup_once(f: &mut Function) -> bool {
    let consts = const_map(f);
    let n = f.blocks.len();
    for j_idx in 1..n {
        let j = f.blocks[j_idx].clone();
        if j.params.is_empty() || j.insts.len() > 3 || !matches!(j.term, Terminator::Return(_)) {
            continue;
        }
        let j_id = BlockId(j_idx as u32);
        let Some((src_idx, loc)) = find_const_edge(f, j_id, &consts) else {
            continue;
        };
        let args = edge_args(&f.blocks[src_idx].term, loc);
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
        retarget(&mut f.blocks[src_idx].term, loc, new_id);
        remove_unreachable(f);
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use scorch_ir::verify::verify;
    use scorch_ir::{
        Block, BlockCall, BlockId, Function, Inst, InstKind, Module, Terminator, Value,
    };
    use scorch_sema::Ty;
    use scorch_syntax::span::{FileId, Span};

    use crate::test_support::compile;
    use crate::{OptLevel, Pass, optimize};

    use super::TailDup;

    const IS_PRIME_SRC: &str = r##"
export fn main() {
    let n = score("#n", "bench");
    score("#out", "bench") = is_prime(n);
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
"##;

    #[test]
    fn is_prime_stores_constant_output() {
        let mut m = compile(IS_PRIME_SRC);
        assert_eq!(verify(&m), Ok(()));
        optimize(&mut m, OptLevel::O2);
        assert_eq!(verify(&m), Ok(()));
        let main = m
            .funcs
            .iter()
            .find(|f| f.name == "main")
            .expect("main function");
        let mut params = HashSet::new();
        for block in &main.blocks {
            params.extend(block.params.iter().copied());
        }
        let mut const_defs = HashSet::new();
        let mut iconst_results: HashMap<Value, i32> = HashMap::new();
        for block in &main.blocks {
            for inst in &block.insts {
                if let (Some(result), InstKind::Iconst(n)) = (inst.result, &inst.kind) {
                    const_defs.insert(result);
                    iconst_results.insert(result, *n);
                }
            }
        }
        let mut stores = 0;
        for block in &main.blocks {
            for inst in &block.insts {
                if let InstKind::ScoreStore {
                    holder,
                    obj,
                    value,
                } = &inst.kind
                {
                    assert!(
                        !params.contains(value),
                        "{} stores block param v{} from b{:?}",
                        holder,
                        value.0,
                        block.params
                    );
                    if holder == "#out" && obj == "bench" {
                        stores += 1;
                        assert!(
                            const_defs.contains(value),
                            "#out store value v{} is not defined by Iconst",
                            value.0
                        );
                        assert!(
                            iconst_results.contains_key(value),
                            "#out store value v{} is not constant",
                            value.0
                        );
                    }
                }
            }
        }
        assert!(stores > 0, "expected a #out bench ScoreStore in main");
    }

    fn test_span() -> Span {
        Span {
            file: FileId(0),
            start: 0,
            end: 0,
        }
    }

    fn non_const_module() -> Module {
        let v0 = Value(0);
        let v1 = Value(1);
        Module {
            funcs: vec![Function {
                name: "f".to_string(),
                export: false,
                tick: false,
                load: false,
                ret: Ty::Int,
                value_types: vec![Ty::Int, Ty::Int],
                blocks: vec![
                    Block {
                        params: Vec::new(),
                        insts: vec![Inst {
                            result: Some(v0),
                            kind: InstKind::ScoreLoad {
                                holder: "#a".to_string(),
                                obj: "o".to_string(),
                            },
                            span: test_span(),
                        }],
                        term: Terminator::Jump(BlockCall {
                            block: BlockId(1),
                            args: vec![v0],
                        }),
                    },
                    Block {
                        params: vec![v1],
                        insts: Vec::new(),
                        term: Terminator::Return(Some(v1)),
                    },
                ],
            }],
            arrays: Vec::new(),
        }
    }

    #[test]
    fn taildup_leaves_non_constant_args_alone() {
        let before = non_const_module();
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = TailDup;
        assert!(!pass.run(&mut after));
        assert_eq!(verify(&after), Ok(()));
        assert_eq!(before, after);
    }

    fn mixed_const_module() -> Module {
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
                ret: Ty::Int,
                value_types: vec![Ty::Int, Ty::Int, Ty::Int, Ty::Int, Ty::Int],
                blocks: vec![
                    Block {
                        params: Vec::new(),
                        insts: vec![
                            Inst {
                                result: Some(v0),
                                kind: InstKind::Iconst(7),
                                span: test_span(),
                            },
                            Inst {
                                result: Some(v1),
                                kind: InstKind::ScoreLoad {
                                    holder: "#a".to_string(),
                                    obj: "o".to_string(),
                                },
                                span: test_span(),
                            },
                        ],
                        term: Terminator::Jump(BlockCall {
                            block: BlockId(1),
                            args: vec![v0, v1],
                        }),
                    },
                    Block {
                        params: vec![v2, v3],
                        insts: vec![Inst {
                            result: Some(v4),
                            kind: InstKind::Binary(scorch_ir::BinOp::Add, v2, v3),
                            span: test_span(),
                        }],
                        term: Terminator::Return(Some(v4)),
                    },
                ],
            }],
            arrays: Vec::new(),
        }
    }

    #[test]
    fn taildup_duplicates_tail_block_with_constant_arg() {
        let before = mixed_const_module();
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = TailDup;
        assert!(pass.run(&mut after));
        assert_eq!(verify(&after), Ok(()));
        let f = &after.funcs[0];
        assert_eq!(f.blocks.len(), 2, "unreachable original block removed");
        let BlockCall { block, args } = match &f.blocks[0].term {
            Terminator::Jump(call) => call.clone(),
            other => panic!("unexpected entry terminator: {other:?}"),
        };
        assert_eq!(block, BlockId(1));
        assert!(args.is_empty());
        let cloned = &f.blocks[block.0 as usize];
        assert!(cloned.params.is_empty());
        assert_eq!(cloned.insts.len(), 1);
        assert_eq!(cloned.insts[0].kind, InstKind::Binary(scorch_ir::BinOp::Add, Value(0), Value(1)));
        assert_eq!(cloned.term, Terminator::Return(Some(Value(5))));
        assert_eq!(f.value_types.len(), 6);
    }
}
