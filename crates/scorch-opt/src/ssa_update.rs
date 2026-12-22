use scorch_ir::{Block, BlockCall, BlockId, Function, InstKind, RawPart, Terminator, Value};

use crate::replace_all_uses;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Jump,
    Then,
    Else,
}

fn call_mut(term: &mut Terminator, slot: Slot) -> &mut BlockCall {
    match (term, slot) {
        (Terminator::Jump(call), Slot::Jump) => call,
        (Terminator::Branch { then, .. }, Slot::Then) => then,
        (Terminator::Branch { els, .. }, Slot::Else) => els,
        _ => unreachable!("edge slot does not match terminator"),
    }
}

fn call_ref(term: &Terminator, slot: Slot) -> &BlockCall {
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

pub(crate) fn block_uses_value(block: &Block, value: Value) -> bool {
    for inst in &block.insts {
        let used = match &inst.kind {
            InstKind::Binary(_, a, b) | InstKind::Cmp(_, a, b) => *a == value || *b == value,
            InstKind::Neg(a) | InstKind::Not(a) | InstKind::Copy(a) => *a == value,
            InstKind::Call(_, args) => args.contains(&value),
            InstKind::ScoreStore { value: stored, .. } => *stored == value,
            InstKind::ArrayLoad { index, .. } => *index == value,
            InstKind::ArrayStore { index, value: stored, .. } => {
                *index == value || *stored == value
            }
            InstKind::RawCmd(parts) | InstKind::RawTest(parts) => {
                RawPart::values(parts).any(|v| v == value)
            }
            InstKind::Iconst(_) | InstKind::ScoreLoad { .. } => false,
        };
        if used {
            return true;
        }
    }
    match &block.term {
        Terminator::Jump(call) => call.args.contains(&value),
        Terminator::Branch { cond, then, els } => {
            *cond == value || then.args.contains(&value) || els.args.contains(&value)
        }
        Terminator::Return(Some(v)) => *v == value,
        Terminator::Return(None) | Terminator::Unreachable => false,
    }
}

fn sub_value(v: &mut Value, old: Value, new: Value) {
    if *v == old {
        *v = new;
    }
}

fn sub_args(args: &mut [Value], old: Value, new: Value) {
    for v in args {
        sub_value(v, old, new);
    }
}

fn rewrite_block(block: &mut Block, old: Value, new: Value) {
    if old == new {
        return;
    }
    for inst in &mut block.insts {
        match &mut inst.kind {
            InstKind::Binary(_, a, b) | InstKind::Cmp(_, a, b) => {
                sub_value(a, old, new);
                sub_value(b, old, new);
            }
            InstKind::Neg(a) | InstKind::Not(a) | InstKind::Copy(a) => sub_value(a, old, new),
            InstKind::Call(_, args) => sub_args(args, old, new),
            InstKind::ScoreStore { value, .. } => sub_value(value, old, new),
            InstKind::ArrayLoad { index, .. } => sub_value(index, old, new),
            InstKind::ArrayStore { index, value, .. } => {
                sub_value(index, old, new);
                sub_value(value, old, new);
            }
            InstKind::RawCmd(parts) | InstKind::RawTest(parts) => {
                for part in parts {
                    if let RawPart::Val(v) = part {
                        sub_value(v, old, new);
                    }
                }
            }
            InstKind::Iconst(_) | InstKind::ScoreLoad { .. } => {}
        }
    }
    match &mut block.term {
        Terminator::Jump(call) => sub_args(&mut call.args, old, new),
        Terminator::Branch { cond, then, els } => {
            sub_value(cond, old, new);
            sub_args(&mut then.args, old, new);
            sub_args(&mut els.args, old, new);
        }
        Terminator::Return(Some(v)) => sub_value(v, old, new),
        Terminator::Return(None) | Terminator::Unreachable => {}
    }
}

fn remove_arg_on_edges(f: &mut Function, target: BlockId, pos: usize) {
    for block in &mut f.blocks {
        match &mut block.term {
            Terminator::Jump(call) => {
                if call.block == target {
                    call.args.remove(pos);
                }
            }
            Terminator::Branch { then, els, .. } => {
                if then.block == target {
                    then.args.remove(pos);
                }
                if els.block == target {
                    els.args.remove(pos);
                }
            }
            Terminator::Return(_) | Terminator::Unreachable => {}
        }
    }
}

struct Rewriter<'a> {
    f: &'a mut Function,
    old: Value,
    def_of: Vec<Option<Value>>,
    read: Vec<Option<Value>>,
    created: Vec<(BlockId, Value)>,
}

