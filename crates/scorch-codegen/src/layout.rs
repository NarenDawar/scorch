use std::collections::{BTreeMap, BTreeSet};

use scorch_ir::cfg_utils::reverse_postorder;
use scorch_ir::ir::{BlockId, Function, Terminator};
use scorch_sema::FuncId;

use crate::isel::{SelBlock, SelTerm};
use crate::lower::emit_parallel_copy;
use crate::names::Names;

#[derive(Clone, Copy, PartialEq, Eq)]
enum EdgeKind {
    Jump,
    Then,
    Else,
}

struct EmitCtx<'a> {
    fid: FuncId,
    names: &'a Names,
    obj: &'a str,
    selected: &'a BTreeMap<BlockId, SelBlock>,
    inline: BTreeSet<BlockId>,
}

#[allow(clippy::too_many_arguments)]
pub fn layout_function(
    f: &Function,
    fid: FuncId,
    names: &Names,
    obj: &str,
    selected: &BTreeMap<BlockId, SelBlock>,
    entry_lines: &[String],
    out: &mut BTreeMap<String, Vec<String>>,
    edge_next: &mut u32,
) {
    let reachable = reverse_postorder(f);
    let mut incoming: BTreeMap<BlockId, Vec<EdgeKind>> = BTreeMap::new();
    for &b in &reachable {
        match &f.blocks[b.0 as usize].term {
            Terminator::Jump(call) => {
                incoming.entry(call.block).or_default().push(EdgeKind::Jump);
            }
            Terminator::Branch { then, els, .. } => {
                incoming.entry(then.block).or_default().push(EdgeKind::Then);
                incoming.entry(els.block).or_default().push(EdgeKind::Else);
            }
            Terminator::Return(_) | Terminator::Unreachable => {}
        }
    }
    let mut inline = BTreeSet::new();
    for (&b, edges) in &incoming {
        if b.0 != 0
            && edges.len() == 1
            && matches!(edges[0], EdgeKind::Jump | EdgeKind::Else)
        {
            inline.insert(b);
        }
    }
    let ctx = EmitCtx {
        fid,
        names,
        obj,
        selected,
        inline,
    };
    for b in reachable {
        if ctx.inline.contains(&b) {
            continue;
        }
        let mut lines = Vec::new();
        if b.0 == 0 {
            lines.extend(entry_lines.iter().cloned());
        }
        emit_block(&ctx, b, &mut lines, out, edge_next);
        out.insert(names.block_fn(fid, b), lines);
    }
}

fn emit_block(
    ctx: &EmitCtx,
    b: BlockId,
    lines: &mut Vec<String>,
    out: &mut BTreeMap<String, Vec<String>>,
    edge_next: &mut u32,
) {
    let block = &ctx.selected[&b];
    lines.extend(block.body.iter().cloned());
    match &block.term {
        SelTerm::Jump { target, copies } => {
            emit_parallel_copy(ctx.fid, ctx.obj, ctx.names, copies, lines);
            if ctx.inline.contains(target) {
                emit_block(ctx, *target, lines, out, edge_next);
            } else {
                lines.push(format!(
                    "function {}",
                    ctx.names.block_fn(ctx.fid, *target)
                ));
            }
        }
        SelTerm::Branch { cond, then, els } => {
            let (then_target, then_copies) = then;
            debug_assert!(!ctx.inline.contains(then_target));
            let then_name = branch_target(ctx, *then_target, then_copies, out, edge_next);
            lines.push(format!(
                "execute {cond} run return run function {then_name}"
            ));
            let (els_target, els_copies) = els;
            emit_parallel_copy(ctx.fid, ctx.obj, ctx.names, els_copies, lines);
            if ctx.inline.contains(els_target) {
                emit_block(ctx, *els_target, lines, out, edge_next);
            } else {
                lines.push(format!(
                    "function {}",
                    ctx.names.block_fn(ctx.fid, *els_target)
                ));
            }
        }
        SelTerm::Return(ret_lines) => lines.extend(ret_lines.iter().cloned()),
        SelTerm::Unreachable => {}
    }
}

fn branch_target(
    ctx: &EmitCtx,
    target: BlockId,
    copies: &[(String, String)],
    out: &mut BTreeMap<String, Vec<String>>,
    edge_next: &mut u32,
) -> String {
    let block_name = ctx.names.block_fn(ctx.fid, target);
    if !copies.iter().any(|(dest, src)| dest != src) {
        return block_name;
    }
    let name = ctx.names.edge_fn(ctx.fid, *edge_next);
    *edge_next += 1;
    let mut lines = Vec::new();
    emit_parallel_copy(ctx.fid, ctx.obj, ctx.names, copies, &mut lines);
    lines.push(format!("function {block_name}"));
    out.insert(name.clone(), lines);
    name
}
