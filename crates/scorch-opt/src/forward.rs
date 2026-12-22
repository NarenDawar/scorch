use std::collections::HashMap;

use scorch_ir::cfg_utils::{predecessors, reverse_postorder};
use scorch_ir::{Function, InstKind, Module, Value};
use scorch_sema::{ArrayId, ArrayInfo};

use crate::purity::pure_functions;
use crate::{Pass, const_map, replace_all_uses};

pub struct Forward;

impl Pass for Forward {
    fn name(&self) -> &'static str {
        "forward"
    }

    fn run(&mut self, m: &mut Module) -> bool {
        let pure = pure_functions(m);
        let Module { funcs, arrays } = m;
        let mut changed = false;
        for f in funcs {
            if forward_function(f, arrays, &pure) {
                changed = true;
            }
        }
        changed
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum IndexKey {
    Const(i32),
    Var(Value),
}

fn index_key(index: Value, consts: &HashMap<Value, i32>) -> IndexKey {
    match consts.get(&index) {
        Some(&n) => IndexKey::Const(n),
        None => IndexKey::Var(index),
    }
}

fn definitely_different(a: IndexKey, b: IndexKey) -> bool {
    matches!((a, b), (IndexKey::Const(x), IndexKey::Const(y)) if x != y)
}

type Known = HashMap<(ArrayId, IndexKey), Value>;

struct PendingStore {
    pos: usize,
    array: ArrayId,
    key: IndexKey,
}

fn forward_function(f: &mut Function, arrays: &[ArrayInfo], pure: &[bool]) -> bool {
    let consts = const_map(f);
    let preds = predecessors(f);
    let mut changed = false;
    // What is known at the end of each finished block. A block entered by a single
    // edge starts with what its predecessor knew.
    let mut at_end: Vec<Option<Known>> = vec![None; f.blocks.len()];
    for b in reverse_postorder(f) {
        let bi = b.0 as usize;
        let known = match preds[bi][..] {
            [p] if bi != 0 => at_end[p.0 as usize].clone().unwrap_or_default(),
            _ => Known::new(),
        };
        let (block_changed, known) = forward_block(f, bi, known, arrays, pure, &consts);
        changed |= block_changed;
        at_end[bi] = Some(known);
    }
    changed
}

fn forward_block(
    f: &mut Function,
    bi: usize,
    mut known: Known,
    arrays: &[ArrayInfo],
    pure: &[bool],
    consts: &HashMap<Value, i32>,
) -> (bool, Known) {
    let len = f.blocks[bi].insts.len();
    let mut deleted = vec![false; len];
    let mut pending: Vec<PendingStore> = Vec::new();
    let mut changed = false;
    for ii in 0..len {
        let kind = f.blocks[bi].insts[ii].kind.clone();
        let result = f.blocks[bi].insts[ii].result;
        match kind {
            InstKind::ArrayLoad { array, index, .. } => {
                let key = index_key(index, consts);
                pending.retain(|p| {
                    p.array != array || definitely_different(p.key, key)
                });
                if let Some(&known_value) = known.get(&(array, key)) {
                    if let Some(r) = result {
                        replace_all_uses(f, r, known_value);
                    }
                    deleted[ii] = true;
                    changed = true;
                } else if let Some(r) = result {
                    known.insert((array, key), r);
                }
            }
            InstKind::ArrayStore {
                array,
                index,
                value,
                in_bounds,
            } => {
                let key = index_key(index, consts);
                let mut still_pending = Vec::with_capacity(pending.len());
                for p in pending.drain(..) {
                    if p.array == array && p.key == key {
                        deleted[p.pos] = true;
                        changed = true;
                    } else {
                        still_pending.push(p);
                    }
                }
                pending = still_pending;
                known.retain(|&(a, k), _| a != array || definitely_different(k, key));
                let in_range = in_bounds
                    || match key {
                        IndexKey::Const(n) => {
                            n >= 0
                                && arrays
                                    .get(array.0 as usize)
                                    .is_some_and(|info| (n as u32) < info.len)
                        }
                        IndexKey::Var(_) => false,
                    };
                if in_range {
                    known.insert((array, key), value);
                }
                pending.push(PendingStore {
                    pos: ii,
                    array,
                    key,
                });
            }
            InstKind::RawCmd(_) | InstKind::RawTest(_) => {
                known.clear();
                pending.clear();
            }
            InstKind::Call(fid, _) => {
                if !pure.get(fid.0 as usize).copied().unwrap_or(false) {
                    known.clear();
                    pending.clear();
                }
            }
            _ => {}
        }
    }
    if changed {
        let mut idx = 0;
        f.blocks[bi].insts.retain(|_| {
            let keep = !deleted[idx];
            idx += 1;
            keep
        });
    }
    (changed, known)
}

#[cfg(test)]
mod tests {
    use scorch_ir::interp::{Env, InterpError, call};
    use scorch_ir::verify::verify;
    use scorch_ir::{InstKind, Module};
    use scorch_sema::FuncId;

    use super::*;
    use crate::test_support::compile;

    fn find_func<'a>(m: &'a Module, name: &str) -> &'a Function {
        m.funcs
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no function `{name}`"))
    }

    fn loads(m: &Module, name: &str) -> usize {
        find_func(m, name)
            .blocks
            .iter()
            .flat_map(|b| &b.insts)
            .filter(|i| matches!(i.kind, InstKind::ArrayLoad { .. }))
            .count()
    }

    fn stores(m: &Module, name: &str) -> usize {
        find_func(m, name)
            .blocks
            .iter()
            .flat_map(|b| &b.insts)
            .filter(|i| matches!(i.kind, InstKind::ArrayStore { .. }))
            .count()
    }

    fn run_sequence(
        m: &Module,
        calls: &[(&str, &[i32])],
        init: &[(&str, &str, i32)],
        stubs: &[(&str, bool)],
    ) -> (Vec<Result<Option<i32>, InterpError>>, Env) {
        let mut env = Env::new(1_000_000);
        for &(holder, obj, value) in init {
            env.scores
                .insert((holder.to_string(), obj.to_string()), value);
        }
        for &(cond, value) in stubs {
            env.stubs.insert(cond.to_string(), value);
        }
        let mut results = Vec::new();
        for &(name, args) in calls {
            let index = m
                .funcs
                .iter()
                .position(|f| f.name == name)
                .unwrap_or_else(|| panic!("no function `{name}`"));
            results.push(call(m, FuncId(index as u32), args, &mut env));
        }
        (results, env)
    }

    fn assert_same_behavior(
        before: &Module,
        after: &Module,
        calls: &[(&str, &[i32])],
        init: &[(&str, &str, i32)],
        stubs: &[(&str, bool)],
    ) -> Vec<Result<Option<i32>, InterpError>> {
        let (before_results, before_env) = run_sequence(before, calls, init, stubs);
        let (after_results, after_env) = run_sequence(after, calls, init, stubs);
        assert_eq!(before_results, after_results, "return values differ");
        assert_eq!(before_env.scores, after_env.scores, "scores differ");
        assert_eq!(before_env.raw_log, after_env.raw_log, "raw log differs");
        assert_eq!(before_env.arrays, after_env.arrays, "arrays differ");
        after_results
    }

    fn compile_and_forward(src: &str) -> (Module, Module, bool) {
        let before = compile(src);
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = Forward;
        let changed = pass.run(&mut after);
        assert_eq!(verify(&after), Ok(()));
        (before, after, changed)
    }

    fn mark_stores_in_bounds(m: &mut Module, name: &str) {
        let f = m
            .funcs
            .iter_mut()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no function `{name}`"));
        for block in &mut f.blocks {
            for inst in &mut block.insts {
                if let InstKind::ArrayStore { in_bounds, .. } = &mut inst.kind {
                    *in_bounds = true;
                }
            }
        }
    }

    #[test]
    fn load_load_same_index_value_forwards() {
        let src = r#"
var a: [int; 4];
export fn setup() {
    a[0] = 11;
    a[1] = 22;
}
export fn f(i: int) -> int {
    let x = a[i];
    let y = a[i];
    return x + y;
}
"#;
        let (before, after, changed) = compile_and_forward(src);
        assert!(changed);
        assert_eq!(loads(&after, "f"), 1);
        let results = assert_same_behavior(&before, &after, &[("setup", &[]), ("f", &[1])], &[], &[]);
        assert_eq!(results.last(), Some(&Ok(Some(44))));
    }

    #[test]
    fn known_elements_reach_blocks_with_one_way_in() {
        let (before, after, changed) = compile_and_forward(
            r#"
var a: [int; 4];

export fn setup() {
    a[1] = 5;
}

export fn f(i: int) -> int {
    var r = 0;
    if a[i] > 3 {
        r = a[i];
    }
    return r + a[i];
}

export fn looped(i: int) -> int {
    var r = 0;
    var n = 0;
    while n < 3 {
        r += a[i];
        a[i] = n;
        n += 1;
    }
    return r;
}
"#,
        );
        assert!(changed);
        // The load inside the `if` is known; after the join it is loaded again.
        assert_eq!(loads(&before, "f"), 3);
        assert_eq!(loads(&after, "f"), 2);
        assert_eq!(loads(&after, "looped"), loads(&before, "looped"));
        for i in [-1, 0, 1, 4] {
            let calls: [(&str, &[i32]); 3] = [("setup", &[]), ("f", &[i]), ("looped", &[i])];
            assert_same_behavior(&before, &after, &calls, &[], &[]);
        }
    }

    #[test]
    fn store_load_constant_index_forwards() {
        let src = r#"
var a: [int; 4];
export fn f() -> int {
    a[0] = 5;
    let x = a[0];
    return x;
}
"#;
        let (before, after, changed) = compile_and_forward(src);
        assert!(changed);
        assert_eq!(loads(&after, "f"), 0);
        assert_eq!(stores(&after, "f"), 1);
        let results = assert_same_behavior(&before, &after, &[("f", &[])], &[], &[]);
        assert_eq!(results, vec![Ok(Some(5))]);
    }

    #[test]
    fn store_load_runtime_index_needs_in_bounds() {
        let src = r#"
var a: [int; 4];
export fn f(i: int) -> int {
    a[i] = 7;
    let x = a[i];
    return x;
}
"#;
        let before = compile(src);
        assert_eq!(verify(&before), Ok(()));
        let mut after = before.clone();
        let mut pass = Forward;
        let changed = pass.run(&mut after);
        assert!(!changed);
        assert_eq!(loads(&after, "f"), 1);
        assert_eq!(stores(&after, "f"), 1);
        assert_eq!(verify(&after), Ok(()));
        let results = assert_same_behavior(
            &before,
            &after,
            &[("f", &[1]), ("f", &[4])],
            &[],
            &[],
        );
        assert_eq!(results, vec![Ok(Some(7)), Ok(Some(0))]);

        let mut marked_before = before;
        mark_stores_in_bounds(&mut marked_before, "f");
        assert_eq!(verify(&marked_before), Ok(()));
        let mut marked_after = marked_before.clone();
        let changed = pass.run(&mut marked_after);
        assert!(changed);
        assert_eq!(loads(&marked_after, "f"), 0);
        assert_eq!(stores(&marked_after, "f"), 1);
        assert_eq!(verify(&marked_after), Ok(()));
        let results = assert_same_behavior(
            &marked_before,
            &marked_after,
            &[("f", &[1])],
            &[],
            &[],
        );
        assert_eq!(results, vec![Ok(Some(7))]);
    }

    #[test]
    fn store_then_may_alias_load_not_forwarded() {
        let src = r#"
var a: [int; 4];
export fn f(i: int, j: int) -> int {
    a[i] = 1;
    let x = a[j];
    return x;
}
"#;
        let (before, after, changed) = compile_and_forward(src);
        assert!(!changed);
        assert_eq!(loads(&after, "f"), 1);
        assert_eq!(stores(&after, "f"), 1);
        let results = assert_same_behavior(
            &before,
            &after,
            &[("f", &[0, 0]), ("f", &[0, 1])],
            &[],
            &[],
        );
        assert_eq!(results, vec![Ok(Some(1)), Ok(Some(0))]);
    }

    #[test]
    fn different_constant_stores_keep_first_and_forward_load() {
        let src = r#"
var a: [int; 4];
export fn f() -> int {
    a[0] = 1;
    a[1] = 2;
    let x = a[0];
    return x;
}
"#;
        let (before, after, changed) = compile_and_forward(src);
        assert!(changed);
        assert_eq!(loads(&after, "f"), 0);
        assert_eq!(stores(&after, "f"), 2);
        let results = assert_same_behavior(&before, &after, &[("f", &[])], &[], &[]);
        assert_eq!(results, vec![Ok(Some(1))]);
    }

    #[test]
    fn may_alias_store_between_loads_keeps_second_load() {
        let src = r#"
var a: [int; 4];
export fn setup() {
    a[0] = 3;
    a[1] = 4;
}
export fn f(i: int, j: int) -> int {
    let x = a[i];
    a[j] = 5;
    let y = a[i];
    return x * 10 + y;
}
"#;
        let (before, after, changed) = compile_and_forward(src);
        assert!(!changed);
        assert_eq!(loads(&after, "f"), 2);
        assert_eq!(stores(&after, "f"), 1);
        let results = assert_same_behavior(
            &before,
            &after,
            &[("setup", &[]), ("f", &[0, 1]), ("f", &[0, 0])],
            &[],
            &[],
        );
        assert_eq!(results, vec![Ok(None), Ok(Some(33)), Ok(Some(35))]);
    }

    #[test]
    fn dead_store_same_index_is_dropped() {
        let src = r#"
var a: [int; 4];
export fn f() {
    a[0] = 1;
    a[0] = 2;
}
"#;
        let (before, after, changed) = compile_and_forward(src);
        assert!(changed);
        assert_eq!(stores(&after, "f"), 1);
        assert_eq!(loads(&after, "f"), 0);
        let results = assert_same_behavior(&before, &after, &[("f", &[])], &[], &[]);
        assert_eq!(results, vec![Ok(None)]);
        let (_, env) = run_sequence(&after, &[("f", &[])], &[], &[]);
        assert_eq!(env.arrays[0][0], 2);
    }

    #[test]
    fn dead_store_kept_when_may_alias_load_between() {
        let src = r#"
var a: [int; 4];
export fn f(i: int) -> int {
    a[0] = 1;
    let x = a[i];
    a[0] = 2;
    return x;
}
"#;
        let (before, after, changed) = compile_and_forward(src);
        assert!(!changed);
        assert_eq!(stores(&after, "f"), 2);
        assert_eq!(loads(&after, "f"), 1);
        let results = assert_same_behavior(
            &before,
            &after,
            &[("f", &[0]), ("f", &[1])],
            &[],
            &[],
        );
        assert_eq!(results, vec![Ok(Some(1)), Ok(Some(0))]);
    }

    #[test]
    fn barriers_keep_second_load_but_pure_call_does_not() {
        let src = r#"
var a: [int; 4];
fn pure(x: int) -> int {
    return x + 1;
}
fn impure() -> int {
    a[0] = 9;
    return 1;
}
export fn setup() {
    a[0] = 11;
    a[1] = 22;
}
export fn after_run(i: int) -> int {
    let x = a[i];
    run "say hi";
    let y = a[i];
    return x + y;
}
export fn after_test(i: int) -> int {
    let x = a[i];
    let t = test("entity @s");
    let y = a[i];
    return x + y;
}
export fn after_impure(i: int) -> int {
    let x = a[i];
    let p = impure();
    let y = a[i];
    return x + y + p;
}
export fn after_pure(i: int) -> int {
    let x = a[i];
    let p = pure(i);
    let y = a[i];
    return x + y + p;
}
"#;
        let (before, after, changed) = compile_and_forward(src);
        assert!(changed);
        assert_eq!(loads(&after, "after_run"), 2);
        assert_eq!(loads(&after, "after_test"), 2);
        assert_eq!(loads(&after, "after_impure"), 2);
        assert_eq!(loads(&after, "after_pure"), 1);
        let stubs = [("entity @s", true)];
        let results = assert_same_behavior(
            &before,
            &after,
            &[
                ("setup", &[]),
                ("after_run", &[1]),
                ("after_test", &[1]),
                ("after_pure", &[1]),
                ("after_impure", &[0]),
            ],
            &[],
            &stubs,
        );
        assert_eq!(
            results,
            vec![
                Ok(None),
                Ok(Some(44)),
                Ok(Some(44)),
                Ok(Some(46)),
                Ok(Some(21)),
            ]
        );
    }

    #[test]
    fn out_of_range_runtime_store_load_returns_zero() {
        let src = r##"
var a: [int; 4];
export fn f() -> int {
    let i = score("#i", "o");
    a[i] = 7;
    let x = a[i];
    return x;
}
"##;
        let (before, after, changed) = compile_and_forward(src);
        assert!(!changed);
        assert_eq!(loads(&after, "f"), 1);
        assert_eq!(stores(&after, "f"), 1);
        for index in [-1, 4] {
            let results = assert_same_behavior(
                &before,
                &after,
                &[("f", &[])],
                &[("#i", "o", index)],
                &[],
            );
            assert_eq!(results, vec![Ok(Some(0))], "index {index}");
            let (_, env) = run_sequence(&after, &[("f", &[])], &[("#i", "o", index)], &[]);
            assert_eq!(env.arrays[0], vec![0; 4], "index {index}");
        }
    }

    #[test]
    fn dead_store_kept_across_raw_barrier() {
        let src = r#"
var a: [int; 4];
export fn f() {
    a[0] = 1;
    run "say hi";
    a[0] = 2;
}
"#;
        let (before, after, changed) = compile_and_forward(src);
        assert!(!changed);
        assert_eq!(stores(&after, "f"), 2);
        let results = assert_same_behavior(&before, &after, &[("f", &[])], &[], &[]);
        assert_eq!(results, vec![Ok(None)]);
        let (_, env) = run_sequence(&after, &[("f", &[])], &[], &[]);
        assert_eq!(env.arrays[0][0], 2);
    }

    #[test]
    fn pure_call_between_stores_drops_first_store() {
        let src = r#"
var a: [int; 4];
fn pure(x: int) -> int {
    return x + 1;
}
export fn f() {
    a[0] = 1;
    let p = pure(1);
    a[0] = 2;
}
"#;
        let (before, after, changed) = compile_and_forward(src);
        assert!(changed);
        assert_eq!(stores(&after, "f"), 1);
        let results = assert_same_behavior(&before, &after, &[("f", &[])], &[], &[]);
        assert_eq!(results, vec![Ok(None)]);
        let (_, env) = run_sequence(&after, &[("f", &[])], &[], &[]);
        assert_eq!(env.arrays[0][0], 2);
    }
}
