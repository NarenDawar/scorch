struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_add(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u32) -> u32 {
        (self.next_u64() % u64::from(n)) as u32
    }

    fn chance(&mut self, n: u32) -> bool {
        self.below(n) == 0
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Int,
    Bool,
}

struct Var {
    name: String,
    kind: Kind,
    assignable: bool,
}

#[derive(Clone)]
struct Array {
    name: String,
    kind: Kind,
    len: i32,
}

struct Gen {
    rng: Rng,
    next_local: u32,
    func_params: Vec<usize>,
    callable: Vec<usize>,
    scopes: Vec<Vec<Var>>,
    loop_depth: u32,
    current_ret: bool,
    arrays: Vec<Array>,
    array_depth: u32,
}

const HOLDERS: [&str; 5] = ["#a", "#b", "#c", "#d", "#e"];
const COMPARE: [&str; 6] = ["==", "!=", "<", "<=", ">", ">="];
const ARITH: [&str; 5] = ["+", "-", "*", "/", "%"];
const ASSIGN_OPS: [&str; 6] = ["=", "+=", "-=", "*=", "/=", "%="];
const MAX_ARRAY_DEPTH: u32 = 2;

pub fn generate(seed: u64) -> String {
    let mut rec_rng = Rng::new(seed ^ 0xD1B5_4A32_D192_ED03);
    let with_recursion = rec_rng.chance(4);
    let mut arr_rng = Rng::new(seed ^ 0x7F4A_7C15_A55A_1B2C);
    let with_arrays = arr_rng.chance(2);
    let mut arrays = Vec::new();
    if with_arrays {
        let count = 1 + arr_rng.below(3);
        for k in 0..count {
            let kind = if arr_rng.chance(4) {
                Kind::Bool
            } else {
                Kind::Int
            };
            let len = 1 + arr_rng.below(8) as i32;
            arrays.push(Array {
                name: format!("arr{k}"),
                kind,
                len,
            });
        }
    }
    let mut interp_rng = Rng::new(seed ^ 0x51A7_5EED);
    let with_interp = interp_rng.chance(4);
    let with_interp_const = with_interp && interp_rng.chance(2);
    let interp_const_value = interp_rng.below(100) as i32;
    let mut g = Gen {
        rng: Rng::new(seed),
        next_local: 0,
        func_params: Vec::new(),
        callable: Vec::new(),
        scopes: Vec::new(),
        loop_depth: 0,
        current_ret: false,
        arrays,
        array_depth: 0,
    };
    let n = 1 + g.rng.below(4) as usize;
    g.func_params = (0..n).map(|_| g.rng.below(4) as usize).collect();

    let mut out = String::new();
    out.push_str(&format!("// generated random program, seed {seed}\n"));
    out.push_str("#[load]\nfn init() {\n    run \"scoreboard objectives add g dummy\";\n}\n\n");
    if !g.arrays.is_empty() {
        for array in &g.arrays {
            let ty = match array.kind {
                Kind::Int => "int",
                Kind::Bool => "bool",
            };
            out.push_str(&format!(
                "var {}: [{ty}; {}];\n",
                array.name, array.len
            ));
        }
        out.push('\n');
    }
    if with_interp_const {
        out.push_str(&format!("const GK: int = {interp_const_value};\n\n"));
    }

    for i in 0..n {
        let params: Vec<String> = (0..g.func_params[i]).map(|p| format!("p{p}")).collect();
        let parts: Vec<String> = params.iter().map(|p| format!("{p}: int")).collect();
        let params_sig = format!("fn h{i}({}) -> int", parts.join(", "));
        g.callable = (i + 1..n).collect();
        g.current_ret = true;
        g.loop_depth = 0;
        g.scopes.clear();
        g.scopes.push(Vec::new());
        for name in &params {
            g.scopes[0].push(Var {
                name: name.clone(),
                kind: Kind::Int,
                assignable: false,
            });
        }
        let prelude = g.local_prelude();
        let (body, diverged) = g.gen_block(2, 0, &prelude);
        let body = if diverged {
            body
        } else {
            let return_line = format!("    return {};\n", g.int_expr(2));
            insert_before_closing_brace(body, &return_line)
        };
        out.push_str(&format!("{params_sig} {body}\n"));
    }

    g.callable = (0..n).collect();
    g.current_ret = false;
    g.loop_depth = 0;
    g.scopes.clear();
    g.scopes.push(Vec::new());
    let mut prelude = g.local_prelude();
    if with_interp {
        let ints = g.vars(Kind::Int, false);
        let x = if ints.is_empty() {
            let name = g.fresh("x");
            prelude.push(format!("var {name} = 0;"));
            g.add_var(name.clone(), Kind::Int, false);
            name
        } else {
            ints[interp_rng.below(ints.len() as u32) as usize].clone()
        };
        if with_interp_const {
            prelude.push(format!("run \"say g {{{x}}} {{GK}}\";"));
        } else {
            prelude.push(format!("run \"say g {{{x}}}\";"));
        }
    }
    for func in 0..n {
        let argc = g.func_params[func];
        let args: Vec<String> = (0..argc).map(|_| g.int_expr(1)).collect();
        prelude.push(format!("h{func}({});", args.join(", ")));
    }
    let mut helpers = String::new();
    if with_recursion {
        let hit_bound = |g: &mut Gen, rec_rng: &mut Rng| {
            if rec_rng.chance(2) {
                format!("{}", rec_rng.below(11))
            } else {
                format!("max(0, ({} % 8))", g.int_expr(2))
            }
        };
        let n_expr = hit_bound(&mut g, &mut rec_rng);
        let a_expr = g.int_expr(2);
        let holder = HOLDERS[rec_rng.below(HOLDERS.len() as u32) as usize];
        let t_expr = match rec_rng.below(3) {
            0 => "(n * 3 + a)".to_string(),
            1 => "(a - n * 2)".to_string(),
            _ => "(n * n + a)".to_string(),
        };
        let next_a = match rec_rng.below(3) {
            0 => "(a + n)".to_string(),
            1 => "(a * 2 + 1)".to_string(),
            _ => "(a - n)".to_string(),
        };
        prelude.push(format!(
            "score(\"{holder}\", \"g\") = rec0({n_expr}, {a_expr});"
        ));
        helpers.push_str(&format!(
            "\nfn rec0(n: int, a: int) -> int {{\n    if n <= 0 {{\n        return a;\n    }}\n    let t = {t_expr};\n    let r = rec0(n - 1, {next_a});\n    return r + t;\n}}\n"
        ));
        if rec_rng.chance(3) {
            let mutual_n = hit_bound(&mut g, &mut rec_rng);
            let mutual_holder =
                HOLDERS[rec_rng.below(HOLDERS.len() as u32) as usize];
            prelude.push(format!(
                "score(\"{mutual_holder}\", \"g\") = even0({mutual_n});"
            ));
            helpers.push_str(
                "\nfn even0(n: int) -> int {\n    if n <= 0 {\n        return 1;\n    }\n    return odd0(n - 1);\n}\n\nfn odd0(n: int) -> int {\n    if n <= 0 {\n        return 0;\n    }\n    return even0(n - 1);\n}\n",
            );
        }
    }
    let mut step_rng = Rng::new(seed ^ 0x3C6E_F372_FE94_F82B);
    if step_rng.chance(3) {
        let int_array = g.arrays_of(Kind::Int).into_iter().next();
        prelude.extend(stepped_loop(&mut step_rng, int_array));
    }
    if step_rng.chance(5) {
        prelude.push(format!(
            "score(\"#e\", \"g\") = twice0({}, score(\"#a\", \"g\"));",
            step_rng.below(8)
        ));
        let join = ["x + y", "x - y", "y - x", "x * 3 + y", "y + n"][step_rng.below(5) as usize];
        let arg = ["a", "a + n", "x", "n - x"][step_rng.below(4) as usize];
        helpers.push_str(&format!(
            "\nfn twice0(n: int, a: int) -> int {{\n    if n <= 1 {{\n        return n + a;\n    }}\n    let x = twice0(n - 1, a);\n    let y = twice0(n - 2, {arg});\n    return {join};\n}}\n"
        ));
    }
    let (body, _) = g.gen_block(2, 0, &prelude);
    out.push_str(&format!("export fn main() {body}"));
    out.push_str(&helpers);
    out
}

