use std::collections::HashMap;

use scorch_syntax::ast::{self, ExprId};
use scorch_syntax::diag::Diagnostic;
use scorch_syntax::span::Span;

pub mod arith;
mod check;
pub mod template;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FuncId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ArrayId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LocalId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Int,
    Bool,
    Unit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binding {
    Local(LocalId),
    Const(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Callee {
    Func(FuncId),
    Min,
    Max,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrayInfo {
    pub name: String,
    pub elem: Ty,
    pub len: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuncInfo {
    pub name: String,
    pub export: bool,
    pub tick: bool,
    pub load: bool,
    pub params: Vec<(LocalId, Ty)>,
    pub ret: Ty,
    pub decl: (usize, usize),
}

#[derive(Debug, Default)]
pub struct Sema {
    pub funcs: Vec<FuncInfo>,
    pub func_by_name: HashMap<String, FuncId>,
    pub consts: HashMap<String, i32>,
    pub expr_types: HashMap<ExprId, Ty>,
    pub uses: HashMap<ExprId, Binding>,
    pub template_uses: HashMap<Span, Vec<Binding>>,
    pub decls: HashMap<Span, LocalId>,
    pub assign_targets: HashMap<Span, LocalId>,
    pub callees: HashMap<ExprId, Callee>,
    pub arrays: Vec<ArrayInfo>,
    pub array_uses: HashMap<Span, ArrayId>,
}

pub fn analyze(files: &[ast::File]) -> Result<Sema, Vec<Diagnostic>> {
    check::run(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use scorch_syntax::diag::Diagnostic;
    use scorch_syntax::lexer;
    use scorch_syntax::parser;
    use scorch_syntax::span::{FileId, Span};

    fn files_of(srcs: &[&str]) -> Vec<ast::File> {
        let mut next_id = 0u32;
        srcs.iter()
            .enumerate()
            .map(|(i, src)| {
                let id = FileId(i as u32);
                let tokens = lexer::lex(id, src).expect("lex");
                parser::parse_file(id, &tokens, &mut next_id).expect("parse")
            })
            .collect()
    }

    fn span_text(srcs: &[&str], span: Span) -> String {
        let s = srcs[span.file.0 as usize];
        s[span.start as usize..span.end as usize].to_string()
    }

    fn analyze_src(srcs: &[&str]) -> Result<Sema, Vec<Diagnostic>> {
        let files = files_of(srcs);
        analyze(&files)
    }

    fn errors_of(srcs: &[&str]) -> Vec<Diagnostic> {
        match analyze_src(srcs) {
            Ok(_) => panic!("expected errors"),
            Err(ds) => ds,
        }
    }

    fn code<'a>(ds: &'a [Diagnostic], code: &str) -> &'a Diagnostic {
        ds.iter()
            .find(|d| d.code == code)
            .unwrap_or_else(|| panic!("no {code} in {ds:?}"))
    }

    #[test]
    fn resolves_spec_example() {
        let src = r##"
// constants are compile-time and folded away
const LIMIT: int = 10;

#[load]
fn init() { run "say scorch loaded"; }

#[tick]
fn tick() {
    if test("entity @a[tag=start]") {
        score("#result", "game") = sum_squares(LIMIT);
        run "tag @a remove start";
    }
}

fn sum_squares(n: int) -> int {
    var total = 0;
    for i in 0..n { total += i * i; }
    return total;
}
"##;
        let sema = analyze_src(&[src]).expect("no errors");
        let sum = sema.func_by_name["sum_squares"];
        assert_eq!(sema.funcs[sum.0 as usize].ret, Ty::Int);
        assert!(sema.funcs.iter().any(|f| f.name == "tick" && f.tick));
        assert!(sema.funcs.iter().any(|f| f.name == "init" && f.load));
        assert_eq!(sema.consts.get("LIMIT"), Some(&10));
        assert!(
            sema.uses
                .values()
                .any(|b| *b == Binding::Const(10)),
            "LIMIT use resolves to Const(10)"
        );
    }

    #[test]
    fn e0201_unknown_name() {
        let srcs = ["fn f() { let x = nope; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0201");
        assert_eq!(span_text(&srcs, d.primary), "nope");
    }

    #[test]
    fn e0202_duplicate_same_file() {
        let srcs = ["fn f() {} fn f() {}"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0202");
        assert_eq!(span_text(&srcs, d.primary), "f");
        assert_eq!(d.labels.len(), 2);
    }

    #[test]
    fn duplicate_across_files() {
        let srcs = ["fn dup() {}", "fn dup() {}"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0202");
        assert_eq!(span_text(&srcs, d.primary), "dup");
        assert_eq!(d.labels.len(), 2);
        assert_ne!(d.labels[0].0.file, d.labels[1].0.file);
        let mut files = [d.labels[0].0.file, d.labels[1].0.file];
        files.sort();
        assert_eq!(files, [FileId(0), FileId(1)]);
    }

    #[test]
    fn e0202_builtin_name_conflict_single_label() {
        let srcs = ["fn min() {}"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0202");
        assert_eq!(span_text(&srcs, d.primary), "min");
        assert!(d.labels.is_empty());
    }

    #[test]
    fn e0218_type_mismatch() {
        let srcs = ["fn f() -> int { return true; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0218");
        assert_eq!(span_text(&srcs, d.primary), "true");
    }

    #[test]
    fn e0219_condition_must_be_bool() {
        let srcs = ["fn f() { if 1 { } while 1 { } }"];
        let ds = errors_of(&srcs);
        let bad: Vec<_> = ds.iter().filter(|d| d.code == "E0219").collect();
        assert_eq!(bad.len(), 2);
        assert_eq!(span_text(&srcs, bad[0].primary), "1");
        assert_eq!(span_text(&srcs, bad[1].primary), "1");
    }

    #[test]
    fn e0220_operand_types() {
        let srcs = ["fn f() { let x = 1 + true; for i in true..2 { } }"];
        let ds = errors_of(&srcs);
        let bad: Vec<_> = ds.iter().filter(|d| d.code == "E0220").collect();
        assert_eq!(bad.len(), 2);
        assert_eq!(span_text(&srcs, bad[0].primary), "true");
        assert_eq!(span_text(&srcs, bad[1].primary), "true");
    }

    #[test]
    fn e0221_unknown_function() {
        let srcs = ["fn f() { nope(); }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0221");
        assert_eq!(span_text(&srcs, d.primary), "nope");
    }

    #[test]
    fn e0222_empty_test_condition() {
        let srcs = [r#"fn f() { let b = test(""); }"#];
        let ds = errors_of(&srcs);
        code(&ds, "E0222");
    }

    #[test]
    fn did_you_mean_unknown_name() {
        let srcs = ["fn f() -> int { let total = 1; return totl; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0201");
        assert_eq!(d.help.as_deref(), Some("did you mean `total`?"));
    }

    #[test]
    fn did_you_mean_unknown_function() {
        let srcs = [
            "fn square(x: int) -> int { return x * x; } fn f() -> int { return sqaure(2); }",
        ];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0221");
        assert_eq!(d.help.as_deref(), Some("did you mean `square`?"));
    }

    #[test]
    fn e0203_conditions_and_bounds() {
        let srcs = ["fn f() { if 1 { } while 1 { } for i in true..2 { } }"];
        let ds = errors_of(&srcs);
        let conds: Vec<_> = ds.iter().filter(|d| d.code == "E0219").collect();
        assert_eq!(conds.len(), 2);
        assert_eq!(span_text(&srcs, conds[0].primary), "1");
        assert_eq!(span_text(&srcs, conds[1].primary), "1");
        let bounds: Vec<_> = ds.iter().filter(|d| d.code == "E0220").collect();
        assert_eq!(bounds.len(), 1);
        assert_eq!(span_text(&srcs, bounds[0].primary), "true");
    }

    #[test]
    fn e0203_unit_call_where_value_needed() {
        let srcs = ["fn g() {} fn f() { let x = g(); }"];
        let ds = errors_of(&srcs);
        code(&ds, "E0203");
    }

    #[test]
    fn e0218_return_rules() {
        let srcs = [
            "fn a() -> int { return; } fn b() { return 1; } fn c() -> bool { return 1; }",
        ];
        let ds = errors_of(&srcs);
        let bad: Vec<_> = ds.iter().filter(|d| d.code == "E0218").collect();
        assert_eq!(bad.len(), 3);
    }

    #[test]
    fn e0204_assign_to_immutable() {
        let srcs = ["fn f() { let x = 1; x = 2; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0204");
        assert_eq!(span_text(&srcs, d.primary), "x");
    }

    #[test]
    fn e0204_assign_to_const_and_for_var() {
        let srcs = [
            "const C: int = 1; fn f() { C = 2; for i in 0..3 { i = 4; } }",
        ];
        let ds = errors_of(&srcs);
        let bad: Vec<_> = ds.iter().filter(|d| d.code == "E0204").collect();
        assert_eq!(bad.len(), 2);
        assert_eq!(span_text(&srcs, bad[0].primary), "C");
        assert_eq!(span_text(&srcs, bad[1].primary), "i");
    }

    #[test]
    fn e0205_break_outside_loop() {
        let srcs = ["fn f() { break; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0205");
        assert_eq!(span_text(&srcs, d.primary), "break;");
        let srcs = ["fn f() { continue; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0205");
        assert_eq!(span_text(&srcs, d.primary), "continue;");
    }

    #[test]
    fn e0206_falls_off_end() {
        let srcs = ["fn f() -> int { let x = 1; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0206");
        assert_eq!(span_text(&srcs, d.primary), "f");
    }

    #[test]
    fn e0206_paths_and_loops() {
        let srcs = ["fn f(x: int) -> bool { if x > 0 { return true; } }"];
        assert!(errors_of(&srcs).iter().any(|d| d.code == "E0206"));
        let srcs = ["fn f(x: int) -> int { if x > 0 { return 1; } else { return 2; } }"];
        assert!(analyze_src(&srcs).is_ok());
        let srcs = ["fn f() -> int { while true { return 1; } }"];
        assert!(analyze_src(&srcs).is_ok());
        let srcs = ["fn f() -> int { while true { break; } }"];
        assert!(errors_of(&srcs).iter().any(|d| d.code == "E0206"));
        let srcs = ["const YES: bool = true; fn f() -> int { while YES { } }"];
        assert!(analyze_src(&srcs).is_ok());
    }

    #[test]
    fn e0207_wrong_arity() {
        let srcs = ["fn g(a: int) {} fn f() { g(); }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0207");
        assert_eq!(span_text(&srcs, d.primary), "g()");
        let srcs = ["fn f() { let x = min(1); }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0207");
        assert_eq!(span_text(&srcs, d.primary), "min(1)");
    }

    #[test]
    fn int_min_literal() {
        let srcs = ["fn f() -> int { let x = -2147483648; return x; }"];
        assert!(analyze_src(&srcs).is_ok());
        let srcs = ["fn f() { let y = 2147483648; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0208");
        assert_eq!(span_text(&srcs, d.primary), "2147483648");
        let srcs = ["fn f() { let y = -2147483649; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0208");
        assert_eq!(span_text(&srcs, d.primary), "2147483649");
    }

    #[test]
    fn e0209_tick_load_with_params() {
        let srcs = ["#[tick] fn t(a: int) {}"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0209");
        assert_eq!(span_text(&srcs, d.primary), "t");
        assert_eq!(d.message, "tick/load function `t` cannot take parameters");
        assert_eq!(
            d.notes,
            vec!["tick/load functions are called by the game with no arguments".to_string()]
        );
        let srcs = ["#[load] fn l(a: int) {}"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0209");
        assert_eq!(span_text(&srcs, d.primary), "l");
        assert_eq!(d.message, "tick/load function `l` cannot take parameters");
        let srcs = ["#[tick] export fn e(a: int) {}"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0209");
        assert_eq!(span_text(&srcs, d.primary), "e");
        assert_eq!(d.message, "tick/load function `e` cannot take parameters");
    }

    #[test]
    fn export_with_params_accepted() {
        let srcs = ["export fn e(a: int) -> int { return a; }"];
        assert!(analyze_src(&srcs).is_ok());
    }

    #[test]
    fn e0210_tick_load_with_return() {
        let srcs = ["#[tick] fn t() -> int { return 1; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0210");
        assert_eq!(span_text(&srcs, d.primary), "t");
    }

    #[test]
    fn recursion_is_accepted() {
        let srcs = ["fn a() { b(); } fn b() { a(); }"];
        assert!(analyze_src(&srcs).is_ok());
        let srcs = ["fn f() { f(); }"];
        assert!(analyze_src(&srcs).is_ok());
    }

    #[test]
    fn e0212_invalid_export_name() {
        let srcs = ["export fn Bad() {}"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0212");
        assert_eq!(span_text(&srcs, d.primary), "Bad");
    }

    #[test]
    fn e0202_duplicate_parameter_name() {
        let srcs = ["fn f(a: int, a: int) {}"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0202");
        assert_eq!(span_text(&srcs, d.primary), "a");
        assert_eq!(d.labels.len(), 2);
        assert_eq!(span_text(&srcs, d.labels[0].0), "a");
        assert_eq!(span_text(&srcs, d.labels[1].0), "a");
    }

    #[test]
    fn e0212_reserved_export_name() {
        let srcs = ["export fn f12() {}"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0212");
        assert_eq!(span_text(&srcs, d.primary), "f12");
        assert!(d.message.contains("reserved"), "{}", d.message);
    }

    #[test]
    fn e0216_invalid_score_holder_and_objective() {
        let cases: Vec<(String, &str)> = vec![
            (r##"fn f() { let x = score("", "obj"); }"##.to_string(), "\"\""),
            (r##"fn f() { let x = score("#a b", "obj"); }"##.to_string(), "\"#a b\""),
            (
                "fn f() { let x = score(\"#a\tb\", \"obj\"); }".to_string(),
                "\"#a\tb\"",
            ),
            (
                "fn f() { let x = score(\"#a\u{1}b\", \"obj\"); }".to_string(),
                "\"#a\u{1}b\"",
            ),
            (r##"fn f() { let x = score("#a", ""); }"##.to_string(), "\"\""),
            (
                r##"fn f() { let x = score("#a", "bad!"); }"##.to_string(),
                "\"bad!\"",
            ),
            (
                r##"fn f() { score("#a b", "obj") = 1; }"##.to_string(),
                "\"#a b\"",
            ),
            (
                r##"fn f() { score("#a", "bad!" ) = 1; }"##.to_string(),
                "\"bad!\"",
            ),
        ];
        for (src, expected) in cases {
            let srcs = [src.as_str()];
            let ds = errors_of(&srcs);
            let d = code(&ds, "E0216");
            assert_eq!(span_text(&srcs, d.primary), expected);
        }
    }

    #[test]
    fn e0214_carriage_return_in_run_and_test() {
        let srcs = ["fn f() { run \"say a\rb\"; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0214");
        assert_eq!(span_text(&srcs, d.primary), "\"say a\rb\"");
        let srcs = ["fn f() { let b = test(\"entity @a\rentity @b\"); }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0214");
        assert_eq!(span_text(&srcs, d.primary), "\"entity @a\rentity @b\"");
    }

    #[test]
    fn e0222_empty_test_condition_whitespace() {
        for src in [
            r#"fn f() { let b = test(""); }"#,
            r#"fn f() { let b = test("   "); }"#,
            "fn f() { let b = test(\" \t \"); }",
        ] {
            let srcs = [src];
            let ds = errors_of(&srcs);
            let d = code(&ds, "E0222");
            assert!(
                span_text(&srcs, d.primary).starts_with('"'),
                "{}",
                span_text(&srcs, d.primary)
            );
        }
    }

    #[test]
    fn e0213_non_constant_initializer() {
        let srcs = ["fn f() -> int { return 1; } const X: int = f();"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0213");
        assert_eq!(span_text(&srcs, d.primary), "f()");
    }

    #[test]
    fn e0213_const_cycle() {
        let srcs = ["const A: int = B; const B: int = A;"];
        let ds = errors_of(&srcs);
        code(&ds, "E0213");
    }

    #[test]
    fn e0214_newline_in_run_and_test() {
        let srcs = [r#"fn f() { run "say a\nsay b"; }"#];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0214");
        assert_eq!(span_text(&srcs, d.primary), r#""say a\nsay b""#);
        assert_eq!(
            d.help.as_deref(),
            Some("split the command into several `run` statements")
        );
        let srcs = [r#"fn f() { let b = test("entity @a\nentity @b"); }"#];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0214");
        assert_eq!(span_text(&srcs, d.primary), r#""entity @a\nentity @b""#);
    }

    #[test]
    fn template_unknown_name() {
        let srcs = [r#"fn f() { run "say {nope}"; }"#];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0201");
        assert_eq!(d.message, "unknown name `nope`");
        assert_eq!(span_text(&srcs, d.primary), r#""say {nope}""#);
    }

    #[test]
    fn template_bool_name() {
        let srcs = [r#"fn f(b: bool) { run "say {b}"; }"#];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0217");
        assert_eq!(d.message, "interpolated name `b` is not an int");
        assert_eq!(
            d.help.as_deref(),
            Some("only int values can be interpolated")
        );
        assert_eq!(span_text(&srcs, d.primary), r#""say {b}""#);
        let srcs = [r#"const B: bool = true; fn f() { let t = test("x {B}"); }"#];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0217");
        assert_eq!(span_text(&srcs, d.primary), r#""x {B}""#);
    }

    #[test]
    fn template_int_names_accepted() {
        let srcs = [r#"
const C: int = 4;
fn f(p: int) {
    let x = 1;
    run "say {x} {p} {C}";
    let t = test("score @s hp matches {p}");
}
"#];
        assert!(analyze_src(&srcs).is_ok());
    }

    #[test]
    fn template_braces_in_json_accepted() {
        let srcs = [r#"fn f() { run "tellraw @a {\"text\":\"hi\"}"; }"#];
        assert!(analyze_src(&srcs).is_ok());
    }

    #[test]
    fn e0215_unknown_attribute() {
        let srcs = ["#[foo] fn f() {}"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0215");
        assert_eq!(span_text(&srcs, d.primary), "foo");
    }

    #[test]
    fn unreachable_after_return_ok() {
        let srcs = ["fn f() -> int { return 1; let x = 2; return x; }"];
        assert!(analyze_src(&srcs).is_ok());
    }

    #[test]
    fn const_folding_semantics() {
        let srcs = [r#"
const A: int = 7 / 2;
const B: int = 7 / -2;
const C: int = -7 / 2;
const D: int = 7 % -2;
const E: int = -7 % 2;
const F: int = 5 / 0;
const G: int = 5 % 0;
const H: int = 2147483647 + 1;
const I: int = -2147483648 / -1;
const J: int = -2147483648 % -1;
const YES: bool = true;
const NO: bool = false;
const WITH_CONST: int = A + 1;
"#];
        let sema = analyze_src(&srcs).expect("no errors");
        assert_eq!(sema.consts["A"], 3);
        assert_eq!(sema.consts["B"], -4);
        assert_eq!(sema.consts["C"], -4);
        assert_eq!(sema.consts["D"], -1);
        assert_eq!(sema.consts["E"], 1);
        assert_eq!(sema.consts["F"], 5);
        assert_eq!(sema.consts["G"], 5);
        assert_eq!(sema.consts["H"], i32::MIN);
        assert_eq!(sema.consts["I"], i32::MIN);
        assert_eq!(sema.consts["J"], 0);
        assert_eq!(sema.consts["YES"], 1);
        assert_eq!(sema.consts["NO"], 0);
        assert_eq!(sema.consts["WITH_CONST"], 4);
    }

    #[test]
    fn const_declared_type_must_match() {
        let srcs = ["const X: bool = 1;"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0218");
        assert_eq!(span_text(&srcs, d.primary), "1");
    }

    #[test]
    fn const_forward_reference_across_files() {
        let srcs = ["const A: int = B + 1;", "const B: int = 41;"];
        let sema = analyze_src(&srcs).expect("no errors");
        assert_eq!(sema.consts["A"], 42);
        assert_eq!(sema.consts["B"], 41);
    }

    #[test]
    fn shadowing_and_local_ids() {
        let srcs = [r#"
fn f(a: int, b: int) -> int {
    let c = a;
    let c = c + b;
    for i in 0..2 { let d = i; }
    return c;
}
fn g(x: int) {}
"#];
        let files = files_of(&srcs);
        let sema = analyze(&files).expect("no errors");
        let mut ids: Vec<u32> = sema.decls.values().map(|l| l.0).collect();
        ids.sort();
        assert_eq!(ids, vec![0, 0, 1, 2, 3, 4, 5]);
        let _ = files;
    }

    #[test]
    fn callees_uses_assign_targets() {
        let srcs = [r#"
fn g() -> int { return 1; }
fn f() -> int {
    var x = 1;
    x += 2;
    let a = min(x, 2);
    let b = max(a, 3);
    return g() + b;
}
"#];
        let sema = analyze_src(&srcs).expect("no errors");
        let callees: Vec<Callee> = sema.callees.values().copied().collect();
        assert!(callees.contains(&Callee::Min));
        assert!(callees.contains(&Callee::Max));
        assert!(callees.contains(&Callee::Func(FuncId(0))));
        assert_eq!(sema.assign_targets.len(), 1);
        assert_eq!(sema.assign_targets.values().next(), Some(&LocalId(0)));
        assert!(sema.uses.values().any(|b| *b == Binding::Local(LocalId(0))));
    }

    #[test]
    fn arrays_metadata_and_uses() {
        let src = r#"
const N: int = 4;
var a: [int; N * 2];
var b: [bool; 3];
fn f(i: int) -> int {
    a[0] = 1;
    a[1] += 2;
    b[i] = true;
    return a[i] + 1;
}
"#;
        let sema = analyze_src(&[src]).expect("no errors");
        assert_eq!(sema.arrays.len(), 2);
        assert_eq!(sema.arrays[0].name, "a");
        assert_eq!(sema.arrays[0].elem, Ty::Int);
        assert_eq!(sema.arrays[0].len, 8);
        assert_eq!(sema.arrays[1].name, "b");
        assert_eq!(sema.arrays[1].elem, Ty::Bool);
        assert_eq!(sema.arrays[1].len, 3);
        assert_eq!(sema.array_uses.len(), 4);
        let mut names: Vec<String> = sema
            .array_uses
            .keys()
            .map(|span| span_text(&[src], *span))
            .collect();
        names.sort();
        assert_eq!(names, vec!["a", "a", "a", "b"]);
    }

    #[test]
    fn e0202_array_top_level_conflicts() {
        for src in [
            "var a: [int; 2]; fn a() {}",
            "fn a() {} var a: [int; 2];",
            "var a: [int; 2]; const a: int = 1;",
            "const a: int = 1; var a: [int; 2];",
            "var a: [int; 2]; var a: [bool; 3];",
        ] {
            let srcs = [src];
            let ds = errors_of(&srcs);
            code(&ds, "E0202");
        }
        for src in ["var min: [int; 2];", "var max: [int; 2];"] {
            let srcs = [src];
            let ds = errors_of(&srcs);
            let d = code(&ds, "E0202");
            assert!(d.labels.is_empty());
            assert!(d.message.contains("builtin"), "{}", d.message);
        }
    }

    #[test]
    fn array_size_rules() {
        let srcs = ["var a: [int; true];"];
        let ds = errors_of(&srcs);
        code(&ds, "E0218");

        for src in ["var a: [int; 0];", "var a: [int; -1];"] {
            let srcs = [src];
            let ds = errors_of(&srcs);
            let d = code(&ds, "E0224");
            assert_eq!(d.message, "array `a` must have at least 1 element");
            assert_eq!(span_text(&srcs, d.primary), "a");
        }

        let srcs = ["var a: [int; 10000]; var b: [int; 10000];"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0224");
        assert_eq!(
            d.message,
            "arrays hold 20000 elements in total; the limit is 16384"
        );
        assert_eq!(span_text(&srcs, d.primary), "b");
        assert_eq!(ds.iter().filter(|d| d.code == "E0224").count(), 1);

        let srcs = ["var a: [int; 16384];"];
        let sema = analyze_src(&srcs).expect("16384 accepted");
        assert_eq!(sema.arrays[0].len, 16384);
    }

    #[test]
    fn bad_array_declaration_does_not_cascade() {
        for src in [
            "var a: [int; 0]; fn f() -> int { return a[5]; }",
            "var a: [int; true]; fn f() -> int { return a[5]; }",
        ] {
            let srcs = [src];
            let ds = errors_of(&srcs);
            assert!(
                !ds.iter()
                    .any(|d| matches!(d.code, "E0201" | "E0223")),
                "{ds:?}"
            );
        }
    }

    #[test]
    fn e0225_indexing_non_array() {
        let cases = [
            ("fn f() { let x = 1; let y = x[0]; }", "x"),
            ("const C: int = 1; fn f() { let y = C[0]; }", "C"),
            (
                "fn g() -> int { return 1; } fn f() { let y = g[0]; }",
                "g",
            ),
        ];
        for (src, name) in cases {
            let srcs = [src];
            let ds = errors_of(&srcs);
            let d = code(&ds, "E0225");
            assert_eq!(d.message, format!("`{name}` is not an array"));
            assert_eq!(span_text(&srcs, d.primary), name);
        }
    }

    #[test]
    fn e0201_index_unknown_suggests_array() {
        let srcs = ["var total: [int; 2]; fn f() { let y = totl[0]; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0201");
        assert_eq!(d.help.as_deref(), Some("did you mean `total`?"));
    }

    #[test]
    fn e0225_array_needs_index() {
        for (src, primary) in [
            ("var a: [int; 2]; fn f() { let y = a; }", "a"),
            ("var a: [int; 2]; fn f() { a = 1; }", "a"),
            (
                "var a: [int; 2]; fn f() { run \"say {a}\"; }",
                "\"say {a}\"",
            ),
        ] {
            let srcs = [src];
            let ds = errors_of(&srcs);
            let d = code(&ds, "E0225");
            assert_eq!(d.message, "array `a` needs an index");
            assert_eq!(d.help.as_deref(), Some("write `a[i]`"));
            assert_eq!(span_text(&srcs, d.primary), primary);
        }
    }

    #[test]
    fn array_index_type_and_element_types() {
        let srcs = ["var a: [int; 4]; fn f() { let x = a[true]; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0220");
        assert_eq!(d.message, "array index must be int, found bool");
        assert_eq!(span_text(&srcs, d.primary), "true");

        let srcs = ["var a: [int; 4]; fn f() { a[0] = true; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0218");
        assert_eq!(span_text(&srcs, d.primary), "true");

        let srcs = ["var a: [bool; 4]; fn f() { a[0] += 1; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0220");
        assert_eq!(d.message, "compound assignment requires an int target");
    }

    #[test]
    fn e0223_constant_index_bounds() {
        let srcs = ["var a: [int; 4]; fn f() -> int { return a[-1]; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0223");
        assert_eq!(
            d.message,
            "index -1 is out of range for `a`, which has 4 elements"
        );
        assert_eq!(span_text(&srcs, d.primary), "-1");

        let srcs = [
            "const N: int = 4; var a: [int; N]; fn f() -> int { return a[N]; }",
        ];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0223");
        assert_eq!(
            d.message,
            "index 4 is out of range for `a`, which has 4 elements"
        );
        assert_eq!(span_text(&srcs, d.primary), "N");

        let srcs = [
            "const N: int = 4; var a: [int; N]; fn f() -> int { return a[N - 1]; }",
        ];
        assert!(analyze_src(&srcs).is_ok());
        let srcs = ["var a: [int; 4]; fn f(i: int) -> int { return a[i]; }"];
        assert!(analyze_src(&srcs).is_ok());
        let srcs = ["var a: [int; 4]; fn f(i: int) -> int { return a[i + 1]; }"];
        assert!(analyze_src(&srcs).is_ok());
    }

    #[test]
    fn local_shadows_array() {
        let srcs = ["var a: [int; 2]; fn f() { let a = 1; let x = a[0]; }"];
        let ds = errors_of(&srcs);
        let d = code(&ds, "E0225");
        assert_eq!(d.message, "`a` is not an array");
        assert_eq!(span_text(&srcs, d.primary), "a");

        let srcs = ["var a: [int; 2]; fn f() -> int { let a = 1; return a; }"];
        assert!(analyze_src(&srcs).is_ok());
    }

    #[test]
    fn e0213_index_in_constant_context() {
        let srcs = ["var a: [int; 2]; const X: int = a[0];"];
        let ds = errors_of(&srcs);
        code(&ds, "E0213");

        let srcs = ["var a: [int; 2]; var b: [int; a[0]];"];
        let ds = errors_of(&srcs);
        code(&ds, "E0213");
    }

    #[test]
    fn index_in_conditions() {
        let srcs = [
            "var a: [bool; 2]; fn f() { if a[0] { while a[1] { break; } } }",
        ];
        assert!(analyze_src(&srcs).is_ok());
    }

    #[test]
    fn score_and_test_types() {
        let srcs = [r##"
fn f() {
    let a = score("#r", "obj");
    let b = test("entity @a");
    let c = min(a, 1);
    let d = !b;
    let e = a == c;
    let g = a < c;
}
"##];
        let sema = analyze_src(&srcs).expect("no errors");
        let mut tys: Vec<Ty> = sema.expr_types.values().copied().collect();
        tys.sort_by_key(|t| match t {
            Ty::Int => 0,
            Ty::Bool => 1,
            Ty::Unit => 2,
        });
        assert!(tys.contains(&Ty::Int));
        assert!(tys.contains(&Ty::Bool));
    }
}
