use std::collections::{BTreeMap, BTreeSet};

use scorch_ir::ir::{BinOp, BlockId, Function, InstKind, RawPart, Terminator, Value};

use crate::fuse::Fusion;
use crate::liveness::{
    block_calls, inst_uses, reverse_postorder, term_uses, Liveness,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alloc {
    pub reg_of: Vec<Option<u32>>,
    pub count: u32,
}

pub fn fuses_into_branch(f: &Function, b: BlockId, inst_index: usize) -> bool {
    let bi = b.0 as usize;
    let Some(block) = f.blocks.get(bi) else {
        return false;
    };
    let Some(inst) = block.insts.get(inst_index) else {
        return false;
    };
    if inst_index + 1 != block.insts.len() {
        return false;
    }
    if !matches!(
        inst.kind,
        InstKind::Cmp(..) | InstKind::Not(_) | InstKind::RawTest(_)
    ) {
        return false;
    }
    if let InstKind::RawTest(parts) = &inst.kind
        && parts
            .iter()
            .any(|part| matches!(part, RawPart::Val(v) if !is_iconst(f, *v)))
    {
        return false;
    }
    let Some(r) = inst.result else {
        return false;
    };
    let Terminator::Branch { cond, .. } = &block.term else {
        return false;
    };
    if *cond != r {
        return false;
    }
    let mut uses = 0usize;
    for blk in &f.blocks {
        for ins in &blk.insts {
            for u in inst_uses(&ins.kind) {
                if u == r {
                    uses += 1;
                }
            }
        }
        for u in term_uses(&blk.term) {
            if u == r {
                uses += 1;
            }
        }
    }
    uses == 1
}

fn is_iconst(f: &Function, v: Value) -> bool {
    f.blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.result == Some(v) && matches!(inst.kind, InstKind::Iconst(_)))
}

fn is_commutative(op: BinOp) -> bool {
    matches!(op, BinOp::Add | BinOp::Mul | BinOp::Min | BinOp::Max)
}

pub fn is_immediate_only(f: &Function, v: Value) -> bool {
    if !is_iconst(f, v) {
        return false;
    }
    for (bi, block) in f.blocks.iter().enumerate() {
        for (ii, inst) in block.insts.iter().enumerate() {
            let ok = match &inst.kind {
                InstKind::Binary(op, a, b) => {
                    *a != v || (is_commutative(*op) && !is_iconst(f, *b))
                }
                InstKind::Cmp(_, a, b) => {
                    let uses_v = *a == v || *b == v;
                    if !uses_v {
                        true
                    } else if !fuses_into_branch(f, BlockId(bi as u32), ii) {
                        false
                    } else {
                        !(*a == v && is_iconst(f, *b)
                            || *b == v && is_iconst(f, *a))
                    }
                }
                InstKind::Neg(a) | InstKind::Not(a) | InstKind::Copy(a) => *a != v,
                InstKind::Call(_, args) => !args.contains(&v),
                // isel stores a constant with `scoreboard players set`.
                InstKind::ScoreStore { .. } => true,
                InstKind::ArrayLoad { .. } | InstKind::ArrayStore { .. } => true,
                // Constants interpolated into raw text are spliced as text.
                InstKind::RawCmd(_) | InstKind::RawTest(_) => true,
                InstKind::Iconst(_) | InstKind::ScoreLoad { .. } => true,
            };
            if !ok {
                return false;
            }
        }
    }
    for block in &f.blocks {
        match &block.term {
            Terminator::Jump(call) => {
                if call.args.contains(&v) {
                    return false;
                }
            }
            Terminator::Branch { cond, then, els } => {
                if *cond == v || then.args.contains(&v) || els.args.contains(&v) {
                    return false;
                }
            }
            Terminator::Return(Some(x)) => {
                if *x == v {
                    return false;
                }
            }
            Terminator::Return(None) | Terminator::Unreachable => {}
        }
    }
    true
}

struct UnionFind {
    parent: Vec<usize>,
    members: Vec<Vec<usize>>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        UnionFind {
            parent: (0..n).collect(),
            members: (0..n).map(|i| vec![i]).collect(),
        }
    }

    fn find(&mut self, x: usize) -> usize {
        if self.parent[x] != x {
            let root = self.find(self.parent[x]);
            self.parent[x] = root;
        }
        self.parent[x]
    }

    fn union_roots(&mut self, a: usize, b: usize) {
        let (ra, rb) = if a < b { (a, b) } else { (b, a) };
        self.parent[rb] = ra;
        let moved = std::mem::take(&mut self.members[rb]);
        self.members[ra].extend(moved);
    }
}

fn add_interference(graph: &mut [BTreeSet<usize>], candidate: &[bool], a: Value, b: Value) {
    let (x, y) = (a.0 as usize, b.0 as usize);
    if x == y || x >= graph.len() || y >= graph.len() {
        return;
    }
    if candidate[x] && candidate[y] {
        graph[x].insert(y);
        graph[y].insert(x);
    }
}

