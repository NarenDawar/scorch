use std::collections::{HashMap, HashSet};

use scorch_ir::cfg_utils::{predecessors, reverse_postorder};
use scorch_ir::dom::{dominates, idoms};
use scorch_ir::{BinOp, BlockId, CmpOp, Function, InstKind, Module, Terminator, Value};
use scorch_sema::arith;
use scorch_sema::{ArrayInfo, Ty};

const I32_MIN: i64 = i32::MIN as i64;
const I32_MAX: i64 = i32::MAX as i64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Range {
    Bottom,
    Empty,
    Interval(i64, i64),
}

impl Range {
    const TOP: Range = Range::Interval(I32_MIN, I32_MAX);

    fn bool_range() -> Range {
        Range::Interval(0, 1)
    }

    fn interval(lo: i64, hi: i64) -> Range {
        if lo > hi {
            Range::Empty
        } else {
            Range::Interval(lo, hi)
        }
    }

    #[cfg(test)]
    fn contains(self, value: i32) -> bool {
        match self {
            Range::Interval(lo, hi) => lo <= value as i64 && value as i64 <= hi,
            Range::Bottom | Range::Empty => false,
        }
    }
}

fn union_ranges(a: Range, b: Range) -> Range {
    match (a, b) {
        (Range::Bottom, x) | (x, Range::Bottom) => x,
        (Range::Empty, x) | (x, Range::Empty) => x,
        (Range::Interval(al, ah), Range::Interval(bl, bh)) => {
            Range::Interval(al.min(bl), ah.max(bh))
        }
    }
}

fn intersect_ranges(a: Range, b: Range) -> Range {
    match (a, b) {
        (Range::Empty, _) | (_, Range::Empty) => Range::Empty,
        (Range::Bottom, x) | (x, Range::Bottom) => x,
        (Range::Interval(al, ah), Range::Interval(bl, bh)) => {
            Range::interval(al.max(bl), ah.min(bh))
        }
    }
}

fn checked(lo: i64, hi: i64) -> Range {
    if lo < I32_MIN || hi > I32_MAX {
        Range::TOP
    } else {
        Range::Interval(lo, hi)
    }
}

fn eval_neg(r: Range) -> Range {
    match r {
        Range::Bottom => Range::Bottom,
        Range::Empty => Range::Empty,
        Range::Interval(lo, hi) => checked(-hi, -lo),
    }
}

