use scorch_sema::FuncId;

use crate::ir::{InstKind, Module};

pub fn scc_ids(m: &Module) -> Vec<Option<usize>> {
    let n = m.funcs.len();
    let mut edges = vec![Vec::new(); n];
    for (fi, f) in m.funcs.iter().enumerate() {
        for block in &f.blocks {
            for inst in &block.insts {
                if let InstKind::Call(callee, _) = &inst.kind {
                    let g = callee.0 as usize;
                    if g < n {
                        edges[fi].push(g);
                    }
                }
            }
        }
    }
    let mut tarjan = Tarjan {
        edges: &edges,
        next_index: 0,
        indices: vec![usize::MAX; n],
        lowlink: vec![0; n],
        on_stack: vec![false; n],
        stack: Vec::new(),
        sccs: Vec::new(),
    };
    for v in 0..n {
        if tarjan.indices[v] == usize::MAX {
            tarjan.strongconnect(v);
        }
    }
    let mut cyclic: Vec<Vec<usize>> = tarjan
        .sccs
        .into_iter()
        .filter(|comp| comp.len() > 1 || edges[comp[0]].contains(&comp[0]))
        .collect();
    cyclic.sort_by_key(|comp| comp[0]);
    let mut ids = vec![None; n];
    for (id, comp) in cyclic.into_iter().enumerate() {
        for v in comp {
            ids[v] = Some(id);
        }
    }
    ids
}

pub fn is_recursive_call(scc: &[Option<usize>], caller: FuncId, callee: FuncId) -> bool {
    match (
        scc.get(caller.0 as usize).copied().flatten(),
        scc.get(callee.0 as usize).copied().flatten(),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

struct Tarjan<'a> {
    edges: &'a [Vec<usize>],
    next_index: usize,
    indices: Vec<usize>,
    lowlink: Vec<usize>,
    on_stack: Vec<bool>,
    stack: Vec<usize>,
    sccs: Vec<Vec<usize>>,
}

impl Tarjan<'_> {
    fn strongconnect(&mut self, v: usize) {
        self.indices[v] = self.next_index;
        self.lowlink[v] = self.next_index;
        self.next_index += 1;
        self.stack.push(v);
        self.on_stack[v] = true;

        let edges = self.edges;
        for &w in &edges[v] {
            if self.indices[w] == usize::MAX {
                self.strongconnect(w);
                self.lowlink[v] = self.lowlink[v].min(self.lowlink[w]);
            } else if self.on_stack[w] {
                self.lowlink[v] = self.lowlink[v].min(self.indices[w]);
            }
        }

        if self.lowlink[v] == self.indices[v] {
            let mut comp = Vec::new();
            loop {
                let w = self.stack.pop().expect("tarjan stack has v");
                self.on_stack[w] = false;
                comp.push(w);
                if w == v {
                    break;
                }
            }
            comp.sort_unstable();
            self.sccs.push(comp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::build_module;
    use scorch_sema::analyze;
    use scorch_syntax::lexer;
    use scorch_syntax::parser;
    use scorch_syntax::span::FileId;

    fn compile(src: &str) -> Module {
        let id = FileId(0);
        let tokens = lexer::lex(id, src).expect("lex");
        let mut next_id = 0u32;
        let file = parser::parse_file(id, &tokens, &mut next_id).expect("parse");
        let files = vec![file];
        let sema = analyze(&files).expect("sema");
        build_module(&files, &sema)
    }

    fn ids_named(m: &Module) -> Vec<Option<usize>> {
        scc_ids(m)
    }

    #[test]
    fn self_loop_is_cyclic() {
        let m = compile("fn f() { f(); } fn g() {}");
        let ids = ids_named(&m);
        assert!(ids[0].is_some());
        assert!(ids[1].is_none());
        assert!(is_recursive_call(&ids, FuncId(0), FuncId(0)));
        assert!(!is_recursive_call(&ids, FuncId(0), FuncId(1)));
    }

    #[test]
    fn two_cycle_shares_id() {
        let m = compile("fn a() { b(); } fn b() { a(); } fn c() {}");
        let ids = ids_named(&m);
        assert!(ids[0].is_some());
        assert_eq!(ids[0], ids[1]);
        assert!(ids[2].is_none());
        assert!(is_recursive_call(&ids, FuncId(0), FuncId(1)));
        assert!(is_recursive_call(&ids, FuncId(1), FuncId(0)));
        assert!(!is_recursive_call(&ids, FuncId(0), FuncId(2)));
    }

    #[test]
    fn acyclic_chain_all_none() {
        let m = compile("fn a() { b(); } fn b() { c(); } fn c() {}");
        assert_eq!(ids_named(&m), vec![None, None, None]);
        assert!(!is_recursive_call(&ids_named(&m), FuncId(0), FuncId(1)));
    }

    #[test]
    fn caller_into_cycle_is_not_in_cycle() {
        let m = compile("fn entry() { a(); } fn a() { b(); } fn b() { a(); }");
        let ids = ids_named(&m);
        assert!(ids[0].is_none());
        assert!(ids[1].is_some());
        assert_eq!(ids[1], ids[2]);
        assert!(!is_recursive_call(&ids, FuncId(0), FuncId(1)));
        assert!(is_recursive_call(&ids, FuncId(1), FuncId(2)));
    }
}
