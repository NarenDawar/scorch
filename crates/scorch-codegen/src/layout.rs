use std::collections::{BTreeMap, BTreeSet};

use scorch_ir::cfg_utils::{predecessors, reverse_postorder};
use scorch_ir::dom::{dominates, idoms};
use scorch_ir::ir::{BlockId, Function, Terminator};
use scorch_sema::FuncId;

use crate::isel::{SelBlock, SelTerm};
use crate::lower::emit_parallel_copy;
use crate::macroize::{has_marker, markers};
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
    if_conv: BTreeMap<BlockId, Vec<String>>,
    /// Branches whose `then` side falls through and whose `else` side jumps.
    flipped: BTreeSet<BlockId>,
}

/// Swaps the outcome of an `execute` condition. Only a single score test can be
/// negated by its first word: a raw test may hold several chained conditions.
fn negate(cond: &str) -> Option<String> {
    let tokens: Vec<&str> = cond.split_whitespace().collect();
    if tokens.get(1) != Some(&"score")
        || !(tokens.len() == 6 && tokens[4] == "matches" || tokens.len() == 7)
    {
        return None;
    }
    if let Some(rest) = cond.strip_prefix("if ") {
        Some(format!("unless {rest}"))
    } else {
        cond.strip_prefix("unless ").map(|rest| format!("if {rest}"))
    }
}

/// For every block, the number of loops around it.
fn loop_depths(f: &Function) -> Vec<u32> {
    let doms = idoms(f);
    let preds = predecessors(f);
    let mut depth = vec![0; f.blocks.len()];
    let reachable = reverse_postorder(f);
    for &header in &reachable {
        let mut body = BTreeSet::from([header]);
        let mut work: Vec<BlockId> = preds[header.0 as usize]
            .iter()
            .copied()
            .filter(|p| reachable.contains(p) && dominates(&doms, header, *p))
            .collect();
        if work.is_empty() {
            continue;
        }
        while let Some(b) = work.pop() {
            if body.insert(b) {
                work.extend(preds[b.0 as usize].iter().filter(|p| reachable.contains(p)));
            }
        }
        for b in body {
            depth[b.0 as usize] += 1;
        }
    }
    depth
}

fn is_command(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty() && !trimmed.starts_with('#')
}

fn all_self_copies(copies: &[(String, String)]) -> bool {
    copies.iter().all(|(dest, src)| dest == src)
}

fn element_array(holder: &str) -> Option<&str> {
    let rest = holder.strip_prefix("$a.")?;
    let (name, _) = rest.split_once('.')?;
    Some(name)
}

fn cond_reads(cond: &str) -> Vec<(&str, &str)> {
    let tokens: Vec<&str> = cond.split_whitespace().collect();
    let mut reads = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let is_score = tokens[i] == "score"
            || matches!(tokens[i], "<" | "<=" | ">" | ">=" | "=");
        if is_score && i + 2 < tokens.len() {
            reads.push((tokens[i + 1], tokens[i + 2]));
            i += 3;
        } else {
            i += 1;
        }
    }
    reads
}

