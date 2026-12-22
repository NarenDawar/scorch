//! Operand fusion: an array load with one use is read by the command that uses it,
//! and `a[i] op= x` becomes one command on the element.
//!
//! A fused load is first moved to just before its user. The index then counts as
//! live up to the command that reads the element, without special liveness rules.

use std::collections::BTreeMap;

use scorch_ir::ir::{BinOp, Function, InstKind, Terminator, Value};
use scorch_sema::{ArrayId, ArrayInfo};

use crate::liveness::{inst_uses, term_uses};
use crate::macros::const_values;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Element {
    pub array: ArrayId,
    pub index: Value,
    /// The index is known to be in range.
    pub proven: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Fusion {
    loads: BTreeMap<Value, Element>,
    in_place: BTreeMap<Value, Element>,
}

impl Fusion {
    /// `v` is an array load without a register: its user reads the element.
    pub fn load(&self, v: Value) -> Option<Element> {
        self.loads.get(&v).copied()
    }

    /// `v` is the result of a `Binary` that updates the element itself; the store
    /// of `v` that follows it emits nothing.
    pub fn in_place(&self, v: Value) -> Option<Element> {
        self.in_place.get(&v).copied()
    }

    pub fn has_register(&self, v: Value) -> bool {
        !self.loads.contains_key(&v) && !self.in_place.contains_key(&v)
    }
}

struct Facts<'a> {
    arrays: &'a [ArrayInfo],
    pure: &'a [bool],
    consts: BTreeMap<Value, i32>,
    uses: Vec<u32>,
}

impl Facts<'_> {
    fn single_use(&self, v: Value) -> bool {
        self.uses[v.0 as usize] == 1
    }

    fn same_index(&self, a: Value, b: Value) -> bool {
        a == b || matches!((self.consts.get(&a), self.consts.get(&b)), (Some(x), Some(y)) if x == y)
    }

    fn different_index(&self, a: Value, b: Value) -> bool {
        matches!((self.consts.get(&a), self.consts.get(&b)), (Some(x), Some(y)) if x != y)
    }

    /// The element of an access, or `None` for a constant index out of range.
    fn element(&self, array: ArrayId, index: Value, in_bounds: bool) -> Option<Element> {
        let proven = match self.consts.get(&index) {
            Some(&c) => {
                if c < 0 || c as u32 >= self.arrays[array.0 as usize].len {
                    return None;
                }
                true
            }
            None => in_bounds,
        };
        Some(Element {
            array,
            index,
            proven,
        })
    }

    /// Reading `e` after `kind` could give another value than reading it before.
    fn may_change(&self, kind: &InstKind, e: Element) -> bool {
        match kind {
            InstKind::ArrayStore { array, index, .. } => {
                *array == e.array && !self.different_index(*index, e.index)
            }
            InstKind::RawCmd(_) | InstKind::RawTest(_) => true,
            InstKind::Call(g, _) => !self.pure.get(g.0 as usize).copied().unwrap_or(false),
            _ => false,
        }
    }
}

fn count_uses(f: &Function) -> Vec<u32> {
    let mut uses = vec![0; f.value_types.len()];
    for block in &f.blocks {
        let insts = block.insts.iter().flat_map(|inst| inst_uses(&inst.kind));
        for v in insts.chain(term_uses(&block.term)) {
            uses[v.0 as usize] += 1;
        }
    }
    uses
}

fn commutative(op: BinOp) -> bool {
    matches!(op, BinOp::Add | BinOp::Mul | BinOp::Min | BinOp::Max)
}

/// `arrays` and `pure` (by function index) describe the whole module.
pub fn fuse_loads(f: &mut Function, arrays: &[ArrayInfo], pure: &[bool]) -> Fusion {
    let facts = Facts {
        arrays,
        pure,
        consts: const_values(f),
        uses: count_uses(f),
    };
    let mut fusion = Fusion::default();
    for b in 0..f.blocks.len() {
        fuse_block(f, b, &facts, &mut fusion);
    }
    fusion
}

fn fuse_block(f: &mut Function, b: usize, facts: &Facts, fusion: &mut Fusion) {
    let mut at = 0;
    while at < f.blocks[b].insts.len() {
        fuse_operands(f, b, at, facts, fusion);
        at += 1;
    }
    if let Terminator::Branch { cond, .. } = &f.blocks[b].term {
        try_fuse(f, b, at, *cond, true, facts, fusion);
    }
}

