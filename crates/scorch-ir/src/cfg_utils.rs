use crate::ir::{BlockCall, Function, Terminator, BlockId};

pub fn predecessors(f: &Function) -> Vec<Vec<BlockId>> {
    let mut preds = vec![Vec::new(); f.blocks.len()];
    for (index, block) in f.blocks.iter().enumerate() {
        let source = BlockId(index as u32);
        match &block.term {
            Terminator::Jump(call) => preds[call.block.0 as usize].push(source),
            Terminator::Branch { then, els, .. } => {
                preds[then.block.0 as usize].push(source);
                preds[els.block.0 as usize].push(source);
            }
            Terminator::Return(_) | Terminator::Unreachable => {}
        }
    }
    preds
}

fn postorder(v: usize, f: &Function, seen: &mut [bool], post: &mut Vec<BlockId>) {
    seen[v] = true;
    let block = &f.blocks[v];
    let mut visit = |id: BlockId| {
        let w = id.0 as usize;
        if !seen[w] {
            postorder(w, f, seen, post);
        }
    };
    match &block.term {
        Terminator::Jump(call) => visit(call.block),
        Terminator::Branch { then, els, .. } => {
            visit(then.block);
            visit(els.block);
        }
        Terminator::Return(_) | Terminator::Unreachable => {}
    }
    post.push(BlockId(v as u32));
}

pub fn reverse_postorder(f: &Function) -> Vec<BlockId> {
    if f.blocks.is_empty() {
        return Vec::new();
    }
    let mut seen = vec![false; f.blocks.len()];
    let mut post = Vec::new();
    postorder(0, f, &mut seen, &mut post);
    post.into_iter().rev().collect()
}

fn for_each_call_mut(term: &mut Terminator, mut f: impl FnMut(&mut BlockCall)) {
    match term {
        Terminator::Jump(call) => f(call),
        Terminator::Branch { then, els, .. } => {
            f(then);
            f(els);
        }
        Terminator::Return(_) | Terminator::Unreachable => {}
    }
}

pub(crate) fn dense_map(reachable: &[bool]) -> Vec<Option<u32>> {
    let mut map = vec![None; reachable.len()];
    let mut next = 0u32;
    for (old, &keep) in reachable.iter().enumerate() {
        if keep {
            map[old] = Some(next);
            next += 1;
        }
    }
    map
}

pub fn remove_unreachable(f: &mut Function) -> bool {
    let count = f.blocks.len();
    if count == 0 {
        return false;
    }
    let mut reachable = vec![false; count];
    reachable[0] = true;
    let mut stack = vec![0usize];
    while let Some(block) = stack.pop() {
        for_each_call_mut(&mut f.blocks[block].term, |call| {
            let target = call.block.0 as usize;
            if !reachable[target] {
                reachable[target] = true;
                stack.push(target);
            }
        });
    }
    if reachable.iter().all(|&r| r) {
        return false;
    }
    let map = dense_map(&reachable);
    let old_blocks = std::mem::take(&mut f.blocks);
    let mut blocks: Vec<_> = old_blocks
        .into_iter()
        .enumerate()
        .filter_map(|(old, block)| reachable[old].then_some(block))
        .collect();
    for block in &mut blocks {
        for_each_call_mut(&mut block.term, |call| {
            call.block = BlockId(map[call.block.0 as usize].expect("reachable target"));
        });
    }
    f.blocks = blocks;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Block, Function, Terminator, Value};
    use scorch_sema::Ty;

    fn jump(b: u32) -> Terminator {
        Terminator::Jump(crate::ir::BlockCall {
            block: BlockId(b),
            args: Vec::new(),
        })
    }

    #[test]
    fn cfg_utils_rpo_and_preds() {
        let f = Function {
            name: "t".to_string(),
            export: false,
            tick: false,
            load: false,
            ret: Ty::Unit,
            value_types: Vec::new(),
            blocks: vec![
                Block {
                    params: Vec::new(),
                    insts: Vec::new(),
                    term: Terminator::Branch {
                        cond: Value(0),
                        then: crate::ir::BlockCall {
                            block: BlockId(1),
                            args: Vec::new(),
                        },
                        els: crate::ir::BlockCall {
                            block: BlockId(1),
                            args: Vec::new(),
                        },
                    },
                },
                Block {
                    params: Vec::new(),
                    insts: Vec::new(),
                    term: jump(0),
                },
                Block {
                    params: Vec::new(),
                    insts: Vec::new(),
                    term: Terminator::Return(None),
                },
            ],
        };
        assert_eq!(
            predecessors(&f),
            vec![vec![BlockId(1)], vec![BlockId(0), BlockId(0)], vec![]]
        );
        assert_eq!(reverse_postorder(&f), vec![BlockId(0), BlockId(1)]);
    }
}