fn try_merge(uf: &mut UnionFind, interferes: &[BTreeSet<usize>], a: usize, b: usize) {
    let ra = uf.find(a);
    let rb = uf.find(b);
    if ra == rb {
        return;
    }
    let conflict = uf.members[ra]
        .iter()
        .any(|&x| uf.members[rb].iter().any(|&y| interferes[x].contains(&y)));
    if !conflict {
        uf.union_roots(rb, ra);
    }
}

pub fn allocate(f: &Function, live: &Liveness, fusion: &Fusion) -> Alloc {
    let nvals = f.value_types.len();
    let rpo = reverse_postorder(f);
    let mut live_block = vec![false; f.blocks.len()];
    for bid in &rpo {
        live_block[bid.0 as usize] = true;
    }
    let mut defined = vec![false; nvals];
    let mut fused = vec![false; nvals];
    for (bi, block) in f.blocks.iter().enumerate() {
        if !live_block.get(bi).copied().unwrap_or(false) {
            continue;
        }
        for p in &block.params {
            if let Some(slot) = defined.get_mut(p.0 as usize) {
                *slot = true;
            }
        }
        for (ii, inst) in block.insts.iter().enumerate() {
            if let Some(r) = inst.result {
                if let Some(slot) = defined.get_mut(r.0 as usize) {
                    *slot = true;
                }
                if fuses_into_branch(f, BlockId(bi as u32), ii)
                    && let Some(slot) = fused.get_mut(r.0 as usize)
                {
                    *slot = true;
                }
            }
        }
    }
    let mut candidate = vec![false; nvals];
    for (v, slot) in candidate.iter_mut().enumerate() {
        let value = Value(v as u32);
        *slot = defined[v]
            && !fused[v]
            && fusion.has_register(value)
            && !is_immediate_only(f, value);
    }
    let mut interferes: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); nvals];
    for (bi, block) in f.blocks.iter().enumerate() {
        let bid = BlockId(bi as u32);
        for (ii, inst) in block.insts.iter().enumerate() {
            let Some(r) = inst.result else {
                continue;
            };
            for v in live.live_after(bid, ii) {
                if v != r {
                    add_interference(&mut interferes, &candidate, r, v);
                }
            }
            // `d = x; d op= a[i]` writes d before it reads i.
            if let InstKind::Binary(_, _, b) = &inst.kind
                && let Some(e) = fusion.load(*b)
            {
                add_interference(&mut interferes, &candidate, r, e.index);
            }
            match &inst.kind {
                InstKind::Binary(op, _, b)
                    if !is_commutative(*op) && !is_immediate_only(f, *b) =>
                {
                    add_interference(&mut interferes, &candidate, r, *b);
                }
                InstKind::Neg(a) => {
                    add_interference(&mut interferes, &candidate, r, *a);
                }
                _ => {}
            }
        }
        for (i, &p) in block.params.iter().enumerate() {
            for &q in &block.params[i + 1..] {
                add_interference(&mut interferes, &candidate, p, q);
            }
            for &v in live.live_in(bid) {
                if v != p {
                    add_interference(&mut interferes, &candidate, p, v);
                }
            }
        }
    }

    struct Edge<'a> {
        source: usize,
        call: &'a scorch_ir::ir::BlockCall,
    }
    let mut rpo_pos = vec![usize::MAX; f.blocks.len()];
    for (i, &bid) in rpo.iter().enumerate() {
        rpo_pos[bid.0 as usize] = i;
    }
    let mut edges = Vec::new();
    for (bi, block) in f.blocks.iter().enumerate() {
        if !live_block.get(bi).copied().unwrap_or(false) {
            continue;
        }
        for call in block_calls(&block.term) {
            let t = call.block.0 as usize;
            if t >= f.blocks.len() || !live_block[t] {
                continue;
            }
            edges.push(Edge { source: bi, call });
        }
    }
    edges.sort_by_key(|e| {
        let t = e.call.block.0 as usize;
        let back = rpo_pos[t] <= rpo_pos[e.source];
        (back as u8, rpo_pos[t])
    });

    let mut arg_targets: Vec<Vec<(usize, usize)>> = vec![Vec::new(); nvals];
    for (bi, block) in f.blocks.iter().enumerate() {
        if !live_block.get(bi).copied().unwrap_or(false) {
            continue;
        }
        for call in block_calls(&block.term) {
            let t = call.block.0 as usize;
            if t >= f.blocks.len() || !live_block[t] {
                continue;
            }
            for (i, &a) in call.args.iter().enumerate() {
                let ai = a.0 as usize;
                if ai < nvals {
                    arg_targets[ai].push((t, i));
                }
            }
        }
    }

    let mut uf = UnionFind::new(nvals);
    for e in edges {
        let target = &f.blocks[e.call.block.0 as usize];
        for (&p, &a) in target.params.iter().zip(&e.call.args) {
            let pi = p.0 as usize;
            let ai = a.0 as usize;
            if pi >= nvals || ai >= nvals {
                continue;
            }
            if !candidate[pi] || !candidate[ai] {
                continue;
            }
            try_merge(&mut uf, &interferes, pi, ai);
        }
    }

    for &bid in &rpo {
        let block = &f.blocks[bid.0 as usize];
        for inst in &block.insts {
            let Some(d) = inst.result else {
                continue;
            };
            let InstKind::Binary(op, a, b) = &inst.kind else {
                continue;
            };
            let di = d.0 as usize;
            if di >= nvals || !candidate[di] {
                continue;
            }
            let ai = a.0 as usize;
            if ai < nvals && candidate[ai] {
                try_merge(&mut uf, &interferes, di, ai);
            }
            if is_commutative(*op) {
                let bi = b.0 as usize;
                if bi < nvals && candidate[bi] {
                    try_merge(&mut uf, &interferes, di, bi);
                }
            }
        }
    }

    for &bid in &rpo {
        let block = &f.blocks[bid.0 as usize];
        for inst in &block.insts {
            let Some(d) = inst.result else {
                continue;
            };
            let InstKind::Copy(a) = &inst.kind else {
                continue;
            };
            let di = d.0 as usize;
            let ai = a.0 as usize;
            if di < nvals && ai < nvals && candidate[di] && candidate[ai] {
                try_merge(&mut uf, &interferes, di, ai);
            }
        }
    }

    let mut mins: BTreeMap<usize, usize> = BTreeMap::new();
    for (v, &is_candidate) in candidate.iter().enumerate() {
        if is_candidate {
            let r = uf.find(v);
            mins.entry(r).or_insert(v);
        }
    }
    let mut classes: Vec<(usize, usize)> = mins.into_iter().map(|(r, m)| (m, r)).collect();
    classes.sort_unstable();
    let mut reg_of = vec![None; nvals];
    let mut count = 0u32;
    for (_min, root) in classes {
        let mut used = BTreeSet::new();
        for &m in &uf.members[root] {
            for &n in &interferes[m] {
                if let Some(r) = reg_of[n] {
                    used.insert(r);
                }
            }
        }
        let mut avoid = BTreeSet::new();
        for &m in &uf.members[root] {
            for &(target, arg_index) in &arg_targets[m] {
                for (j, &p) in f.blocks[target].params.iter().enumerate() {
                    if j == arg_index {
                        continue;
                    }
                    if let Some(r) = reg_of.get(p.0 as usize).copied().flatten() {
                        avoid.insert(r);
                    }
                }
            }
        }
        let mut reg = 0u32;
        while used.contains(&reg) || avoid.contains(&reg) {
            reg += 1;
        }
        for &m in &uf.members[root] {
            reg_of[m] = Some(reg);
        }
        count = count.max(reg + 1);
    }
    Alloc { reg_of, count }
}

