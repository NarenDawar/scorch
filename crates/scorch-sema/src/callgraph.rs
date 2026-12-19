/// Returns the strongly connected components of `edges` that contain a cycle:
/// components with more than one node, or a single node with a self-loop.
/// Each component is sorted by node index, and the list is ordered by each
/// component's first (smallest) node.
pub fn cyclic_sccs(edges: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let n = edges.len();
    let mut tarjan = Tarjan {
        edges,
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
    let mut out: Vec<Vec<usize>> = tarjan
        .sccs
        .into_iter()
        .filter(|comp| comp.len() > 1 || edges[comp[0]].contains(&comp[0]))
        .collect();
    out.sort_by_key(|comp| comp[0]);
    out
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