/// Fuses the operands of instruction `at`. Moving a load of the same block to just
/// before `at` leaves `at` at the same position.
fn fuse_operands(f: &mut Function, b: usize, at: usize, facts: &Facts, fusion: &mut Fusion) {
    let inst = &f.blocks[b].insts[at];
    match inst.kind {
        InstKind::Binary(op, x, y) => {
            let needs_proof = matches!(op, BinOp::Min | BinOp::Max);
            if let Some(result) = inst.result
                && let Some(e) = updated_element(f, b, at, result, facts)
            {
                for (element, other) in [(x, y), (y, x)] {
                    if (element == x || commutative(op))
                        && let Some(load) = updates(f, b, at, element, e, facts)
                    {
                        let proven = e.proven || load.proven;
                        fusion.in_place.insert(result, Element { proven, ..e });
                        f.blocks[b].insts[at].kind = InstKind::Binary(op, element, other);
                        try_fuse(f, b, at, element, false, facts, fusion);
                        try_fuse(f, b, at, other, needs_proof, facts, fusion);
                        return;
                    }
                }
            }
            // A constant right operand is cheaper as an immediate on the loaded value.
            if commutative(op) && (facts.consts.contains_key(&x) || facts.consts.contains_key(&y))
            {
                return;
            }
            if !try_fuse(f, b, at, y, needs_proof, facts, fusion)
                && commutative(op)
                && try_fuse(f, b, at, x, needs_proof, facts, fusion)
            {
                f.blocks[b].insts[at].kind = InstKind::Binary(op, y, x);
            }
        }
        // Conditions fail on unset holders, so these need an index in range.
        InstKind::Cmp(_, x, y) => {
            try_fuse(f, b, at, x, true, facts, fusion);
            try_fuse(f, b, at, y, true, facts, fusion);
        }
        InstKind::Not(x) => {
            try_fuse(f, b, at, x, true, facts, fusion);
        }
        InstKind::ScoreStore { value, .. } => {
            try_fuse(f, b, at, value, false, facts, fusion);
        }
        InstKind::ArrayStore { value, .. } => {
            if fusion.has_register(value) {
                try_fuse(f, b, at, value, false, facts, fusion);
            }
        }
        _ => {}
    }
}

/// The element that the instruction after `at` stores `result` into, if that is
/// the only use of `result`.
fn updated_element(
    f: &Function,
    b: usize,
    at: usize,
    result: Value,
    facts: &Facts,
) -> Option<Element> {
    let next = f.blocks[b].insts.get(at + 1)?;
    match next.kind {
        InstKind::ArrayStore {
            array,
            index,
            value,
            in_bounds,
        } if value == result && facts.single_use(result) => facts.element(array, index, in_bounds),
        _ => None,
    }
}

/// `v` is a fusable load of the element `e`.
fn updates(
    f: &Function,
    b: usize,
    at: usize,
    v: Value,
    e: Element,
    facts: &Facts,
) -> Option<Element> {
    let (_, load) = fusable(f, b, at, v, false, facts)?;
    (load.array == e.array && facts.same_index(load.index, e.index)).then_some(load)
}

fn fusable(
    f: &Function,
    b: usize,
    at: usize,
    v: Value,
    needs_proof: bool,
    facts: &Facts,
) -> Option<(usize, Element)> {
    if !facts.single_use(v) {
        return None;
    }
    let insts = &f.blocks[b].insts;
    let from = insts[..at].iter().position(|inst| inst.result == Some(v))?;
    let InstKind::ArrayLoad {
        array,
        index,
        in_bounds,
    } = insts[from].kind
    else {
        return None;
    };
    let e = facts.element(array, index, in_bounds)?;
    if needs_proof && !e.proven
        || insts[from + 1..at]
            .iter()
            .any(|inst| facts.may_change(&inst.kind, e))
    {
        return None;
    }
    Some((from, e))
}

/// Fuses load `v` into the user at position `at` (the terminator is at the end).
fn try_fuse(
    f: &mut Function,
    b: usize,
    at: usize,
    v: Value,
    needs_proof: bool,
    facts: &Facts,
    fusion: &mut Fusion,
) -> bool {
    let Some((from, e)) = fusable(f, b, at, v, needs_proof, facts) else {
        return false;
    };
    f.blocks[b].insts[from..at].rotate_left(1);
    fusion.loads.insert(v, e);
    true
}
