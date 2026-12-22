use scorch_ir::print::print_function;
use scorch_ir::verify::verify;
use scorch_ir::Module;

use crate::{
    Forward, Inline, OptLevel, Pass, Rotate, Strength, TailDup, Thread, Unroll,
    cfg::SimplifyCfg, dce::Dce, fold::Fold, range::mark_in_bounds, sccp::Sccp,
    simplify::Simplify,
};

const MAX_ROUNDS: usize = 8;

fn verify_ir(m: &Module, label: &str) {
    if verify(m).is_err() {
        let printed: String = m
            .funcs
            .iter()
            .map(print_function)
            .collect::<Vec<_>>()
            .join("\n");
        panic!("pass {label} broke the IR:\n{printed}");
    }
}

pub(crate) fn run(
    m: &mut Module,
    level: OptLevel,
    on_change: &mut dyn FnMut(&str, &Module),
) {
    let mut passes: Vec<Box<dyn Pass>> = match level {
        OptLevel::O0 => Vec::new(),
        OptLevel::O1 => vec![
            Box::new(Fold),
            Box::new(Simplify),
            Box::new(SimplifyCfg),
            Box::new(Dce),
        ],
        OptLevel::O2 => vec![
            Box::new(Inline::default()),
            Box::new(Rotate),
            Box::new(Unroll::default()),
            Box::new(Sccp),
            Box::new(Fold),
            Box::new(Simplify),
            Box::new(Thread),
            Box::new(TailDup),
            Box::new(SimplifyCfg),
            Box::new(Forward),
            Box::new(Dce),
        ],
    };
    for _ in 0..MAX_ROUNDS {
        let mut changed = false;
        for pass in passes.iter_mut() {
            let name = pass.name();
            let ran_changed = pass.run(m);
            if ran_changed {
                changed = true;
            }
            verify_ir(m, name);
            if ran_changed {
                on_change(name, m);
            }
        }
        if !changed {
            break;
        }
    }
    if level != OptLevel::O0 {
        let changed = mark_in_bounds(m);
        verify_ir(m, "range");
        if changed {
            on_change("range", m);
        }
    }
    if level == OptLevel::O2 {
        let mut strength = Strength;
        let changed = strength.run(m);
        verify_ir(m, "strength");
        if changed {
            on_change("strength", m);
            let mut fold = Fold;
            let fold_changed = fold.run(m);
            verify_ir(m, "fold");
            if fold_changed {
                on_change("fold", m);
            }
            let mut simplify = Simplify;
            let simplify_changed = simplify.run(m);
            verify_ir(m, "simplify");
            if simplify_changed {
                on_change("simplify", m);
            }
            let mut dce = Dce;
            let dce_changed = dce.run(m);
            verify_ir(m, "dce");
            if dce_changed {
                on_change("dce", m);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use scorch_ir::interp::{Env, InterpError, run_entry};
    use scorch_sema::FuncId;

    use super::*;
    use crate::test_support::compile;

    #[derive(Default)]
    struct Spec {
        calls: Vec<String>,
        expects: usize,
        stubs: Vec<(String, bool)>,
        error: bool,
    }

    fn parse_spec(text: &str) -> Spec {
        let mut spec = Spec::default();
        for line in text.lines() {
            let trimmed = line.trim();
            let Some(rest) = trimmed.strip_prefix("// ") else {
                continue;
            };
            if let Some(value) = rest.strip_prefix("call:") {
                spec.calls.push(value.trim().to_string());
            } else if rest.starts_with("expect:") {
                spec.expects += 1;
            } else if let Some(value) = rest.strip_prefix("stub:") {
                let (cond, flag) = value
                    .rsplit_once('=')
                    .unwrap_or_else(|| panic!("bad stub header: {trimmed}"));
                let flag = match flag.trim() {
                    "true" => true,
                    "false" => false,
                    other => panic!("bad stub value `{other}`: {trimmed}"),
                };
                spec.stubs.push((cond.trim().to_string(), flag));
            } else if rest.starts_with("error:") || rest.starts_with("sim-error:") {
                spec.error = true;
            }
        }
        spec
    }

    fn run_spec(
        m: &Module,
        spec: &Spec,
    ) -> (Env, Vec<Result<Option<i32>, InterpError>>) {
        let mut env = Env::new(10_000_000);
        for (cond, flag) in &spec.stubs {
            env.stubs.insert(cond.clone(), *flag);
        }
        for (index, func) in m.funcs.iter().enumerate() {
            if func.load {
                run_entry(m, FuncId(index as u32), &mut env)
                    .unwrap_or_else(|err| panic!("load `{}` failed: {err:?}", func.name));
            }
        }
        let mut returns = Vec::new();
        for name in &spec.calls {
            let index = m
                .funcs
                .iter()
                .position(|f| f.name == *name)
                .unwrap_or_else(|| panic!("no function `{name}`"));
            returns.push(run_entry(m, FuncId(index as u32), &mut env));
        }
        (env, returns)
    }

    #[test]
    fn optimize_preserves_e2e() {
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
        assert!(!files.is_empty(), "no programs in {}", dir.display());
        for file in files {
            let text = fs::read_to_string(&file).expect("read program");
            let spec = parse_spec(&text);
            if spec.error || spec.expects == 0 {
                continue;
            }
            let before = compile(&text);
            let mut after = before.clone();
            crate::optimize(&mut after, OptLevel::O2);
            let (env_before, ret_before) = run_spec(&before, &spec);
            let (env_after, ret_after) = run_spec(&after, &spec);
            assert_eq!(
                env_before.scores,
                env_after.scores,
                "{}: scores differ",
                file.display()
            );
            assert_eq!(
                env_before.raw_log,
                env_after.raw_log,
                "{}: raw_log differs",
                file.display()
            );
            assert_eq!(
                ret_before,
                ret_after,
                "{}: return values differ",
                file.display()
            );
        }
    }
}
