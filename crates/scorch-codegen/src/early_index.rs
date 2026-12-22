use std::collections::{BTreeMap, BTreeSet};

use scorch_ir::ir::{Function, InstKind, Value};

use crate::liveness::inst_uses;
use crate::macros::const_values;

fn array_index(kind: &InstKind) -> Option<Value> {
    match kind {
        InstKind::ArrayLoad { index, .. } | InstKind::ArrayStore { index, .. } => {
            Some(*index)
        }
        _ => None,
    }
}

fn movable(kind: &InstKind) -> bool {
    matches!(
        kind,
        InstKind::Iconst(_)
            | InstKind::Binary(..)
            | InstKind::Neg(_)
            | InstKind::Copy(_)
            | InstKind::Cmp(..)
            | InstKind::Not(_)
    )
}

pub fn early_index(f: &mut Function) {
    let consts = const_values(f);
    for block in &mut f.blocks {
        let Some(p) = block.insts.iter().position(|inst| {
            array_index(&inst.kind).is_some_and(|index| !consts.contains_key(&index))
        }) else {
            continue;
        };
        let mut defs: BTreeMap<Value, usize> = BTreeMap::new();
        for (i, inst) in block.insts.iter().enumerate() {
            if let Some(result) = inst.result {
                defs.insert(result, i);
            }
        }
        let mut to_move: BTreeSet<usize> = BTreeSet::new();
        for j in p + 1..block.insts.len() {
            let Some(index) = array_index(&block.insts[j].kind) else {
                continue;
            };
            let Some(&def_pos) = defs.get(&index) else {
                continue;
            };
            if def_pos <= p {
                continue;
            }
            let mut positions: BTreeSet<usize> = BTreeSet::new();
            let mut visited: BTreeSet<Value> = BTreeSet::new();
            let mut stack = vec![index];
            let mut ok = true;
            while let Some(value) = stack.pop() {
                if !visited.insert(value) {
                    continue;
                }
                let Some(&pos) = defs.get(&value) else {
                    continue;
                };
                if pos < p {
                    continue;
                }
                if pos == p {
                    ok = false;
                    break;
                }
                let inst = &block.insts[pos];
                if !movable(&inst.kind) {
                    ok = false;
                    break;
                }
                positions.insert(pos);
                for used in inst_uses(&inst.kind) {
                    if !visited.contains(&used) {
                        stack.push(used);
                    }
                }
            }
            if ok {
                to_move.extend(positions);
            }
        }
        if to_move.is_empty() {
            continue;
        }
        let old = std::mem::take(&mut block.insts);
        let mut before = Vec::new();
        let mut moved = Vec::new();
        let mut after = Vec::new();
        for (i, inst) in old.into_iter().enumerate() {
            if to_move.contains(&i) {
                moved.push(inst);
            } else if i < p {
                before.push(inst);
            } else {
                after.push(inst);
            }
        }
        before.extend(moved);
        before.extend(after);
        block.insts = before;
    }
}