pub fn check_alloc(
    f: &Function,
    live: &Liveness,
    alloc: &Alloc,
    fusion: &Fusion,
) -> Result<(), String> {
    let reg = |v: Value| -> Option<u32> {
        alloc.reg_of.get(v.0 as usize).copied().flatten()
    };
    let check_point = |values: &BTreeSet<Value>, point: String| -> Result<(), String> {
        let mut seen: BTreeMap<u32, Value> = BTreeMap::new();
        for &v in values {
            let Some(r) = reg(v) else {
                continue;
            };
            if let Some(&prev) = seen.get(&r) {
                if prev != v {
                    return Err(format!(
                        "{}: v{} and v{} share register {r} at {point}",
                        f.name, prev.0, v.0
                    ));
                }
            } else {
                seen.insert(r, v);
            }
        }
        Ok(())
    };
    for (bi, block) in f.blocks.iter().enumerate() {
        let bid = BlockId(bi as u32);
        let mut entry: BTreeSet<Value> = block.params.iter().copied().collect();
        entry.extend(live.live_in(bid).iter().copied());
        check_point(&entry, format!("b{bi} entry"))?;
        for (ii, inst) in block.insts.iter().enumerate() {
            let mut point = live.live_after(bid, ii);
            if let Some(r) = inst.result {
                point.insert(r);
            }
            check_point(&point, format!("b{bi} after inst {ii}"))?;
            if let Some(r) = inst.result {
                if let InstKind::Binary(_, _, b) = &inst.kind
                    && let Some(e) = fusion.load(*b)
                    && reg(r).is_some()
                    && reg(r) == reg(e.index)
                {
                    return Err(format!(
                        "{}: result v{} and element index v{} share register after b{bi} inst {ii}",
                        f.name, r.0, e.index.0
                    ));
                }
                match &inst.kind {
                    InstKind::Binary(op, a, b)
                        if !is_commutative(*op)
                            && *a != *b
                            && fusion.has_register(*b)
                            && !is_immediate_only(f, *b) =>
                    {
                        if reg(r) == reg(*b) {
                            return Err(format!(
                                "{}: result v{} and rhs v{} share register after b{bi} inst {ii}",
                                f.name, r.0, b.0
                            ));
                        }
                    }
                    InstKind::Neg(a) => {
                        if reg(r) == reg(*a) {
                            return Err(format!(
                                "{}: result v{} and operand v{} share register after b{bi} inst {ii}",
                                f.name, r.0, a.0
                            ));
                        }
                    }
                    _ => {}
                }
                if reg(r).is_none()
                    && matches!(
                        &inst.kind,
                        InstKind::Cmp(..) | InstKind::Not(_) | InstKind::RawTest(_)
                    )
                    && !fuses_into_branch(f, bid, ii)
                {
                    return Err(format!(
                        "{}: v{} has no register but does not fuse into branch at b{bi} inst {ii}",
                        f.name, r.0
                    ));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use scorch_ir::ir::{Block, BlockCall, InstKind, Module, Terminator};
    use scorch_opt::OptLevel;
    use scorch_syntax::lexer;
    use scorch_syntax::parser;
    use scorch_syntax::span::SourceMap;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn compile(src: &str) -> Module {
        let mut map = SourceMap::default();
        let file = map.add(PathBuf::from("main.sco"), src.to_string());
        let tokens = lexer::lex(file, src).expect("lex");
        let mut next_id = 0u32;
        let ast = parser::parse_file(file, &tokens, &mut next_id).expect("parse");
        let files = vec![ast];
        let sema = scorch_sema::analyze(&files).expect("sema");
        let module = scorch_ir::build::build_module(&files, &sema);
        assert_eq!(scorch_ir::verify::verify(&module), Ok(()));
        module
    }

    fn compile_o2(src: &str) -> Module {
        let mut m = compile(src);
        scorch_opt::optimize(&mut m, OptLevel::O2);
        m
    }

    fn first(src: &str) -> Function {
        compile(src).funcs.into_iter().next().expect("one function")
    }

    fn find_fn<'a>(m: &'a Module, name: &str) -> &'a Function {
        m.funcs
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no function {name}"))
    }

    fn calls(block: &Block) -> Vec<&BlockCall> {
        match &block.term {
            Terminator::Jump(call) => vec![call],
            Terminator::Branch { then, els, .. } => vec![then, els],
            Terminator::Return(_) | Terminator::Unreachable => Vec::new(),
        }
    }

    fn loop_header(f: &Function) -> BlockId {
        let mut seen = vec![false; f.blocks.len()];
        let mut post = Vec::new();
        fn dfs(f: &Function, b: usize, seen: &mut [bool], post: &mut Vec<usize>) {
            seen[b] = true;
            for call in calls(&f.blocks[b]) {
                let t = call.block.0 as usize;
                if !seen[t] {
                    dfs(f, t, seen, post);
                }
            }
            post.push(b);
        }
        dfs(f, 0, &mut seen, &mut post);
        let rpo: Vec<usize> = post.into_iter().rev().collect();
        let mut pos = vec![usize::MAX; f.blocks.len()];
        for (i, &b) in rpo.iter().enumerate() {
            pos[b] = i;
        }
        for (bi, block) in f.blocks.iter().enumerate() {
            for call in calls(block) {
                let t = call.block.0 as usize;
                if pos[t] <= pos[bi] {
                    return call.block;
                }
            }
        }
        panic!("no loop header in {}", f.name);
    }

    fn iconst(f: &Function, n: i32) -> Value {
        f.blocks
            .iter()
            .flat_map(|b| &b.insts)
            .find_map(|inst| match (&inst.kind, inst.result) {
                (InstKind::Iconst(v), Some(r)) if *v == n => Some(r),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no iconst {n} in {}", f.name))
    }

    fn find_inst<F: Fn(&InstKind) -> bool>(f: &Function, pred: F) -> (BlockId, usize) {
        for (bi, block) in f.blocks.iter().enumerate() {
            for (ii, inst) in block.insts.iter().enumerate() {
                if pred(&inst.kind) {
                    return (BlockId(bi as u32), ii);
                }
            }
        }
        panic!("instruction not found in {}", f.name);
    }

    fn compile_o2_with_map(src: &str) -> (Module, SourceMap) {
        let mut map = SourceMap::default();
        let file = map.add(PathBuf::from("main.sco"), src.to_string());
        let tokens = lexer::lex(file, src).expect("lex");
        let mut next_id = 0u32;
        let ast = parser::parse_file(file, &tokens, &mut next_id).expect("parse");
        let files = vec![ast];
        let sema = scorch_sema::analyze(&files).expect("sema");
        let mut module = scorch_ir::build::build_module(&files, &sema);
        assert_eq!(scorch_ir::verify::verify(&module), Ok(()));
        scorch_opt::optimize(&mut module, OptLevel::O2);
        assert_eq!(scorch_ir::verify::verify(&module), Ok(()));
        (module, map)
    }

    fn lower_o2(src: &str) -> (Module, BTreeMap<String, Vec<String>>) {
        let (m, map) = compile_o2_with_map(src);
        let names = crate::names::Names::new("d", &m);
        let (out, _) = crate::opt_lower::lower_module_opt(&m, &names, &map);
        (m, out)
    }

    fn value_defined_by<F: Fn(&InstKind) -> bool>(f: &Function, pred: F) -> Value {
        for block in &f.blocks {
            for inst in &block.insts {
                if pred(&inst.kind) {
                    return inst.result.expect("result");
                }
            }
        }
        panic!("value not found in {}", f.name);
    }

    fn reg_name(m: &Module, f: &Function, reg: Option<u32>) -> String {
        let fid = m
            .funcs
            .iter()
            .position(|g| std::ptr::eq(g, f) || g.name == f.name)
            .expect("function id");
        crate::names::Names::new("d", m).reg(scorch_sema::FuncId(fid as u32), reg.expect("register"))
    }

    #[test]
    fn two_address_reuses_dying_operand() {
        let src = r##"
export fn f() -> int {
    let m = score("#m", "o");
    var b = 2;
    while b < m {
        b = b * b % m;
    }
    return b;
}
"##;
        let (m, out) = lower_o2(src);
        let f = find_fn(&m, "f");
        let live = Liveness::compute(f);
        let alloc = allocate(f, &live, &Fusion::default());
        assert_eq!(check_alloc(f, &live, &alloc, &Fusion::default()), Ok(()));
        let (bi, ii) = find_inst(f, |k| matches!(k, InstKind::Binary(BinOp::Mul, _, _)));
        let inst = &f.blocks[bi.0 as usize].insts[ii];
        let InstKind::Binary(BinOp::Mul, a, b) = &inst.kind else {
            unreachable!()
        };
        let d = inst.result.expect("result");
        assert_eq!(
            alloc.reg_of[d.0 as usize], alloc.reg_of[b.0 as usize],
            "mul result v{} should share rhs v{} register",
            d.0, b.0
        );
        assert_eq!(alloc.reg_of[d.0 as usize], alloc.reg_of[a.0 as usize]);
        let rd = reg_name(&m, f, alloc.reg_of[d.0 as usize]);
        let all: Vec<&String> = out.values().flatten().collect();
        let mul_idx = all
            .iter()
            .position(|l| l.contains(" *="))
            .unwrap_or_else(|| panic!("no mul line: {out:?}"));
        let mul_line = all[mul_idx];
        assert!(
            mul_line.starts_with(&format!("scoreboard players operation {rd} __d *=")),
            "unexpected mul line: {mul_line} in {out:?}"
        );
        let prev = all[..mul_idx]
            .iter()
            .rev()
            .find(|l| !l.trim_start().starts_with('#'));
        if let Some(prev) = prev {
            assert!(
                !(prev.contains("__d = ") && prev.contains(&rd)),
                "copy precedes mul: {out:?}"
            );
        }
    }

    #[test]
    fn commutative_reuses_right_operand() {
        let src = r##"
export fn f() -> int {
    let x = score("#x", "o");
    let q = score("#q", "o");
    let t = x + q;
    score("#t", "o") = t;
    return x;
}
"##;
        let (m, out) = lower_o2(src);
        let f = find_fn(&m, "f");
        let live = Liveness::compute(f);
        let alloc = allocate(f, &live, &Fusion::default());
        assert_eq!(check_alloc(f, &live, &alloc, &Fusion::default()), Ok(()));
        let x = value_defined_by(f, |k| matches!(k, InstKind::ScoreLoad { holder, .. } if holder == "#x"));
        let q = value_defined_by(f, |k| matches!(k, InstKind::ScoreLoad { holder, .. } if holder == "#q"));
        let (bi, ii) = find_inst(f, |k| matches!(k, InstKind::Binary(BinOp::Add, _, _)));
        let inst = &f.blocks[bi.0 as usize].insts[ii];
        let InstKind::Binary(BinOp::Add, a, b) = &inst.kind else {
            unreachable!()
        };
        assert_eq!(*a, x);
        assert_eq!(*b, q);
        let t = inst.result.expect("result");
        assert_eq!(alloc.reg_of[t.0 as usize], alloc.reg_of[q.0 as usize]);
        assert_ne!(alloc.reg_of[t.0 as usize], alloc.reg_of[x.0 as usize]);
        let rt = reg_name(&m, f, alloc.reg_of[t.0 as usize]);
        let rq = reg_name(&m, f, alloc.reg_of[q.0 as usize]);
        let rx = reg_name(&m, f, alloc.reg_of[x.0 as usize]);
        let all: Vec<&String> = out.values().flatten().collect();
        assert!(
            all.iter().any(|l| **l == format!("scoreboard players operation {rq} __d += {rx} __d")),
            "expected add using rhs register, got {out:?}"
        );
        assert!(
            !all.iter().any(|l| **l == format!("scoreboard players operation {rt} __d = {rx} __d")),
            "unexpected copy before add: {out:?}"
        );
    }

    #[test]
    fn non_commutative_never_shares_rhs() {
        let src = r##"
export fn f() -> int {
    let x = score("#x", "o");
    let q = score("#q", "o");
    let d = x - q;
    score("#t", "o") = d;
    return x;
}
"##;
        let (m, _out) = lower_o2(src);
        let f = find_fn(&m, "f");
        let live = Liveness::compute(f);
        let alloc = allocate(f, &live, &Fusion::default());
        assert_eq!(check_alloc(f, &live, &alloc, &Fusion::default()), Ok(()));
        let q = value_defined_by(f, |k| matches!(k, InstKind::ScoreLoad { holder, .. } if holder == "#q"));
        let (bi, ii) = find_inst(f, |k| matches!(k, InstKind::Binary(BinOp::Sub, _, _)));
        let inst = &f.blocks[bi.0 as usize].insts[ii];
        let InstKind::Binary(BinOp::Sub, _a, b) = &inst.kind else {
            unreachable!()
        };
        assert_eq!(*b, q);
        let d = inst.result.expect("result");
        assert_ne!(
            alloc.reg_of[d.0 as usize], alloc.reg_of[q.0 as usize],
            "sub result must not share dying rhs register"
        );
    }

    #[test]
    fn no_copy_cycle_isqrt_loop() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("bench")
            .join("isqrt")
            .join("main.sco");
        let text = fs::read_to_string(&path).expect("read isqrt");
        let (_m, out) = lower_o2(&text);
        for (name, lines) in &out {
            assert!(
                !lines.iter().any(|l| l.contains("$f0.t")),
                "copy temp in {name}: {lines:?}"
            );
        }
    }

    #[test]
    fn alloc_sum_squares_o2() {
        let m = compile_o2(
            r#"
fn sum_squares(n: int) -> int {
    var total = 0;
    for i in 0..n { total += i * i; }
    return total;
}
"#,
        );
        let f = find_fn(&m, "sum_squares");
        let live = Liveness::compute(f);
        let alloc = allocate(f, &live, &Fusion::default());
        assert_eq!(check_alloc(f, &live, &alloc, &Fusion::default()), Ok(()));
        let mut differing = 0usize;
        for block in &f.blocks {
            for call in calls(block) {
                let target = &f.blocks[call.block.0 as usize];
                for (arg, param) in call.args.iter().zip(&target.params) {
                    if alloc.reg_of[arg.0 as usize] != alloc.reg_of[param.0 as usize] {
                        differing += 1;
                    }
                }
            }
        }
        assert!(differing <= 1, "{differing} edge copies remain");
    }

    #[test]
    fn alloc_swap_loop() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("scorch-cli")
            .join("tests")
            .join("programs")
            .join("swap_loop.sco");
        let text = fs::read_to_string(&path).expect("read swap_loop");
        let m = compile_o2(&text);
        let f = find_fn(&m, "swap");
        let live = Liveness::compute(f);
        let alloc = allocate(f, &live, &Fusion::default());
        assert_eq!(check_alloc(f, &live, &alloc, &Fusion::default()), Ok(()));
        let header = loop_header(f);
        let params = &f.blocks[header.0 as usize].params;
        assert!(params.len() >= 2);
        let mut regs = Vec::new();
        for p in params {
            let reg = alloc.reg_of[p.0 as usize];
            assert!(reg.is_some(), "header param v{} got no register", p.0);
            regs.push(reg);
        }
        for i in 0..regs.len() {
            for j in i + 1..regs.len() {
                assert_ne!(regs[i], regs[j]);
            }
        }
    }

    #[test]
    fn alloc_fib_iterative() {
        let m = compile_o2(
            r#"
fn fib(n: int) -> int {
    var a = 0;
    var b = 1;
    var i = 0;
    while i < n {
        let t = a + b;
        a = b;
        b = t;
        i += 1;
    }
    return a;
}
"#,
        );
        let f = find_fn(&m, "fib");
        let live = Liveness::compute(f);
        let alloc = allocate(f, &live, &Fusion::default());
        assert_eq!(check_alloc(f, &live, &alloc, &Fusion::default()), Ok(()));
        let header = loop_header(f);
        let params = &f.blocks[header.0 as usize].params;
        assert!(!params.is_empty());
        let mut seen = std::collections::BTreeSet::new();
        for p in params {
            let reg = alloc.reg_of[p.0 as usize].expect("header param register");
            assert!(seen.insert(reg), "duplicate header register {reg}");
        }
    }

    #[test]
    fn alloc_all_e2e_programs() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("scorch-cli")
            .join("tests")
            .join("programs");
        let mut files: Vec<PathBuf> = fs::read_dir(&dir)
            .expect("read programs dir")
            .map(|entry| entry.expect("dir entry").path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("sco"))
            .collect();
        files.sort();
        assert!(!files.is_empty());
        for file in files {
            let text = fs::read_to_string(&file).expect("read program");
            if text
                .lines()
                .any(|line| line.trim_start().starts_with("// error:"))
            {
                continue;
            }
            let m = compile_o2(&text);
            for f in &m.funcs {
                let live = Liveness::compute(f);
                let alloc = allocate(f, &live, &Fusion::default());
                assert_eq!(
                    check_alloc(f, &live, &alloc, &Fusion::default()),
                    Ok(()),
                    "{}: function {}",
                    file.display(),
                    f.name
                );
            }
        }
    }

    #[test]
    fn immediate_only_cases() {
        let f = first("fn f(x: int) -> int { return x - 7; }");
        assert!(is_immediate_only(&f, iconst(&f, 7)));
        let f = first("fn f(x: int) -> int { return x / 7; }");
        assert!(is_immediate_only(&f, iconst(&f, 7)));
        let f = first("fn f(x: int) -> int { return 7 + x; }");
        assert!(is_immediate_only(&f, iconst(&f, 7)));
        let f = first("fn f(x: int) -> int { return 7 * x; }");
        assert!(is_immediate_only(&f, iconst(&f, 7)));
        let f = first("fn f(x: int) -> int { return min(7, x); }");
        assert!(is_immediate_only(&f, iconst(&f, 7)));
        let f = first("fn f(x: int) -> int { return 7 - x; }");
        assert!(!is_immediate_only(&f, iconst(&f, 7)));
        let f = first("fn f(x: int) -> int { return 7 / x; }");
        assert!(!is_immediate_only(&f, iconst(&f, 7)));
        let f = first(
            "fn f(x: int) -> int { if x < 7 { return 1; } return 0; }",
        );
        assert!(is_immediate_only(&f, iconst(&f, 7)));
        let f = first("fn f(x: int) -> bool { return x < 7; }");
        assert!(!is_immediate_only(&f, iconst(&f, 7)));
        let f = first("fn f() -> int { if 3 < 4 { return 5; } return 6; }");
        assert!(!is_immediate_only(&f, iconst(&f, 3)));
        assert!(!is_immediate_only(&f, iconst(&f, 4)));
        let f = first("fn f() -> int { return 9; }");
        assert!(!is_immediate_only(&f, iconst(&f, 9)));
        let f = first("fn f() -> int { let x = 5; return -x; }");
        assert!(!is_immediate_only(&f, iconst(&f, 5)));
        let f = first(r##"fn f() { score("#a", "o") = 8; }"##);
        // A constant store is emitted as `scoreboard players set`.
        assert!(is_immediate_only(&f, iconst(&f, 8)));
        let m = compile("fn g(x: int) -> int { return x; } fn f() -> int { return g(6); }");
        let f = find_fn(&m, "f");
        assert!(!is_immediate_only(f, iconst(f, 6)));
        let f = first("fn f(x: int) -> int { return x; }");
        assert!(!is_immediate_only(&f, f.blocks[0].params[0]));
        let f = first(r##"fn f(x: int) -> int { let c = 3; score("#a", "o") = c; return x + c; }"##);
        assert!(is_immediate_only(&f, iconst(&f, 3)));
        let f = first(r##"fn f() -> int { let c = 3; score("#a", "o") = c; return c; }"##);
        assert!(!is_immediate_only(&f, iconst(&f, 3)));
        let f = first(r##"fn f(x: int) -> int { let c = 7; run "say {c}"; return x; }"##);
        assert!(is_immediate_only(&f, iconst(&f, 7)));
        let f = first(
            r##"fn f(x: int) -> int { let c = 7; if test("score #k o matches {c}") { return 1; } return x; }"##,
        );
        assert!(is_immediate_only(&f, iconst(&f, 7)));
        let f = first(r##"fn f(a: int) { run "say {a}"; }"##);
        let live = Liveness::compute(&f);
        let alloc = allocate(&f, &live, &Fusion::default());
        assert!(
            alloc.reg_of[f.blocks[0].params[0].0 as usize].is_some(),
            "non-constant interpolated value needs a register"
        );
    }

    #[test]
    fn fuses_into_branch_cases() {
        let f = first("fn f(a: int, b: int) -> int { if a < b { return 1; } return 0; }");
        let (b, i) = find_inst(&f, |k| matches!(k, InstKind::Cmp(..)));
        assert!(fuses_into_branch(&f, b, i));
        let f = first("fn f(a: bool) -> int { if !a { return 1; } return 0; }");
        let (b, i) = find_inst(&f, |k| matches!(k, InstKind::Not(_)));
        assert!(fuses_into_branch(&f, b, i));
        let f = first(r#"fn f() -> int { if test("entity @s") { return 1; } return 0; }"#);
        let (b, i) = find_inst(&f, |k| matches!(k, InstKind::RawTest(_)));
        assert!(fuses_into_branch(&f, b, i));
        let f = first(
            r#"fn f(n: int) -> int { if test("score #k o matches {n}") { return 1; } return 0; }"#,
        );
        let (b, i) = find_inst(&f, |k| matches!(k, InstKind::RawTest(_)));
        assert!(!fuses_into_branch(&f, b, i));
        let f = first(
            r#"const C: int = 3; fn f() -> int { if test("score #k o matches {C}") { return 1; } return 0; }"#,
        );
        let (b, i) = find_inst(&f, |k| matches!(k, InstKind::RawTest(_)));
        assert!(fuses_into_branch(&f, b, i));
        let f = first("fn f(a: int, b: int) -> bool { return a < b; }");
        let (b, i) = find_inst(&f, |k| matches!(k, InstKind::Cmp(..)));
        assert!(!fuses_into_branch(&f, b, i));
        let f = first(
            "fn f(a: int, b: int) -> int { let c = a < b; if c { return 1; } if c { return 2; } return 0; }",
        );
        let (b, i) = find_inst(&f, |k| matches!(k, InstKind::Cmp(..)));
        assert!(!fuses_into_branch(&f, b, i));
        assert!(!fuses_into_branch(&f, b, usize::MAX));
    }

    #[test]
    fn no_fusion_when_not_last() {
        let f = first(
            r##"fn f(a: int, b: int) -> int {
                let c = a < b;
                let s = score("#a", "o");
                if c { return s; }
                return 0;
            }"##,
        );
        let (b, i) = find_inst(&f, |k| matches!(k, InstKind::Cmp(..)));
        let block = &f.blocks[b.0 as usize];
        assert!(i + 1 < block.insts.len(), "expected instructions after cmp");
        assert!(!fuses_into_branch(&f, b, i));
    }

    #[test]
    fn binary_two_consts_left_needs_reg() {
        let f = first("fn f() -> int { return 2 + 3; }");
        let c2 = iconst(&f, 2);
        let c3 = iconst(&f, 3);
        assert!(!is_immediate_only(&f, c2));
        assert!(is_immediate_only(&f, c3));
    }

    #[test]
    fn binary_same_const_twice() {
        let f = first("fn f() -> int { let c = 4; return c + c; }");
        let c = iconst(&f, 4);
        assert!(!is_immediate_only(&f, c));
    }

    #[test]
    fn result_does_not_share_with_dying_rhs() {
        let f = first("fn f(b: int, a: int) -> int { return a - b; }");
        let (bi, ii) = find_inst(&f, |k| matches!(k, InstKind::Binary(BinOp::Sub, _, _)));
        let inst = &f.blocks[bi.0 as usize].insts[ii];
        let InstKind::Binary(BinOp::Sub, _a, b) = &inst.kind else {
            unreachable!()
        };
        let r = inst.result.expect("result");
        let live = Liveness::compute(&f);
        let alloc = allocate(&f, &live, &Fusion::default());
        assert_ne!(
            alloc.reg_of[r.0 as usize],
            alloc.reg_of[b.0 as usize]
        );
    }

    #[test]
    fn neg_result_not_shared_with_operand() {
        let f = first("fn f(a: int) -> int { return -a; }");
        let (bi, ii) = find_inst(&f, |k| matches!(k, InstKind::Neg(_)));
        let inst = &f.blocks[bi.0 as usize].insts[ii];
        let InstKind::Neg(a) = &inst.kind else {
            unreachable!()
        };
        let r = inst.result.expect("result");
        let live = Liveness::compute(&f);
        let alloc = allocate(&f, &live, &Fusion::default());
        assert_ne!(
            alloc.reg_of[r.0 as usize],
            alloc.reg_of[a.0 as usize]
        );
    }

    #[test]
    fn check_alloc_rejects_two_address_hazard() {
        let f = first("fn f(a: int, b: int) -> int { return a - b; }");
        let (bi, ii) = find_inst(&f, |k| matches!(k, InstKind::Binary(BinOp::Sub, _, _)));
        let inst = &f.blocks[bi.0 as usize].insts[ii];
        let InstKind::Binary(BinOp::Sub, a, b) = &inst.kind else {
            unreachable!()
        };
        let r = inst.result.expect("result");
        let live = Liveness::compute(&f);
        let mut alloc = Alloc {
            reg_of: vec![None; f.value_types.len()],
            count: 2,
        };
        alloc.reg_of[a.0 as usize] = Some(0);
        alloc.reg_of[b.0 as usize] = Some(1);
        alloc.reg_of[r.0 as usize] = Some(1);
        assert!(check_alloc(&f, &live, &alloc, &Fusion::default()).is_err());

        let f = first("fn f(a: int) -> int { return -a; }");
        let (bi, ii) = find_inst(&f, |k| matches!(k, InstKind::Neg(_)));
        let inst = &f.blocks[bi.0 as usize].insts[ii];
        let InstKind::Neg(a) = &inst.kind else {
            unreachable!()
        };
        let r = inst.result.expect("result");
        let live = Liveness::compute(&f);
        let mut alloc = Alloc {
            reg_of: vec![None; f.value_types.len()],
            count: 1,
        };
        alloc.reg_of[a.0 as usize] = Some(0);
        alloc.reg_of[r.0 as usize] = Some(0);
        assert!(check_alloc(&f, &live, &alloc, &Fusion::default()).is_err());
    }

    #[test]
    fn check_alloc_rejects_unfused_without_register() {
        let f = first(
            r##"fn f(a: int, b: int) -> int {
                let c = a < b;
                let s = score("#a", "o");
                if c { return s; }
                return 0;
            }"##,
        );
        let (bi, ii) = find_inst(&f, |k| matches!(k, InstKind::Cmp(..)));
        let r = f.blocks[bi.0 as usize].insts[ii].result.expect("result");
        let live = Liveness::compute(&f);
        let mut alloc = allocate(&f, &live, &Fusion::default());
        alloc.reg_of[r.0 as usize] = None;
        assert!(check_alloc(&f, &live, &alloc, &Fusion::default()).is_err());
    }
}
