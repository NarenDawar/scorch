use scorch_ir::callgraph::scc_ids;
use scorch_ir::{InstKind, Module};

pub fn pure_functions(m: &Module) -> Vec<bool> {
    let scc = scc_ids(m);
    let mut pure = vec![true; m.funcs.len()];
    loop {
        let mut changed = false;
        for (i, f) in m.funcs.iter().enumerate() {
            if !pure[i] {
                continue;
            }
            if scc[i].is_some() {
                pure[i] = false;
                changed = true;
                continue;
            }
            let impure = f.blocks.iter().flat_map(|b| &b.insts).any(|inst| {
                match &inst.kind {
                    InstKind::ScoreLoad { .. }
                    | InstKind::ScoreStore { .. }
                    | InstKind::ArrayLoad { .. }
                    | InstKind::ArrayStore { .. }
                    | InstKind::RawCmd(_)
                    | InstKind::RawTest(_) => true,
                    InstKind::Call(fid, _) => !pure.get(fid.0 as usize).copied().unwrap_or(false),
                    _ => false,
                }
            });
            if impure {
                pure[i] = false;
                changed = true;
            }
        }
        if !changed {
            return pure;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::compile;

    #[test]
    fn purity_marks_volatile_and_callers_impure() {
        let src = r##"
fn leaf() -> int { return 1; }
fn clean() -> int { return leaf() + 2; }
fn writes() { score("#a", "o") = 1; }
fn calls_writes() { writes(); }
fn loads() -> int { return score("#a", "o"); }
fn calls_loads() -> int { return loads(); }
fn raw_run() { run "say hi"; }
fn calls_run() { raw_run(); }
fn raw_test() -> bool { return test("entity @s"); }
fn calls_raw_test() -> bool { return raw_test(); }
"##;
        let m = compile(src);
        let got: Vec<(&str, bool)> = m
            .funcs
            .iter()
            .zip(pure_functions(&m))
            .map(|(f, p)| (f.name.as_str(), p))
            .collect();
        assert_eq!(
            got,
            vec![
                ("leaf", true),
                ("clean", true),
                ("writes", false),
                ("calls_writes", false),
                ("loads", false),
                ("calls_loads", false),
                ("raw_run", false),
                ("calls_run", false),
                ("raw_test", false),
                ("calls_raw_test", false),
            ]
        );
    }

    #[test]
    fn purity_marks_recursive_and_callers_impure() {
        let src = r#"
fn rec(n: int) -> int {
    if n <= 0 { return 0; }
    return rec(n - 1);
}
fn calls_rec(n: int) -> int { return rec(n) + 1; }
fn leaf(x: int) -> int { return x + 1; }
"#;
        let m = compile(src);
        let got: Vec<(&str, bool)> = m
            .funcs
            .iter()
            .zip(pure_functions(&m))
            .map(|(f, p)| (f.name.as_str(), p))
            .collect();
        assert_eq!(
            got,
            vec![("rec", false), ("calls_rec", false), ("leaf", true)]
        );
    }
}