#[allow(clippy::too_many_arguments)]
fn convertible_then(
    cond: &str,
    then_target: BlockId,
    then_copies: &[(String, String)],
    els_target: BlockId,
    els_copies: &[(String, String)],
    incoming: &BTreeMap<BlockId, Vec<EdgeKind>>,
    selected: &BTreeMap<BlockId, SelBlock>,
) -> Option<Vec<String>> {
    if then_target == els_target || then_target.0 == 0 {
        return None;
    }
    if incoming
        .get(&then_target)
        .is_none_or(|edges| edges.len() != 1)
    {
        return None;
    }
    if !all_self_copies(then_copies) || !all_self_copies(els_copies) {
        return None;
    }
    let then_block = selected.get(&then_target)?;
    let commands: Vec<String> = then_block
        .body
        .iter()
        .filter(|line| is_command(line))
        .cloned()
        .collect();
    if commands.is_empty() || commands.len() > 2 {
        return None;
    }
    for cmd in &commands {
        let trimmed = cmd.trim();
        if trimmed.starts_with("execute")
            || trimmed.starts_with("function")
            || trimmed.starts_with("return")
            || trimmed.contains(" run ")
        {
            return None;
        }
    }
    let SelTerm::Jump { target, copies } = &then_block.term else {
        return None;
    };
    if *target != els_target || !all_self_copies(copies) {
        return None;
    }
    let reads = cond_reads(cond);
    // Each converted command re-tests the condition, so with two commands the
    // first write must provably not change it: only a single plain score test
    // (a raw test can read scores through a selector), and no selector or `*`
    // holder that could alias another holder.
    if commands.len() > 1 {
        let tokens: Vec<&str> = cond.split_whitespace().collect();
        let plain_score = matches!(tokens.first(), Some(&"if") | Some(&"unless"))
            && tokens.get(1) == Some(&"score")
            && (tokens.len() == 6 && tokens[4] == "matches"
                || tokens.len() == 7 && matches!(tokens[4], "<" | "<=" | "=" | ">" | ">="));
        let aliasing = |h: &str| h.starts_with('@') || h == "*";
        let write_aliases = commands
            .iter()
            .any(|c| c.split_whitespace().nth(3).is_some_and(aliasing));
        if !plain_score || write_aliases || reads.iter().any(|(h, _)| aliasing(h)) {
            return None;
        }
        if let Some(holder) = commands[0].split_whitespace().nth(3) {
            let cond_tokens: BTreeSet<&str> = cond.split_whitespace().collect();
            if cond_tokens.contains(holder) || markers(cond).contains(&holder) {
                return None;
            }
        }
    }
    for cmd in &commands {
        let tokens: Vec<&str> = cmd.split_whitespace().collect();
        if tokens.len() < 5 || tokens[0] != "scoreboard" || tokens[1] != "players" {
            return None;
        }
        if !matches!(tokens[2], "set" | "add" | "remove" | "operation" | "reset") {
            return None;
        }
        let write = (tokens[3], tokens[4]);
        if reads.contains(&write) {
            return None;
        }
    }
    let cond_arrays: BTreeSet<&str> = cond
        .split_whitespace()
        .filter_map(element_array)
        .collect();
    let cond_has_element = has_marker(cond) || !cond_arrays.is_empty();
    if cond_has_element {
        for cmd in &commands {
            let Some(holder) = cmd.split_whitespace().nth(3) else {
                continue;
            };
            if let Some(array) = element_array(holder)
                && (cond_arrays.is_empty() || cond_arrays.contains(array))
            {
                return None;
            }
        }
    }
    Some(commands)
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
        push_incoming(&mut incoming, &f.blocks[b.0 as usize].term);
    }
    let mut if_conv = BTreeMap::new();
    let mut suppressed = BTreeSet::new();
    for &p in &reachable {
        let SelTerm::Branch {
            cond,
            then: (then_target, then_copies),
            els: (els_target, els_copies),
        } = &selected[&p].term
        else {
            continue;
        };
        if let Some(commands) = convertible_then(
            cond,
            *then_target,
            then_copies,
            *els_target,
            els_copies,
            &incoming,
            selected,
        ) {
            if_conv.insert(p, commands);
            suppressed.insert(*then_target);
        }
    }
    let mut effective_incoming: BTreeMap<BlockId, Vec<EdgeKind>> = BTreeMap::new();
    for &b in &reachable {
        if suppressed.contains(&b) {
            continue;
        }
        push_incoming(&mut effective_incoming, &f.blocks[b.0 as usize].term);
    }
    let mut inline = BTreeSet::new();
    for (&b, edges) in &effective_incoming {
        if b.0 != 0
            && !suppressed.contains(&b)
            && edges.len() == 1
            && matches!(edges[0], EdgeKind::Jump | EdgeKind::Else)
        {
            inline.insert(b);
        }
    }
    // A side that stays in the loop falls through when the other side leaves it.
    let depth = loop_depths(f);
    let mut flipped = BTreeSet::new();
    for (&p, block) in selected {
        let SelTerm::Branch { cond, then, els } = &block.term else {
            continue;
        };
        if !if_conv.contains_key(&p)
            && depth[then.0.0 as usize] > depth[els.0.0 as usize]
            && effective_incoming
                .get(&then.0)
                .is_some_and(|edges| edges.len() == 1)
            && negate(cond).is_some()
        {
            flipped.insert(p);
            inline.insert(then.0);
            inline.remove(&els.0);
        }
    }
    let ctx = EmitCtx {
        fid,
        names,
        obj,
        selected,
        inline,
        if_conv,
        flipped,
    };
    for b in reachable {
        if ctx.inline.contains(&b) || suppressed.contains(&b) {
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

fn push_incoming(incoming: &mut BTreeMap<BlockId, Vec<EdgeKind>>, term: &Terminator) {
    match term {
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
            let negated = negate(cond).filter(|_| ctx.flipped.contains(&b));
            let (cond, then, els) = match &negated {
                Some(negated) => (negated, els, then),
                None => (cond, then, els),
            };
            if let Some(commands) = ctx.if_conv.get(&b) {
                for cmd in commands {
                    lines.push(format!("execute {cond} run {cmd}"));
                }
            } else {
                let (then_target, then_copies) = then;
                debug_assert!(!ctx.inline.contains(then_target));
                let then_name = branch_target(ctx, *then_target, then_copies, out, edge_next);
                lines.push(format!(
                    "execute {cond} run return run function {then_name}"
                ));
            }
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