impl Rewriter<'_> {
    fn end(&mut self, block: BlockId) -> Value {
        if let Some(v) = self.def_of[block.0 as usize] {
            return v;
        }
        self.read(block)
    }

    fn read(&mut self, block: BlockId) -> Value {
        let index = block.0 as usize;
        if let Some(v) = self.read[index] {
            return v;
        }
        let edges = incoming_edges(self.f, block);
        if edges.is_empty() {
            panic!(
                "rewrite_uses: no reaching definition for block b{} without a def",
                block.0
            );
        }
        let first = edges[0].0;
        if edges.iter().all(|&(source, _)| source == first) {
            if first == block {
                panic!(
                    "rewrite_uses: reaching definition cycle at block b{} without a def",
                    block.0
                );
            }
            let value = self.end(first);
            self.read[index] = Some(value);
            return value;
        }

        let ty = self.f.value_types[self.old.0 as usize];
        let param = Value(self.f.value_types.len() as u32);
        self.f.value_types.push(ty);
        self.f.blocks[index].params.push(param);
        self.read[index] = Some(param);
        self.created.push((block, param));

        let mut args = Vec::with_capacity(edges.len());
        for &(source, _) in &edges {
            args.push(self.end(source));
        }
        for ((source, slot), arg) in edges.into_iter().zip(args) {
            call_mut(&mut self.f.blocks[source.0 as usize].term, slot)
                .args
                .push(arg);
        }
        param
    }

    fn cleanup_trivial(&mut self) {
        loop {
            let mut removed = false;
            for &(block, param) in &self.created {
                let index = block.0 as usize;
                let Some(pos) = self.f.blocks[index]
                    .params
                    .iter()
                    .position(|&p| p == param)
                else {
                    continue;
                };
                let edges = incoming_edges(self.f, block);
                let mut replacement: Option<Value> = None;
                let mut trivial = true;
                for &(source, slot) in &edges {
                    let arg = call_ref(&self.f.blocks[source.0 as usize].term, slot).args[pos];
                    if arg == param {
                        continue;
                    }
                    match replacement {
                        None => replacement = Some(arg),
                        Some(existing) if existing == arg => {}
                        Some(_) => {
                            trivial = false;
                            break;
                        }
                    }
                }
                let Some(replacement) = replacement else {
                    continue;
                };
                if !trivial {
                    continue;
                }
                replace_all_uses(self.f, param, replacement);
                let pos = self.f.blocks[index]
                    .params
                    .iter()
                    .position(|&p| p == param)
                    .expect("created param still present");
                self.f.blocks[index].params.remove(pos);
                remove_arg_on_edges(self.f, block, pos);
                removed = true;
                break;
            }
            if !removed {
                break;
            }
        }
    }
}

pub fn rewrite_uses(f: &mut Function, old: Value, defs: &[(BlockId, Value)]) {
    let mut def_of: Vec<Option<Value>> = vec![None; f.blocks.len()];
    for &(block, value) in defs {
        let index = block.0 as usize;
        assert!(
            index < def_of.len(),
            "rewrite_uses: def references unknown block b{}",
            block.0
        );
        assert!(
            def_of[index].is_none(),
            "rewrite_uses: duplicate def for block b{}",
            block.0
        );
        def_of[index] = Some(value);
    }
    let count = f.blocks.len();
    let mut rewriter = Rewriter {
        f,
        old,
        def_of,
        read: vec![None; count],
        created: Vec::new(),
    };
    for index in 0..count {
        if rewriter.def_of[index].is_some() {
            continue;
        }
        if !block_uses_value(&rewriter.f.blocks[index], old) {
            continue;
        }
        let block = BlockId(index as u32);
        let replacement = rewriter.read(block);
        rewrite_block(&mut rewriter.f.blocks[index], old, replacement);
    }
    rewriter.cleanup_trivial();
}

#[cfg(test)]
mod tests {
    use scorch_ir::verify::verify;
    use scorch_ir::{
        BinOp, Block, BlockCall, BlockId, Function, Inst, InstKind, Module, Terminator, Value,
    };
    use scorch_sema::Ty;
    use scorch_syntax::span::{FileId, Span};