/// A loop whose variable `s` moves by a constant, with values and indexes computed
/// from it inside and after the loop.
fn stepped_loop(rng: &mut Rng, array: Option<(String, i32)>) -> Vec<String> {
    let step = [-3, -2, -1, -1, -1, 1, 1, 2][rng.below(8) as usize];
    let trips = rng.below(9) as i32;
    let end = rng.below(4) as i32 - 1;
    let outer = rng.chance(2);
    let start = end - step * trips;
    let test = if step < 0 { ">" } else { "<" };
    let offset = |rng: &mut Rng| match rng.below(4) {
        0 => rng.below(5) as i32 - 2,
        _ => -step,
    };
    let factor = [3, -4, 7, 1_000_000_007, 1, -1][rng.below(6) as usize];
    let shift = rng.below(20) as i32 - 10;
    let mut lines = vec!["var acc = score(\"#b\", \"g\");".to_string()];
    let mut cond = format!("s {test} {end}");
    let mut body = vec![format!("acc += s * {factor} + {shift};")];
    let mut after = vec!["acc += s;".to_string()];
    if let Some((name, _)) = &array {
        let op = ["=", "+=", "-="][rng.below(3) as usize];
        let write = format!("{name}[s + {}] {op} {name}[s];", offset(rng));
        body.insert(rng.below(2) as usize, write);
        if rng.chance(2) {
            cond.push_str(&format!(" && {name}[s] < acc"));
        }
        after.push(format!("{name}[s + {}] = acc;", offset(rng)));
    }
    if rng.chance(3) {
        body.push("if acc % 3 == 0 { break; }".to_string());
    }
    body.push(format!("s += {step};"));
    let inner = if outer { format!("{start} + o") } else { start.to_string() };
    if outer {
        lines.push("for o in 0..3 {".to_string());
    }
    lines.push(format!("var s = {inner};"));
    lines.push(format!("while {cond} {{"));
    lines.extend(body);
    lines.push("}".to_string());
    lines.extend(after);
    if outer {
        lines.push("}".to_string());
    }
    lines.push("score(\"#d\", \"g\") = acc;".to_string());
    lines
}

