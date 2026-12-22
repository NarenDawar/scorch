use std::collections::BTreeSet;

use scorch_ir::ir::{BlockCall, BlockId, Function, InstKind, Terminator, Value};

#[derive(Debug, Clone, Default)]
pub struct Liveness {
    live_in: Vec<BTreeSet<Value>>,
    live_out: Vec<BTreeSet<Value>>,
    live_after: Vec<Vec<BTreeSet<Value>>>,
}

impl Liveness {
    pub fn compute(f: &Function) -> Liveness {
        let n = f.blocks.len();
        let mut live_in = vec![BTreeSet::new(); n];
        let mut live_out = vec![BTreeSet::new(); n];
        let rpo = reverse_postorder(f);
        loop {
            let mut changed = false;
            for &bid in &rpo {
                let b = bid.0 as usize;
                let block = &f.blocks[b];
                let mut out = BTreeSet::new();
                for call in block_calls(&block.term) {
                    let t = call.block.0 as usize;
                    if t >= n {
                        continue;
                    }
                    for &v in &live_in[t] {
                        if !f.blocks[t].params.contains(&v) {
                            out.insert(v);
                        }
                    }
                }
                let mut cur = out.clone();
                cur.extend(term_uses(&block.term));
                for inst in block.insts.iter().rev() {
                    if let Some(d) = inst.result {
                        cur.remove(&d);
                    }
                    cur.extend(inst_uses(&inst.kind));
                }
                if live_in[b] != cur || live_out[b] != out {
                    live_in[b] = cur;
                    live_out[b] = out;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut live_after = vec![Vec::new(); n];
        for &bid in &rpo {
            let b = bid.0 as usize;
            let block = &f.blocks[b];
            let mut sets = vec![BTreeSet::new(); block.insts.len()];
            let mut cur = live_out[b].clone();
            cur.extend(term_uses(&block.term));
            for i in (0..block.insts.len()).rev() {
                sets[i] = cur.clone();
                if let Some(d) = block.insts[i].result {
                    cur.remove(&d);
                }
                cur.extend(inst_uses(&block.insts[i].kind));
            }
            live_after[b] = sets;
        }
        Liveness {
            live_in,
            live_out,
            live_after,
        }
    }

    pub fn live_in(&self, b: BlockId) -> &BTreeSet<Value> {
        &self.live_in[b.0 as usize]
    }

    pub fn live_out(&self, b: BlockId) -> &BTreeSet<Value> {
        &self.live_out[b.0 as usize]
    }

    pub fn live_after(&self, b: BlockId, inst_index: usize) -> BTreeSet<Value> {
        self.live_after
            .get(b.0 as usize)
            .and_then(|sets| sets.get(inst_index))
            .cloned()
            .unwrap_or_default()
    }
}

pub(crate) fn inst_uses(kind: &InstKind) -> Vec<Value> {
    match kind {
        InstKind::Iconst(_) | InstKind::ScoreLoad { .. } => Vec::new(),
        InstKind::ArrayLoad { index, .. } => vec![*index],
        InstKind::ArrayStore { index, value, .. } => vec![*index, *value],
        InstKind::RawCmd(parts) | InstKind::RawTest(parts) => {
            scorch_ir::ir::RawPart::values(parts).collect()
        }
        InstKind::Binary(_, a, b) | InstKind::Cmp(_, a, b) => vec![*a, *b],
        InstKind::Neg(a) | InstKind::Not(a) | InstKind::Copy(a) => vec![*a],
        InstKind::Call(_, args) => args.clone(),
        InstKind::ScoreStore { value, .. } => vec![*value],
    }
}

pub(crate) fn term_uses(term: &Terminator) -> Vec<Value> {
    match term {
        Terminator::Jump(call) => call.args.clone(),
        Terminator::Branch { cond, then, els } => {
            let mut uses = vec![*cond];
            uses.extend_from_slice(&then.args);
            uses.extend_from_slice(&els.args);
            uses
        }
        Terminator::Return(Some(v)) => vec![*v],
        Terminator::Return(None) | Terminator::Unreachable => Vec::new(),
    }
}

pub(crate) fn block_calls(term: &Terminator) -> Vec<&BlockCall> {
    match term {
        Terminator::Jump(call) => vec![call],
        Terminator::Branch { then, els, .. } => vec![then, els],
        Terminator::Return(_) | Terminator::Unreachable => Vec::new(),
    }
}

pub(crate) fn reverse_postorder(f: &Function) -> Vec<BlockId> {
    let n = f.blocks.len();
    if n == 0 {
        return Vec::new();
    }
    fn dfs(f: &Function, seen: &mut [bool], post: &mut Vec<BlockId>, b: usize) {
        seen[b] = true;
        for call in block_calls(&f.blocks[b].term) {
            let t = call.block.0 as usize;
            if t < seen.len() && !seen[t] {
                dfs(f, seen, post, t);
            }
        }
        post.push(BlockId(b as u32));
    }
    let mut seen = vec![false; n];
    let mut post = Vec::with_capacity(n);
    dfs(f, &mut seen, &mut post, 0);
    post.reverse();
    post
}

#[cfg(test)]
mod tests {
    use super::*;
    use scorch_ir::ir::BlockId;
    use scorch_ir::Module;
    use scorch_syntax::lexer;
    use scorch_syntax::parser;
    use scorch_syntax::span::SourceMap;
    use std::path::PathBuf;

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

    #[test]
    fn liveness_straight_line() {
        let m = compile(
            r#"
fn f(a: int) -> int {
    let b = a + 1;
    let c = b * 2;
    return c;
}
"#,
        );
        let f = &m.funcs[0];
        let live = Liveness::compute(f);
        let b = BlockId(0);
        let block = &f.blocks[0];
        let param = block.params[0];
        let ret = match block.term {
            Terminator::Return(Some(v)) => v,
            _ => panic!("expected return value"),
        };
        let last = block.insts.len() - 1;
        assert!(live.live_in(b).contains(&param));
        assert!(live.live_out(b).is_empty());
        assert!(live.live_after(b, last).contains(&ret));
        assert!(!live.live_after(b, last).contains(&param));
        let first_result = block.insts[0].result.expect("iconst result");
        let after_first = live.live_after(b, 0);
        assert!(after_first.contains(&first_result));
        assert!(after_first.contains(&param));
    }

    #[test]
    fn liveness_loop_carried() {
        let m = compile(
            r#"
fn f(n: int) -> int {
    var i = 0;
    while i < n {
        i += 1;
    }
    return i;
}
"#,
        );
        let f = &m.funcs[0];
        let live = Liveness::compute(f);
        let rpo = reverse_postorder(f);
        let mut pos = vec![usize::MAX; f.blocks.len()];
        for (i, &bid) in rpo.iter().enumerate() {
            pos[bid.0 as usize] = i;
        }
        let header = f
            .blocks
            .iter()
            .enumerate()
            .find_map(|(bi, block)| {
                block_calls(&block.term).into_iter().find_map(|call| {
                    let t = call.block.0 as usize;
                    if pos[t] <= pos[bi] {
                        Some(call.block)
                    } else {
                        None
                    }
                })
            })
            .expect("while loop has a loop header");
        let params = &f.blocks[header.0 as usize].params;
        assert!(!params.is_empty());
        for p in params {
            assert!(live.live_in(header).contains(p));
        }
    }
}