fn eval_binary(op: BinOp, a: Range, b: Range, same: bool) -> Range {
    let (Range::Interval(al, ah), Range::Interval(bl, bh)) = (a, b) else {
        if matches!(a, Range::Empty) || matches!(b, Range::Empty) {
            return Range::Empty;
        }
        if matches!(a, Range::Bottom) || matches!(b, Range::Bottom) {
            return Range::Bottom;
        }
        unreachable!("interval match handled all range variants");
    };
    match op {
        BinOp::Add => checked(al + bl, ah + bh),
        BinOp::Sub => checked(al - bh, ah - bl),
        BinOp::Mul => {
            if same {
                let ll = al * al;
                let hh = ah * ah;
                let (lo, hi) = if al >= 0 {
                    (ll, hh)
                } else if ah <= 0 {
                    (hh, ll)
                } else {
                    (0, ll.max(hh))
                };
                checked(lo, hi)
            } else {
                let p1 = al * bl;
                let p2 = al * bh;
                let p3 = ah * bl;
                let p4 = ah * bh;
                checked(
                    p1.min(p2).min(p3).min(p4),
                    p1.max(p2).max(p3).max(p4),
                )
            }
        }
        BinOp::Div => {
            if bl == bh && bl > 0 {
                let c = bl as i32;
                let lo = arith::floor_div(al as i32, c) as i64;
                let hi = arith::floor_div(ah as i32, c) as i64;
                Range::Interval(lo, hi)
            } else {
                Range::TOP
            }
        }
        BinOp::Rem => {
            if bl == bh && bl > 0 {
                let c = bl;
                if al >= 0 && ah < c {
                    Range::Interval(al, ah)
                } else {
                    Range::Interval(0, c - 1)
                }
            } else {
                Range::TOP
            }
        }
        BinOp::Min => Range::Interval(al.min(bl), ah.min(bh)),
        BinOp::Max => Range::Interval(al.max(bl), ah.max(bh)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Relation {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

fn relation(op: CmpOp, want: bool) -> Relation {
    match (op, want) {
        (CmpOp::Eq, true) | (CmpOp::Ne, false) => Relation::Eq,
        (CmpOp::Eq, false) | (CmpOp::Ne, true) => Relation::Ne,
        (CmpOp::Lt, true) | (CmpOp::Ge, false) => Relation::Lt,
        (CmpOp::Lt, false) | (CmpOp::Ge, true) => Relation::Ge,
        (CmpOp::Le, true) | (CmpOp::Gt, false) => Relation::Le,
        (CmpOp::Le, false) | (CmpOp::Gt, true) => Relation::Gt,
    }
}

fn narrow_pair(op: CmpOp, want: bool, rx: Range, ry: Range, same: bool) -> (Range, Range) {
    let (Range::Interval(xl, xh), Range::Interval(yl, yh)) = (rx, ry) else {
        if matches!(rx, Range::Empty) || matches!(ry, Range::Empty) {
            return (Range::Empty, Range::Empty);
        }
        return (rx, ry);
    };
    if same {
        let always = matches!(op, CmpOp::Eq | CmpOp::Le | CmpOp::Ge);
        if always == want {
            return (rx, ry);
        }
        return (Range::Empty, Range::Empty);
    }
    let mut xl2 = xl;
    let mut xh2 = xh;
    let mut yl2 = yl;
    let mut yh2 = yh;
    match relation(op, want) {
        Relation::Lt => {
            xh2 = xh2.min(yh - 1);
            yl2 = yl2.max(xl + 1);
        }
        Relation::Le => {
            xh2 = xh2.min(yh);
            yl2 = yl2.max(xl);
        }
        Relation::Gt => {
            xl2 = xl2.max(yl + 1);
            yh2 = yh2.min(xh - 1);
        }
        Relation::Ge => {
            xl2 = xl2.max(yl);
            yh2 = yh2.min(xh);
        }
        Relation::Eq => {
            let lo = xl.max(yl);
            let hi = xh.min(yh);
            return if lo <= hi {
                (Range::Interval(lo, hi), Range::Interval(lo, hi))
            } else {
                (Range::Empty, Range::Empty)
            };
        }
        Relation::Ne => {
            if yl == yh {
                let c = yl;
                if xl == c {
                    xl2 = xl2.max(c + 1);
                }
                if xh == c {
                    xh2 = xh2.min(c - 1);
                }
            }
            if xl == xh {
                let c = xl;
                if yl == c {
                    yl2 = yl2.max(c + 1);
                }
                if yh == c {
                    yh2 = yh2.min(c - 1);
                }
            }
        }
    }
    let nx = Range::interval(xl2, xh2);
    let ny = Range::interval(yl2, yh2);
    if matches!(nx, Range::Empty) || matches!(ny, Range::Empty) {
        (Range::Empty, Range::Empty)
    } else {
        (nx, ny)
    }
}

#[derive(Clone, Copy)]
struct Constraint {
    op: CmpOp,
    x: Value,
    y: Value,
    want: bool,
}

#[derive(Clone, Copy)]
enum Def<'a> {
    Param,
    Inst(&'a InstKind),
}

struct Edge {
    source: BlockId,
    target: BlockId,
    args: Vec<Value>,
    constraint: Option<Constraint>,
}

pub fn mark_in_bounds(m: &mut Module) -> bool {
    let Module { funcs, arrays } = m;
    let mut changed = false;
    for f in funcs {
        for (bi, ii) in proven_marks(f, arrays) {
            if let Some(block) = f.blocks.get_mut(bi)
                && let Some(inst) = block.insts.get_mut(ii)
            {
                match &mut inst.kind {
                    InstKind::ArrayLoad { in_bounds, .. }
                    | InstKind::ArrayStore { in_bounds, .. } => {
                        if !*in_bounds {
                            *in_bounds = true;
                            changed = true;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    changed
}

struct Analyzer<'a> {
    f: &'a Function,
    defs: Vec<Option<Def<'a>>>,
    rpo: Vec<BlockId>,
    reachable: Vec<bool>,
    edges: Vec<Edge>,
    incoming_edges: Vec<Vec<usize>>,
    block_constraints: Vec<Vec<Constraint>>,
    thresholds: Vec<i64>,
}

fn resolve_condition(
    cond: Value,
    defs: &[Option<Def<'_>>],
) -> Option<(CmpOp, Value, Value, bool)> {
    let mut v = cond;
    let mut neg = false;
    for _ in 0..64 {
        match defs.get(v.0 as usize).copied().flatten()? {
            Def::Inst(InstKind::Not(inner)) => {
                neg = !neg;
                v = *inner;
            }
            Def::Inst(InstKind::Cmp(op, x, y)) => return Some((*op, *x, *y, neg)),
            _ => return None,
        }
    }
    None
}

fn block_depth(idoms: &[Option<BlockId>], block: BlockId) -> usize {
    let mut cur = block;
    let mut depth = 0;
    while let Some(parent) = idoms.get(cur.0 as usize).copied().flatten() {
        if parent == cur {
            break;
        }
        cur = parent;
        depth += 1;
        if depth > idoms.len() + 1 {
            break;
        }
    }
    depth
}

fn collect_thresholds(f: &Function) -> Vec<i64> {
    let mut list = vec![0, I32_MIN, I32_MAX];
    for block in &f.blocks {
        for inst in &block.insts {
            if let InstKind::Iconst(n) = &inst.kind {
                let n = *n as i64;
                list.push(n);
                list.push(n - 1);
                list.push(n + 1);
            }
        }
    }
    list.sort();
    list.dedup();
    list
}

impl<'a> Analyzer<'a> {
    fn new(f: &'a Function) -> Self {
        let num_values = f.value_types.len();
        let mut defs: Vec<Option<Def<'a>>> = vec![None; num_values];
        for block in &f.blocks {
            for &p in &block.params {
                if let Some(slot) = defs.get_mut(p.0 as usize) {
                    *slot = Some(Def::Param);
                }
            }
            for inst in &block.insts {
                if let Some(r) = inst.result
                    && let Some(slot) = defs.get_mut(r.0 as usize)
                {
                    *slot = Some(Def::Inst(&inst.kind));
                }
            }
        }
        let mut edges = Vec::new();
        for (src_idx, block) in f.blocks.iter().enumerate() {
            let source = BlockId(src_idx as u32);
            match &block.term {
                Terminator::Jump(call) => edges.push(Edge {
                    source,
                    target: call.block,
                    args: call.args.clone(),
                    constraint: None,
                }),
                Terminator::Branch { cond, then, els } => {
                    let same = then.block == els.block;
                    let resolved = if same {
                        None
                    } else {
                        resolve_condition(*cond, &defs)
                    };
                    edges.push(Edge {
                        source,
                        target: then.block,
                        args: then.args.clone(),
                        constraint: resolved.map(|(op, x, y, neg)| Constraint {
                            op,
                            x,
                            y,
                            want: true ^ neg,
                        }),
                    });
                    edges.push(Edge {
                        source,
                        target: els.block,
                        args: els.args.clone(),
                        constraint: resolved.map(|(op, x, y, neg)| Constraint {
                            op,
                            x,
                            y,
                            want: false ^ neg,
                        }),
                    });
                }
                Terminator::Return(_) | Terminator::Unreachable => {}
            }
        }
        let nb = f.blocks.len();
        let mut incoming_edges = vec![Vec::new(); nb];
        for (ei, edge) in edges.iter().enumerate() {
            if let Some(list) = incoming_edges.get_mut(edge.target.0 as usize) {
                list.push(ei);
            }
        }
        let preds = predecessors(f);
        let incoming_count: Vec<usize> = (0..nb)
            .map(|i| preds.get(i).map_or(0, |p| p.len()))
            .collect();
        let idom_list = idoms(f);
        let rpo = reverse_postorder(f);
        let mut reachable = vec![false; nb];
        for &b in &rpo {
            if let Some(slot) = reachable.get_mut(b.0 as usize) {
                *slot = true;
            }
        }
        let depths: Vec<usize> = (0..nb)
            .map(|i| block_depth(&idom_list, BlockId(i as u32)))
            .collect();
        let mut block_constraints: Vec<Vec<Constraint>> = vec![Vec::new(); nb];
        for (b_idx, list) in block_constraints.iter_mut().enumerate() {
            if !reachable.get(b_idx).copied().unwrap_or(false) {
                continue;
            }
            let b = BlockId(b_idx as u32);
            let mut found: Vec<(usize, Constraint)> = Vec::new();
            for edge in &edges {
                let Some(constraint) = edge.constraint else {
                    continue;
                };
                let s = edge.target;
                let s_idx = s.0 as usize;
                if incoming_count.get(s_idx).copied().unwrap_or(0) != 1 {
                    continue;
                }
                if !dominates(&idom_list, s, b) {
                    continue;
                }
                found.push((depths.get(s_idx).copied().unwrap_or(0), constraint));
            }
            found.sort_by_key(|(depth, _)| *depth);
            *list = found.into_iter().map(|(_, c)| c).collect();
        }
        let thresholds = collect_thresholds(f);
        Analyzer {
            f,
            defs,
            rpo,
            reachable,
            edges,
            incoming_edges,
            block_constraints,
            thresholds,
        }
    }

    fn iconst(&self, value: Value) -> Option<i64> {
        match self.defs.get(value.0 as usize).copied().flatten()? {
            Def::Inst(InstKind::Iconst(n)) => Some(*n as i64),
            _ => None,
        }
    }

    fn origin_of(&self, value: Value) -> Option<(Value, i64, bool)> {
        match self.defs.get(value.0 as usize).copied().flatten()? {
            Def::Inst(InstKind::Binary(BinOp::Add, a, b)) => {
                if let Some(c) = self.iconst(*b) {
                    Some((*a, c, true))
                } else {
                    self.iconst(*a).map(|c| (*b, c, true))
                }
            }
            Def::Inst(InstKind::Binary(BinOp::Sub, a, b)) => {
                self.iconst(*b).map(|c| (*a, c, false))
            }
            _ => None,
        }
    }

    fn add_chain(&self, value: Value, active: &mut Vec<Value>, seen: &mut HashSet<Value>) {
        let mut cur = value;
        loop {
            if !seen.insert(cur) {
                break;
            }
            active.push(cur);
            match self.origin_of(cur) {
                Some((x, _, _)) => cur = x,
                None => break,
            }
        }
    }

    fn narrow_propagate(
        &self,
        target: Value,
        target_initial: Range,
        constraints: &[Constraint],
        initial: impl Fn(Value) -> Range,
    ) -> Range {
        if matches!(target_initial, Range::Bottom | Range::Empty) {
            return target_initial;
        }
        let mut active = Vec::new();
        let mut seen = HashSet::new();
        self.add_chain(target, &mut active, &mut seen);
        for c in constraints {
            self.add_chain(c.x, &mut active, &mut seen);
            self.add_chain(c.y, &mut active, &mut seen);
        }
        let mut vals: HashMap<Value, Range> = HashMap::with_capacity(active.len());
        for &w in &active {
            let iv = if w == target {
                target_initial
            } else {
                initial(w)
            };
            vals.insert(w, iv);
        }
        let cap = (active.len() + 1) * (constraints.len() + 1) * 4 + 16;
        for _ in 0..cap {
            let mut changed = false;
            for c in constraints {
                let rx = vals.get(&c.x).copied().unwrap_or(Range::Bottom);
                let ry = vals.get(&c.y).copied().unwrap_or(Range::Bottom);
                if matches!(rx, Range::Empty) || matches!(ry, Range::Empty) {
                    return Range::Empty;
                }
                if matches!(rx, Range::Bottom) || matches!(ry, Range::Bottom) {
                    continue;
                }
                let (nx, ny) = narrow_pair(c.op, c.want, rx, ry, c.x == c.y);
                if matches!(nx, Range::Empty) || matches!(ny, Range::Empty) {
                    return Range::Empty;
                }
                if nx != rx {
                    vals.insert(c.x, nx);
                    changed = true;
                }
                if ny != ry {
                    vals.insert(c.y, ny);
                    changed = true;
                }
            }
            for &w in &active {
                let rw = vals.get(&w).copied().unwrap_or(Range::Bottom);
                let Range::Interval(wl, wh) = rw else {
                    continue;
                };
                let Some((x, c, is_add)) = self.origin_of(w) else {
                    continue;
                };
                let rx = vals.get(&x).copied().unwrap_or(Range::Bottom);
                let Range::Interval(xl, xh) = rx else {
                    continue;
                };
                let safe = if is_add {
                    xl + c >= I32_MIN && xh + c <= I32_MAX
                } else {
                    xl - c >= I32_MIN && xh - c <= I32_MAX
                };
                if !safe {
                    continue;
                }
                let (nl, nh) = if is_add {
                    (wl - c, wh - c)
                } else {
                    (wl + c, wh + c)
                };
                let narrowed = intersect_ranges(rx, Range::interval(nl, nh));
                if narrowed != rx {
                    if matches!(narrowed, Range::Empty) {
                        return Range::Empty;
                    }
                    vals.insert(x, narrowed);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        vals.get(&target).copied().unwrap_or(target_initial)
    }

    fn interval_at(&self, value: Value, block: BlockId, g: &[Range]) -> Range {
        let base = g
            .get(value.0 as usize)
            .copied()
            .unwrap_or(Range::Bottom);
        let constraints = self
            .block_constraints
            .get(block.0 as usize)
            .map_or(&[][..], Vec::as_slice);
        if constraints.is_empty() || matches!(base, Range::Bottom | Range::Empty) {
            return base;
        }
        self.narrow_propagate(value, base, constraints, |w| {
            g.get(w.0 as usize).copied().unwrap_or(Range::Bottom)
        })
    }

    fn narrow_arg_on_edge(
        &self,
        arg: Value,
        base: Range,
        constraint: Constraint,
        source: BlockId,
        g: &[Range],
    ) -> Range {
        if !matches!(base, Range::Interval(..)) {
            return base;
        }
        self.narrow_propagate(arg, base, &[constraint], |w| {
            self.interval_at(w, source, g)
        })
    }

    fn param_join(&self, block_idx: usize, param_idx: usize, g: &[Range]) -> Range {
        let mut acc = Range::Bottom;
        let mut any_feasible = false;
        let Some(edge_list) = self.incoming_edges.get(block_idx) else {
            return Range::Empty;
        };
        for &ei in edge_list {
            let edge = &self.edges[ei];
            if !self
                .reachable
                .get(edge.source.0 as usize)
                .copied()
                .unwrap_or(false)
            {
                continue;
            }
            let Some(&arg) = edge.args.get(param_idx) else {
                continue;
            };
            let base = self.interval_at(arg, edge.source, g);
            let iv = if let Some(constraint) = edge.constraint {
                self.narrow_arg_on_edge(arg, base, constraint, edge.source, g)
            } else {
                base
            };
            match iv {
                Range::Empty => {}
                Range::Bottom => any_feasible = true,
                Range::Interval(..) => {
                    any_feasible = true;
                    acc = union_ranges(acc, iv);
                }
            }
        }
        if any_feasible { acc } else { Range::Empty }
    }

    fn inst_range(&self, kind: &InstKind, ty: Ty, block: BlockId, g: &[Range]) -> Range {
        match kind {
            InstKind::Iconst(n) => Range::Interval(*n as i64, *n as i64),
            InstKind::Copy(a) => self.interval_at(*a, block, g),
            InstKind::Binary(op, a, b) => eval_binary(
                *op,
                self.interval_at(*a, block, g),
                self.interval_at(*b, block, g),
                a == b,
            ),
            InstKind::Neg(a) => eval_neg(self.interval_at(*a, block, g)),
            InstKind::Cmp(..) | InstKind::Not(..) => Range::bool_range(),
            InstKind::Call(..)
            | InstKind::ScoreLoad { .. }
            | InstKind::ArrayLoad { .. }
            | InstKind::RawTest(..) => {
                if ty == Ty::Bool {
                    Range::bool_range()
                } else {
                    Range::TOP
                }
            }
            InstKind::ScoreStore { .. } | InstKind::ArrayStore { .. } | InstKind::RawCmd(..) => {
                if ty == Ty::Bool {
                    Range::bool_range()
                } else {
                    Range::TOP
                }
            }
        }
    }

    fn widen(&self, old: Range, new: Range) -> Range {
        let (Range::Interval(olo, ohi), Range::Interval(nlo, nhi)) = (old, new) else {
            return new;
        };
        let lo = if nlo < olo {
            let idx = self.thresholds.partition_point(|&t| t <= nlo);
            if idx == 0 { I32_MIN } else { self.thresholds[idx - 1] }
        } else {
            nlo
        };
        let hi = if nhi > ohi {
            let idx = self.thresholds.partition_point(|&t| t < nhi);
            if idx >= self.thresholds.len() {
                I32_MAX
            } else {
                self.thresholds[idx]
            }
        } else {
            nhi
        };
        Range::Interval(lo, hi)
    }
}

fn analyze(a: &Analyzer<'_>) -> Vec<Range> {
    let f = a.f;
    let n = f.value_types.len();
    let mut g = vec![Range::Bottom; n];
    if let Some(entry) = f.blocks.first() {
        for &p in &entry.params {
            let idx = p.0 as usize;
            if idx < n {
                g[idx] = if f.value_types[idx] == Ty::Bool {
                    Range::bool_range()
                } else {
                    Range::TOP
                };
            }
        }
    }
    let mut changes = vec![0usize; n];
    let mut changed = true;
    while changed {
        changed = false;
        for &b in &a.rpo {
            let bi = b.0 as usize;
            let Some(block) = f.blocks.get(bi) else {
                continue;
            };
            if bi != 0 {
                for (pi, &p) in block.params.iter().enumerate() {
                    let p_idx = p.0 as usize;
                    if p_idx >= n {
                        continue;
                    }
                    let old = g[p_idx];
                    let computed = a.param_join(bi, pi, &g);
                    let union = union_ranges(old, computed);
                    if union != old {
                        changes[p_idx] += 1;
                        let mut next = union;
                        if changes[p_idx] > 3
                            && matches!(old, Range::Interval(..))
                            && matches!(union, Range::Interval(..))
                        {
                            next = a.widen(old, union);
                        }
                        if next != old {
                            g[p_idx] = next;
                            changed = true;
                        }
                    }
                }
            }
            for inst in &block.insts {
                let Some(r) = inst.result else {
                    continue;
                };
                let r_idx = r.0 as usize;
                if r_idx >= n {
                    continue;
                }
                let old = g[r_idx];
                let computed = a.inst_range(&inst.kind, f.value_types[r_idx], b, &g);
                let next = union_ranges(old, computed);
                if next != old {
                    g[r_idx] = next;
                    changed = true;
                }
            }
        }
    }
    for _ in 0..2 {
        for &b in &a.rpo {
            let bi = b.0 as usize;
            let Some(block) = f.blocks.get(bi) else {
                continue;
            };
            if bi != 0 {
                for (pi, &p) in block.params.iter().enumerate() {
                    let p_idx = p.0 as usize;
                    if p_idx >= n {
                        continue;
                    }
                    let old = g[p_idx];
                    let computed = a.param_join(bi, pi, &g);
                    let next = intersect_ranges(old, computed);
                    if next != old {
                        g[p_idx] = next;
                    }
                }
            }
            for inst in &block.insts {
                let Some(r) = inst.result else {
                    continue;
                };
                let r_idx = r.0 as usize;
                if r_idx >= n {
                    continue;
                }
                let old = g[r_idx];
                let computed = a.inst_range(&inst.kind, f.value_types[r_idx], b, &g);
                let next = intersect_ranges(old, computed);
                if next != old {
                    g[r_idx] = next;
                }
            }
        }
    }
    g
}

fn proven_marks(f: &Function, arrays: &[ArrayInfo]) -> Vec<(usize, usize)> {
    if f.blocks.is_empty() {
        return Vec::new();
    }
    let analyzer = Analyzer::new(f);
    let g = analyze(&analyzer);
    let mut marks = Vec::new();
    for &b in &analyzer.rpo {
        let bi = b.0 as usize;
        let Some(block) = f.blocks.get(bi) else {
            continue;
        };
        for (ii, inst) in block.insts.iter().enumerate() {
            let (index, array, already) = match &inst.kind {
                InstKind::ArrayLoad {
                    index,
                    array,
                    in_bounds,
                } => (*index, *array, *in_bounds),
                InstKind::ArrayStore {
                    index,
                    array,
                    in_bounds,
                    ..
                } => (*index, *array, *in_bounds),
                _ => continue,
            };
            if already {
                continue;
            }
            let Some(info) = arrays.get(array.0 as usize) else {
                continue;
            };
            let len = info.len as i64;
            if let Range::Interval(lo, hi) = analyzer.interval_at(index, b, &g)
                && lo >= 0
                && hi < len
            {
                marks.push((bi, ii));
            }
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use scorch_ir::InstKind;

    use crate::test_support::compile;
    use crate::{OptLevel, optimize};

    use super::*;

    fn flags_for(src: &str, name: &str) -> Vec<bool> {
        let mut m = compile(src);
        optimize(&mut m, OptLevel::O2);
        let func = m
            .funcs
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no function `{name}`"));
        let mut flags = Vec::new();
        for block in &func.blocks {
            for inst in &block.insts {
                match &inst.kind {
                    InstKind::ArrayLoad { in_bounds, .. }
                    | InstKind::ArrayStore { in_bounds, .. } => flags.push(*in_bounds),
                    _ => {}
                }
            }
        }
        flags
    }

    fn assert_in_bounds(src: &str, name: &str) {
        let flags = flags_for(src, name);
        assert!(!flags.is_empty(), "no array accesses in `{name}`");
        assert!(flags.iter().all(|&flag| flag), "flags: {flags:?}");
    }

    fn assert_not_in_bounds(src: &str, name: &str) {
        let flags = flags_for(src, name);
        assert!(!flags.is_empty(), "no array accesses in `{name}`");
        assert!(flags.iter().all(|&flag| !flag), "flags: {flags:?}");
    }

    #[test]
    fn range_for_loop_in_bounds() {
        assert_in_bounds(
            r##"
var a: [int; 20];
export fn f() {
    for i in 0..20 {
        a[i] = 0;
    }
}
"##,
            "f",
        );
    }

    #[test]
    fn range_sieve_in_bounds() {
        assert_in_bounds(
            r##"
const N: int = 100;
var a: [bool; N];
export fn f() {
    for i in 2..N {
        var j = i * i;
        while j < N {
            a[j] = true;
            j += i;
        }
    }
}
"##,
            "f",
        );
    }

    #[test]
    fn range_countdown_indices_in_bounds() {
        assert_in_bounds(
            r##"
const N: int = 32;
var a: [int; N];
export fn f() {
    for i in 1..N {
        var j = i;
        while j > 0 {
            a[j - 1] = 1;
            a[j] = 2;
            j -= 1;
        }
    }
}
"##,
            "f",
        );
    }

    #[test]
    fn range_modulo_in_bounds() {
        assert_in_bounds(
            r##"
const N: int = 32;
var a: [int; N];
export fn f() {
    let x = score("#x", "o");
    a[x % N] = 1;
}
"##,
            "f",
        );
    }

    #[test]
    fn range_guarded_in_bounds() {
        assert_in_bounds(
            r##"
const N: int = 32;
var a: [int; N];
export fn f() {
    let x = score("#x", "o");
    if x >= 0 && x < N {
        a[x] = 1;
    }
}
"##,
            "f",
        );
    }

    #[test]
    fn range_counting_down_loop_in_bounds() {
        assert_in_bounds(
            r##"
const N: int = 32;
var a: [int; N];
export fn f() {
    var i = N - 1;
    while i >= 0 {
        a[i] = 1;
        i -= 1;
    }
}
"##,
            "f",
        );
    }

    #[test]
    fn range_offset_not_in_bounds() {
        assert_not_in_bounds(
            r##"
var a: [int; 20];
export fn f() {
    for i in 0..20 {
        a[i + 1] = 0;
    }
}
"##,
            "f",
        );
    }

    #[test]
    fn range_param_not_in_bounds() {
        assert_not_in_bounds(
            r##"
var a: [int; 20];
export fn f(x: int) {
    a[x] = 0;
}
"##,
            "f",
        );
    }

    #[test]
    fn range_unknown_upper_not_in_bounds() {
        assert_not_in_bounds(
            r##"
var a: [int; 20];
export fn f() {
    let n = score("#n", "o");
    for i in 0..n {
        a[i] = 0;
    }
}
"##,
            "f",
        );
    }

    #[test]
    fn range_square_modulo_vs_plain() {
        let src = r##"
var a: [int; 20];
export fn modded() {
    let x = score("#x", "o");
    a[x * x % 20] = 1;
}
export fn plain() {
    let x = score("#x", "o");
    a[x * x] = 1;
}
"##;
        assert_eq!(flags_for(src, "modded"), vec![true]);
        assert_eq!(flags_for(src, "plain"), vec![false]);
    }

    #[test]
    fn range_unknown_lower_not_in_bounds() {
        assert_not_in_bounds(
            r##"
var a: [int; 20];
export fn f() {
    var j = score("#j", "o");
    while j < 20 {
        a[j] = 1;
        j += 1;
    }
}
"##,
            "f",
        );
    }

    #[test]
    fn range_upper_guard_only_not_in_bounds() {
        assert_not_in_bounds(
            r##"
var a: [int; 20];
export fn f() {
    let x = score("#x", "o");
    if x < 20 {
        a[x] = 1;
    }
}
"##,
            "f",
        );
    }

    fn arith_op(op: BinOp) -> scorch_sema::arith::ArithOp {
        use scorch_ir::BinOp::*;
        use scorch_sema::arith::ArithOp;
        match op {
            Add => ArithOp::Add,
            Sub => ArithOp::Sub,
            Mul => ArithOp::Mul,
            Div => ArithOp::Div,
            Rem => ArithOp::Rem,
            Min => ArithOp::Min,
            Max => ArithOp::Max,
        }
    }

    fn check_transfer(intervals: &[(i64, i64)]) {
        use scorch_ir::BinOp::*;
        let ops = [Add, Sub, Mul, Div, Rem, Min, Max];
        for &(al, ah) in intervals {
            let ra = Range::Interval(al, ah);
            let neg = eval_neg(ra);
            for x in al as i32..=ah as i32 {
                let expected = x.wrapping_neg();
                assert!(
                    neg.contains(expected),
                    "neg {x} -> {expected} not in {neg:?}"
                );
            }
            for &(bl, bh) in intervals {
                let rb = Range::Interval(bl, bh);
                for op in ops {
                    let got = eval_binary(op, ra, rb, false);
                    assert!(
                        !matches!(got, Range::Bottom | Range::Empty),
                        "op {op:?} [{al},{ah}] x [{bl},{bh}] gave {got:?}"
                    );
                    for x in al as i32..=ah as i32 {
                        for y in bl as i32..=bh as i32 {
                            let expected = scorch_sema::arith::apply(arith_op(op), x, y);
                            assert!(
                                got.contains(expected),
                                "op {op:?} [{al},{ah}] x [{bl},{bh}] at {x},{y} -> {expected} not in {got:?}"
                            );
                        }
                    }
                }
                if al == bl && ah == bh {
                    let got = eval_binary(Mul, ra, rb, true);
                    assert!(
                        !matches!(got, Range::Bottom | Range::Empty),
                        "same mul [{al},{ah}] gave {got:?}"
                    );
                    for x in al as i32..=ah as i32 {
                        let expected = x.wrapping_mul(x);
                        assert!(
                            got.contains(expected),
                            "same mul {x} -> {expected} not in {got:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn range_transfer_sound_small_intervals() {
        let mut intervals = Vec::new();
        for lo in -3i64..=3 {
            for hi in lo..=3 {
                intervals.push((lo, hi));
            }
        }
        check_transfer(&intervals);
    }

    #[test]
    fn range_transfer_sound_boundaries() {
        let intervals = [
            (I32_MIN, I32_MIN),
            (I32_MIN, I32_MIN + 2),
            (-2, 2),
            (-1, 1),
            (0, 0),
            (3, 3),
            (I32_MAX - 2, I32_MAX),
            (I32_MAX, I32_MAX),
        ];
        check_transfer(&intervals);
    }
}