fn insert_before_closing_brace(mut body: String, line: &str) -> String {
    if let Some(idx) = body.rfind('}') {
        body.insert_str(idx, line);
    } else {
        body.push_str(line);
    }
    body
}

impl Gen {
    fn fresh(&mut self, prefix: &str) -> String {
        let id = self.next_local;
        self.next_local += 1;
        format!("{prefix}{id}")
    }

    fn add_var(&mut self, name: String, kind: Kind, assignable: bool) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.push(Var {
                name,
                kind,
                assignable,
            });
        }
    }

    fn vars(&self, kind: Kind, assignable: bool) -> Vec<String> {
        self.scopes
            .iter()
            .rev()
            .flat_map(|scope| scope.iter().rev())
            .filter(|v| v.kind == kind && (!assignable || v.assignable))
            .map(|v| v.name.clone())
            .collect()
    }

    fn pick_below(&mut self, n: usize) -> usize {
        self.rng.below(n as u32) as usize
    }

    fn local_prelude(&mut self) -> Vec<String> {
        let mut lines = Vec::new();
        let count = 1 + self.rng.below(3);
        for _ in 0..count {
            let init = self.int_expr(1);
            let name = self.fresh("v");
            lines.push(format!("var {name} = {init};"));
            self.add_var(name, Kind::Int, true);
        }
        if self.rng.chance(2) {
            let init = self.bool_atom();
            let name = self.fresh("b");
            lines.push(format!("var {name} = {init};"));
            self.add_var(name, Kind::Bool, true);
        }
        lines
    }

    fn gen_block(&mut self, depth: u32, ind: usize, prelude: &[String]) -> (String, bool) {
        let mut out = String::from("{\n");
        let line_pad = "    ".repeat(ind + 1);
        self.scopes.push(Vec::new());
        for line in prelude {
            out.push_str(&line_pad);
            out.push_str(line);
            out.push('\n');
        }
        let count = 1 + self.rng.below(4);
        let mut diverged = false;
        for _ in 0..count {
            if diverged {
                break;
            }
            let (text, div) = self.gen_stmt(depth, ind + 1);
            out.push_str(&text);
            diverged = div;
        }
        self.scopes.pop();
        out.push_str(&"    ".repeat(ind));
        out.push_str("}\n");
        (out, diverged)
    }

    fn gen_stmt(&mut self, depth: u32, ind: usize) -> (String, bool) {
        let pad = "    ".repeat(ind);
        if self.loop_depth > 0 && self.rng.chance(9) {
            let kw = if self.rng.chance(2) {
                "break"
            } else {
                "continue"
            };
            return (format!("{pad}{kw};\n"), true);
        }
        if self.rng.chance(14) {
            let text = if self.current_ret {
                format!("{pad}return {};\n", self.int_expr(2))
            } else {
                format!("{pad}return;\n")
            };
            return (text, true);
        }
        if depth > 0 {
            match self.rng.below(10) {
                0..=2 => return self.gen_if(depth, ind),
                3..=4 => return self.gen_while(depth, ind),
                5 => return self.gen_for(depth, ind),
                _ => {}
            }
        }
        (self.gen_simple(ind), false)
    }

    fn gen_if(&mut self, depth: u32, ind: usize) -> (String, bool) {
        let pad = "    ".repeat(ind);
        let cond = self.bool_expr(2);
        let (then_text, then_div) = self.gen_block(depth - 1, ind, &[]);
        let mut out = format!("{pad}if {cond} {then_text}");
        let mut diverged = false;
        if self.rng.chance(2) {
            let (else_text, else_div) = self.gen_block(depth - 1, ind, &[]);
            out.push_str(&format!("{pad}else {else_text}"));
            diverged = then_div && else_div;
        }
        (out, diverged)
    }

    fn gen_while(&mut self, depth: u32, ind: usize) -> (String, bool) {
        let pad = "    ".repeat(ind);
        let bound = self.rng.below(9);
        let counter = self.fresh("w");
        let mut out = format!("{pad}var {counter} = 0;\n");
        self.add_var(counter.clone(), Kind::Int, false);
        self.loop_depth += 1;
        let prelude = [format!("{counter} += 1;")];
        let (body, _) = self.gen_block(depth - 1, ind, &prelude);
        self.loop_depth -= 1;
        out.push_str(&format!("{pad}while {counter} < {bound} {body}"));
        (out, false)
    }

    fn gen_for(&mut self, depth: u32, ind: usize) -> (String, bool) {
        let pad = "    ".repeat(ind);
        let bound = self.rng.below(9);
        let var = self.fresh("i");
        self.scopes.push(Vec::new());
        self.add_var(var.clone(), Kind::Int, false);
        self.loop_depth += 1;
        let (body, _) = self.gen_block(depth - 1, ind, &[]);
        self.loop_depth -= 1;
        self.scopes.pop();
        (format!("{pad}for {var} in 0..{bound} {body}"), false)
    }

    fn arrays_of(&self, kind: Kind) -> Vec<(String, i32)> {
        self.arrays
            .iter()
            .filter(|a| a.kind == kind)
            .map(|a| (a.name.clone(), a.len))
            .collect()
    }

    fn array_index(&mut self, len: i32) -> String {
        match self.rng.below(4) {
            0 => self.rng.below(len as u32).to_string(),
            1 => {
                let vars = self.vars(Kind::Int, false);
                if vars.is_empty() {
                    "score(\"#a\", \"g\")".to_string()
                } else {
                    vars[self.pick_below(vars.len())].clone()
                }
            }
            2 => {
                let expr = self.int_expr(1);
                format!("(({expr}) % {len})")
            }
            _ => {
                let expr = self.int_expr(1);
                format!("({expr} + score(\"#a\", \"g\"))")
            }
        }
    }

    fn gen_array_write(&mut self, ind: usize) -> String {
        let pad = "    ".repeat(ind);
        let idx = self.pick_below(self.arrays.len());
        let array = self.arrays[idx].clone();
        let index = self.array_index(array.len);
        let (op, expr) = match array.kind {
            Kind::Int => {
                let op = ASSIGN_OPS[self.pick_below(ASSIGN_OPS.len())];
                let expr = self.int_expr(2);
                (op, expr)
            }
            Kind::Bool => {
                let expr = self.bool_expr(2);
                ("=", expr)
            }
        };
        format!("{pad}{}[{}] {op} {expr};\n", array.name, index)
    }

    fn gen_simple(&mut self, ind: usize) -> String {
        let pad = "    ".repeat(ind);
        if !self.arrays.is_empty() && self.rng.chance(3) {
            return self.gen_array_write(ind);
        }
        match self.rng.below(6) {
            0 | 1 => {
                let vars = self.vars(Kind::Int, true);
                if !vars.is_empty() {
                    let target = vars[self.pick_below(vars.len())].clone();
                    let op = ASSIGN_OPS[self.pick_below(ASSIGN_OPS.len())];
                    let expr = self.int_expr(2);
                    return format!("{pad}{target} {op} {expr};\n");
                }
                self.score_write(ind)
            }
            2 => {
                let vars = self.vars(Kind::Bool, true);
                if !vars.is_empty() {
                    let target = vars[self.pick_below(vars.len())].clone();
                    let expr = self.bool_expr(2);
                    return format!("{pad}{target} = {expr};\n");
                }
                self.score_write(ind)
            }
            3 if !self.callable.is_empty() => {
                let call = self.call_expr(1);
                format!("{pad}{call};\n")
            }
            _ => self.score_write(ind),
        }
    }

    fn score_write(&mut self, ind: usize) -> String {
        let pad = "    ".repeat(ind);
        let holder = HOLDERS[self.pick_below(HOLDERS.len())];
        let op = if self.rng.chance(3) {
            ASSIGN_OPS[self.pick_below(ASSIGN_OPS.len())]
        } else {
            "="
        };
        let expr = self.int_expr(2);
        format!("{pad}score(\"{holder}\", \"g\") {op} {expr};\n")
    }

    fn int_atom(&mut self) -> String {
        let int_arrays = self.arrays_of(Kind::Int);
        if !int_arrays.is_empty()
            && self.array_depth < MAX_ARRAY_DEPTH
            && self.rng.chance(4)
        {
            let (name, len) = int_arrays[self.pick_below(int_arrays.len())].clone();
            self.array_depth += 1;
            let index = self.array_index(len);
            self.array_depth -= 1;
            return format!("{name}[{index}]");
        }
        let literals = [
            "0",
            "1",
            "(-1)",
            "2147483647",
            "(-2147483648)",
            "2",
            "7",
            "(-5)",
        ];
        match self.rng.below(8) {
            0..=3 => literals[self.pick_below(literals.len())].to_string(),
            4 | 5 => {
                let vars = self.vars(Kind::Int, false);
                if vars.is_empty() {
                    literals[self.pick_below(literals.len())].to_string()
                } else {
                    vars[self.pick_below(vars.len())].clone()
                }
            }
            _ => {
                let holder = HOLDERS[self.pick_below(HOLDERS.len())];
                format!("score(\"{holder}\", \"g\")")
            }
        }
    }

    fn divisor(&mut self, depth: u32) -> String {
        match self.rng.below(4) {
            0 => "0".to_string(),
            1 => "(-1)".to_string(),
            2 => "1".to_string(),
            _ => self.int_expr(depth),
        }
    }

    fn int_expr(&mut self, depth: u32) -> String {
        if depth == 0 || self.rng.chance(3) {
            return self.int_atom();
        }
        match self.rng.below(12) {
            0 => format!("(-{})", self.int_expr(depth - 1)),
            1 => format!("min({}, {})", self.int_expr(depth - 1), self.int_expr(depth - 1)),
            2 => format!("max({}, {})", self.int_expr(depth - 1), self.int_expr(depth - 1)),
            3 if !self.callable.is_empty() => self.call_expr(depth - 1),
            4..=9 => {
                let op = self.pick_below(ARITH.len());
                let sym = ARITH[op];
                let lhs = self.int_expr(depth - 1);
                let rhs = if op >= 3 {
                    self.divisor(depth - 1)
                } else {
                    self.int_expr(depth - 1)
                };
                format!("({lhs} {sym} {rhs})")
            }
            _ => self.int_atom(),
        }
    }

    fn call_expr(&mut self, depth: u32) -> String {
        let idx = self.pick_below(self.callable.len());
        let func = self.callable[idx];
        let argc = self.func_params[func];
        let args: Vec<String> = (0..argc).map(|_| self.int_expr(depth)).collect();
        format!("h{func}({})", args.join(", "))
    }

    fn comparison(&mut self, depth: u32) -> String {
        let op = COMPARE[self.pick_below(COMPARE.len())];
        let lhs = self.int_expr(depth);
        let rhs = self.int_expr(depth);
        format!("({lhs} {op} {rhs})")
    }

    fn bool_atom(&mut self) -> String {
        let bool_arrays = self.arrays_of(Kind::Bool);
        if !bool_arrays.is_empty()
            && self.array_depth < MAX_ARRAY_DEPTH
            && self.rng.chance(4)
        {
            let (name, len) = bool_arrays[self.pick_below(bool_arrays.len())].clone();
            self.array_depth += 1;
            let index = self.array_index(len);
            self.array_depth -= 1;
            return format!("{name}[{index}]");
        }
        match self.rng.below(5) {
            0 => "true".to_string(),
            1 => "false".to_string(),
            2 => {
                let vars = self.vars(Kind::Bool, false);
                if vars.is_empty() {
                    self.comparison(1)
                } else {
                    vars[self.pick_below(vars.len())].clone()
                }
            }
            _ => self.comparison(1),
        }
    }

    fn bool_expr(&mut self, depth: u32) -> String {
        if depth == 0 || self.rng.chance(3) {
            return self.bool_atom();
        }
        match self.rng.below(8) {
            0 => format!("(!({}))", self.bool_expr(depth - 1)),
            1..=3 => {
                let op = if self.rng.chance(2) { "&&" } else { "||" };
                let lhs = self.bool_expr(depth - 1);
                let rhs = self.bool_expr(depth - 1);
                format!("({lhs} {op} {rhs})")
            }
            _ => self.bool_atom(),
        }
    }
}