    use super::*;

    fn span() -> Span {
        Span {
            file: FileId(0),
            start: 0,
            end: 0,
        }
    }

    fn inst(result: Option<Value>, kind: InstKind) -> Inst {
        Inst {
            result,
            kind,
            span: span(),
        }
    }

    fn func(ret: Ty, value_types: Vec<Ty>, blocks: Vec<Block>) -> Module {
        Module {
            funcs: vec![Function {
                name: "f".to_string(),
                export: false,
                tick: false,
                load: false,
                ret,
                blocks,
                value_types,
            }],
            arrays: Vec::new(),
        }
    }

    fn jump(block: u32, args: Vec<Value>) -> Terminator {
        Terminator::Jump(BlockCall {
            block: BlockId(block),
            args,
        })
    }

    fn branch(cond: Value, then: (u32, Vec<Value>), els: (u32, Vec<Value>)) -> Terminator {
        Terminator::Branch {
            cond,
            then: BlockCall {
                block: BlockId(then.0),
                args: then.1,
            },
            els: BlockCall {
                block: BlockId(els.0),
                args: els.1,
            },
        }
    }

    fn target_args(f: &Function, target: BlockId) -> Vec<Vec<Value>> {
        let mut args = Vec::new();
        for block in &f.blocks {
            match &block.term {
                Terminator::Jump(call) if call.block == target => args.push(call.args.clone()),
                Terminator::Branch { then, els, .. } => {
                    if then.block == target {
                        args.push(then.args.clone());
                    }
                    if els.block == target {
                        args.push(els.args.clone());
                    }
                }
                _ => {}
            }
        }
        args
    }

    #[test]
    fn diamond_gets_one_param() {
        let c = Value(0);
        let old = Value(1);
        let a = Value(2);
        let b = Value(3);
        let used = Value(4);
        let mut m = func(
            Ty::Int,
            vec![Ty::Bool, Ty::Int, Ty::Int, Ty::Int, Ty::Int],
            vec![
                Block {
                    params: vec![c],
                    insts: vec![inst(Some(old), InstKind::Iconst(5))],
                    term: branch(c, (1, vec![]), (2, vec![])),
                },
                Block {
                    params: vec![],
                    insts: vec![inst(Some(a), InstKind::Iconst(1))],
                    term: jump(3, vec![]),
                },
                Block {
                    params: vec![],
                    insts: vec![inst(Some(b), InstKind::Iconst(2))],
                    term: jump(3, vec![]),
                },
                Block {
                    params: vec![],
                    insts: vec![inst(Some(used), InstKind::Copy(old))],
                    term: Terminator::Return(Some(used)),
                },
            ],
        );
        assert_eq!(verify(&m), Ok(()));
        let defs = [
            (BlockId(0), old),
            (BlockId(1), a),
            (BlockId(2), b),
        ];
        rewrite_uses(&mut m.funcs[0], old, &defs);
        assert_eq!(verify(&m), Ok(()));
        let f = &m.funcs[0];
        assert_eq!(f.blocks[3].params.len(), 1);
        let param = f.blocks[3].params[0];
        assert_eq!(f.blocks[3].insts[0].kind, InstKind::Copy(param));
        let args = target_args(f, BlockId(3));
        assert_eq!(args, vec![vec![a], vec![b]]);
    }

    #[test]
    fn same_value_both_arms_no_param() {
        let c = Value(0);
        let old = Value(1);
        let used = Value(2);
        let mut m = func(
            Ty::Int,
            vec![Ty::Bool, Ty::Int, Ty::Int],
            vec![
                Block {
                    params: vec![c],
                    insts: vec![inst(Some(old), InstKind::Iconst(5))],
                    term: branch(c, (1, vec![]), (2, vec![])),
                },
                Block {
                    params: vec![],
                    insts: vec![],
                    term: jump(3, vec![]),
                },
                Block {
                    params: vec![],
                    insts: vec![],
                    term: jump(3, vec![]),
                },
                Block {
                    params: vec![],
                    insts: vec![inst(Some(used), InstKind::Copy(old))],
                    term: Terminator::Return(Some(used)),
                },
            ],
        );
        assert_eq!(verify(&m), Ok(()));
        let defs = [
            (BlockId(0), old),
            (BlockId(1), old),
            (BlockId(2), old),
        ];
        rewrite_uses(&mut m.funcs[0], old, &defs);
        assert_eq!(verify(&m), Ok(()));
        let f = &m.funcs[0];
        assert!(f.blocks[3].params.is_empty());
        assert_eq!(f.blocks[3].insts[0].kind, InstKind::Copy(old));
        assert!(target_args(f, BlockId(3)).iter().all(Vec::is_empty));
    }

