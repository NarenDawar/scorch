use crate::cfg_utils::{predecessors, reverse_postorder};
use crate::ir::{BlockId, Function};

fn intersect(mut b1: usize, mut b2: usize, idom: &[usize], rpo: &[usize]) -> usize {
    while b1 != b2 {
        while rpo[b1] > rpo[b2] {
            b1 = idom[b1];
        }
        while rpo[b2] > rpo[b1] {
            b2 = idom[b2];
        }
    }
    b1
}

pub fn idoms(f: &Function) -> Vec<Option<BlockId>> {
    let n = f.blocks.len();
    let mut result = vec![None; n];
    if n == 0 {
        return result;
    }
    let rpo_order = reverse_postorder(f);
    if rpo_order.is_empty() || rpo_order[0].0 != 0 {
        return result;
    }
    let preds: Vec<Vec<usize>> = predecessors(f)
        .into_iter()
        .map(|p| p.into_iter().map(|b| b.0 as usize).collect())
        .collect();
    let mut rpo = vec![0usize; n];
    for (i, &b) in rpo_order.iter().enumerate() {
        rpo[b.0 as usize] = i;
    }
    let mut idom = vec![usize::MAX; n];
    idom[0] = 0;
    loop {
        let mut changed = false;
        for &b in rpo_order.iter().skip(1) {
            let b = b.0 as usize;
            let mut new_idom = usize::MAX;
            for &p in &preds[b] {
                if idom[p] == usize::MAX {
                    continue;
                }
                new_idom = if new_idom == usize::MAX {
                    p
                } else {
                    intersect(p, new_idom, &idom, &rpo)
                };
            }
            if idom[b] != new_idom {
                idom[b] = new_idom;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for (b, &parent) in idom.iter().enumerate() {
        if parent != usize::MAX {
            result[b] = if parent == b { None } else { Some(BlockId(parent as u32)) };
        }
    }
    result
}

pub fn dominates(idoms: &[Option<BlockId>], a: BlockId, b: BlockId) -> bool {
    if a == b {
        return true;
    }
    let mut cur = b;
    loop {
        match idoms.get(cur.0 as usize).copied().flatten() {
            Some(parent) => {
                if parent == a {
                    return true;
                }
                if parent == cur {
                    return false;
                }
                cur = parent;
            }
            None => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Block, BlockCall, Function, Terminator, Value};
    use scorch_sema::Ty;

    fn jump(b: u32) -> Terminator {
        Terminator::Jump(BlockCall {
            block: BlockId(b),
            args: Vec::new(),
        })
    }

    #[test]
    fn dom_idoms_loop() {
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
                    term: jump(1),
                },
                Block {
                    params: Vec::new(),
                    insts: Vec::new(),
                    term: Terminator::Branch {
                        cond: Value(0),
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
                    term: jump(1),
                },
                Block {
                    params: Vec::new(),
                    insts: Vec::new(),
                    term: Terminator::Return(None),
                },
                Block {
                    params: Vec::new(),
                    insts: Vec::new(),
                    term: Terminator::Return(None),
                },
            ],
        };
        let idoms = idoms(&f);
        assert_eq!(idoms[0], None);
        assert_eq!(idoms[1], Some(BlockId(0)));
        assert_eq!(idoms[2], Some(BlockId(1)));
        assert_eq!(idoms[3], Some(BlockId(1)));
        assert_eq!(idoms[4], None);
        assert!(dominates(&idoms, BlockId(0), BlockId(3)));
        assert!(dominates(&idoms, BlockId(1), BlockId(2)));
        assert!(!dominates(&idoms, BlockId(2), BlockId(3)));
        assert!(dominates(&idoms, BlockId(2), BlockId(2)));
    }
}