    #[test]
    fn loop_join() {
        let n = Value(0);
        let old = Value(1);
        let cond = Value(2);
        let body_val = Value(3);
        let one = Value(4);
        let next = Value(5);
        let mut m = func(
            Ty::Bool,
            vec![Ty::Int, Ty::Int, Ty::Bool, Ty::Int, Ty::Int, Ty::Int],
            vec![
                Block {
                    params: vec![n],
                    insts: vec![inst(Some(old), InstKind::Iconst(0))],
                    term: jump(1, vec![]),
                },
                Block {
                    params: vec![],
                    insts: vec![inst(Some(cond), InstKind::Cmp(
                        scorch_ir::CmpOp::Lt,
                        old,
                        n,
                    ))],
                    term: branch(cond, (2, vec![]), (3, vec![])),
                },
                Block {
                    params: vec![],
                    insts: vec![
                        inst(Some(body_val), InstKind::Binary(BinOp::Add, n, n)),
                        inst(Some(one), InstKind::Iconst(1)),
                        inst(Some(next), InstKind::Binary(BinOp::Add, body_val, one)),
                    ],
                    term: jump(1, vec![]),
                },
                Block {
                    params: vec![],
                    insts: vec![],
                    term: Terminator::Return(Some(cond)),
                },
            ],
        );
        assert_eq!(verify(&m), Ok(()));
        let defs = [(BlockId(0), old), (BlockId(2), next)];
        rewrite_uses(&mut m.funcs[0], old, &defs);
        assert_eq!(verify(&m), Ok(()));
        let f = &m.funcs[0];
        assert_eq!(f.blocks[1].params.len(), 1);
        let param = f.blocks[1].params[0];
        assert_eq!(f.blocks[1].insts[0].kind, InstKind::Cmp(
            scorch_ir::CmpOp::Lt,
            param,
            n,
        ));
        let args = target_args(f, BlockId(1));
        assert_eq!(args, vec![vec![old], vec![next]]);
    }

    #[test]
    fn use_in_def_block_untouched() {
        let c = Value(0);
        let old = Value(1);
        let local = Value(2);
        let new_def = Value(3);
        let used = Value(4);
        let mut m = func(
            Ty::Int,
            vec![Ty::Bool, Ty::Int, Ty::Int, Ty::Int, Ty::Int],
            vec![
                Block {
                    params: vec![c, old],
                    insts: vec![inst(Some(local), InstKind::Copy(old))],
                    term: branch(c, (1, vec![]), (2, vec![])),
                },
                Block {
                    params: vec![],
                    insts: vec![inst(Some(new_def), InstKind::Iconst(7))],
                    term: jump(3, vec![]),
                },
                Block {
                    params: vec![],
                    insts: vec![],
                    term: jump(3, vec![]),
                },
                Block {
                    params: vec![],
                    insts: vec![inst(Some(used), InstKind::Copy(old))],
                    term: Terminator::Return(Some(used)),
                },
            ],
        );
        assert_eq!(verify(&m), Ok(()));
        let defs = [(BlockId(0), old), (BlockId(1), new_def)];
        rewrite_uses(&mut m.funcs[0], old, &defs);
        assert_eq!(verify(&m), Ok(()));
        let f = &m.funcs[0];
        assert_eq!(
            f.blocks[0].insts[0].kind,
            InstKind::Copy(old),
            "use inside a def block must stay unchanged"
        );
        assert_eq!(f.blocks[3].params.len(), 1);
        let param = f.blocks[3].params[0];
        assert_eq!(f.blocks[3].insts[0].kind, InstKind::Copy(param));
        let args = target_args(f, BlockId(3));
        let expected: Vec<Vec<Value>> = vec![vec![new_def], vec![old]];
        assert_eq!(args, expected);
    }
}
