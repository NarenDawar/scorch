#[path = "gen/mod.rs"]
mod gen_mod;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use scorch_cli::{OptLevel, lower_and_check};
use scorch_codegen::emit::build_pack;
use scorch_ir::Module;
use scorch_ir::interp::{Env, InterpError, run_entry};
use scorch_sema::FuncId;
use scorch_sim::cmd::{Cmd, Cond, ExecPart, Holder};
use scorch_sim::machine::Machine;
use scorch_sim::pack::{Pack, load_files, load_pack};
use scorch_sim::parse::parse_line;
use scorch_syntax::span::SourceMap;

const LEVELS: [OptLevel; 3] = [OptLevel::O0, OptLevel::O1, OptLevel::O2];
const LIMIT: u64 = 10_000_000;
const NS: &str = "t";

#[derive(Default)]
struct Spec {
    calls: Vec<String>,
    stubs: Vec<(String, bool)>,
    error: bool,
    sim_error: bool,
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
        } else if rest.starts_with("error:") {
            spec.error = true;
        } else if rest.starts_with("sim-error:") {
            spec.sim_error = true;
        }
    }
    spec
}

enum LevelOutcome {
    Ok,
    OutOfFuel,
    Err(String),
}

enum CheckResult {
    Ok,
    Skipped,
}

fn filter_raw(log: &[String]) -> Vec<String> {
    log.iter()
        .filter(|line| matches!(parse_line(line), Ok(Some(Cmd::Raw(_)))))
        .cloned()
        .collect()
}

fn note(h: &Holder, keys: &mut BTreeSet<(String, String)>) {
    keys.insert((h.name.clone(), h.obj.clone()));
}

fn collect_cond_keys(cond: &Cond, keys: &mut BTreeSet<(String, String)>) {
    match cond {
        Cond::ScoreCmp(a, _, b) => {
            note(a, keys);
            note(b, keys);
        }
        Cond::ScoreMatches(h, _) => note(h, keys),
        Cond::Raw(_) => {}
    }
}

fn collect_cmd_keys(cmd: &Cmd, keys: &mut BTreeSet<(String, String)>) {
    match cmd {
        Cmd::Set(h, _) | Cmd::Add(h, _) | Cmd::Remove(h, _) | Cmd::Get(h) => note(h, keys),
        Cmd::Op(target, _, source) => {
            note(target, keys);
            note(source, keys);
        }
        Cmd::Execute(parts, run) => {
            for part in parts {
                match part {
                    ExecPart::If(cond) | ExecPart::Unless(cond) => collect_cond_keys(cond, keys),
                    ExecPart::StoreResult(h) | ExecPart::StoreSuccess(h) => note(h, keys),
                    ExecPart::StoreResultStorage { .. } => {}
                }
            }
            if let Some(inner) = run {
                collect_cmd_keys(inner, keys);
            }
        }
        Cmd::ReturnRun(inner) => collect_cmd_keys(inner, keys),
        Cmd::ObjectiveAdd(_)
        | Cmd::Function(_)
        | Cmd::FunctionTag(_)
        | Cmd::Return(_)
        | Cmd::ReturnFail
        | Cmd::Raw(_)
        | Cmd::FunctionWith { .. }
        | Cmd::DataCopy { .. }
        | Cmd::DataModify { .. }
        | Cmd::DataRemove { .. }
        | Cmd::DataGet { .. }
        | Cmd::Macro(_) => {}
    }
}

fn collect_pack_keys(pack: &Pack) -> BTreeSet<(String, String)> {
    let mut keys = BTreeSet::new();
    for cmds in pack.functions.values() {
        for cmd in cmds {
            collect_cmd_keys(cmd, &mut keys);
        }
    }
    keys
}

#[derive(Default)]
struct Setup {
    stubs: Vec<(String, bool)>,
    presets: Vec<(String, String, i32)>,
}

fn check_level(
    level: OptLevel,
    base: &Module,
    map: &SourceMap,
    calls: &[String],
    setup: &Setup,
    pack_dir: Option<&Path>,
) -> LevelOutcome {
    let mut module = base.clone();
    scorch_opt::optimize(&mut module, level);
    let pack = build_pack(NS, &module, map, level);
    for (path, text) in &pack.files {
        assert!(
            !text.contains('\u{1}'),
            "marker survived in {} at {level:?}",
            path.display()
        );
    }

    let mut env = Env::new(LIMIT);
    for (cond, flag) in &setup.stubs {
        env.stubs.insert(cond.clone(), *flag);
    }
    for (holder, obj, value) in &setup.presets {
        env.scores.insert((holder.clone(), obj.clone()), *value);
    }
    for (index, func) in module.funcs.iter().enumerate() {
        if !func.load {
            continue;
        }
        match run_entry(&module, FuncId(index as u32), &mut env) {
            Ok(_) => {}
            Err(InterpError::OutOfFuel) => return LevelOutcome::OutOfFuel,
            Err(other) => {
                return LevelOutcome::Err(format!(
                    "interpreter error in load `{}`: {other:?}",
                    func.name
                ));
            }
        }
    }
    for name in calls {
        let Some(index) = module.funcs.iter().position(|f| &f.name == name) else {
            return LevelOutcome::Err(format!("no function `{name}` in module"));
        };
        match run_entry(&module, FuncId(index as u32), &mut env) {
            Ok(_) => {}
            Err(InterpError::OutOfFuel) => return LevelOutcome::OutOfFuel,
            Err(other) => {
                return LevelOutcome::Err(format!("interpreter error in call `{name}`: {other:?}"));
            }
        }
    }

    let files = pack.files.iter().map(|(p, text)| (p.as_path(), text.as_str()));
    let loaded = match load_files(files) {
        Ok(loaded) => loaded,
        Err(err) => return LevelOutcome::Err(format!("load_files: {err:?}")),
    };
    // Random programs skip the disk, which would take most of the run.
    if let Some(dir) = pack_dir {
        if let Err(err) = pack.write_to(dir) {
            return LevelOutcome::Err(format!("write pack: {err}"));
        }
        match load_pack(dir) {
            Ok(from_disk) => assert_eq!(from_disk, loaded, "disk and memory packs differ"),
            Err(err) => return LevelOutcome::Err(format!("load_pack: {err:?}")),
        }
    }
    let internal = format!("__{NS}");
    let mut keys = collect_pack_keys(&loaded);
    for (holder, obj) in env.scores.keys() {
        if obj != &internal {
            keys.insert((holder.clone(), obj.clone()));
        }
    }
    keys.retain(|(_, obj)| obj != &internal);

    let mut machine = Machine::new(loaded);
    machine.chain_limit = LIMIT;
    for (cond, flag) in &setup.stubs {
        machine.stubs.insert(cond.clone(), *flag);
    }
    if let Err(err) = machine.run_tag("minecraft:load") {
        return LevelOutcome::Err(format!("simulator load tag: {err:?}"));
    }
    for (holder, obj, value) in &setup.presets {
        machine.set_score(holder, obj, *value);
    }
    for name in calls {
        if let Err(err) = machine.call(&format!("{NS}:{name}")) {
            return LevelOutcome::Err(format!("simulator call `{name}`: {err:?}"));
        }
    }

    let mut interp_scores = BTreeMap::new();
    let mut sim_scores = BTreeMap::new();
    let mut scores_differ = false;
    for key in &keys {
        let iv = env.scores.get(key).copied();
        let sv = machine.score(&key.0, &key.1);
        if iv != sv {
            scores_differ = true;
        }
        interp_scores.insert(key.clone(), iv);
        sim_scores.insert(key.clone(), sv);
    }
    if scores_differ {
        return LevelOutcome::Err(format!(
            "scores differ\n  interpreter: {interp_scores:?}\n  simulator:   {sim_scores:?}"
        ));
    }

    for (ai, values) in env.arrays.iter().enumerate() {
        let Some(array) = module.arrays.get(ai) else {
            continue;
        };
        for (i, &expected) in values.iter().enumerate() {
            let holder = scorch_codegen::Names::element(&array.name, i as i32);
            let actual = machine.score(&holder, &internal);
            if actual != Some(expected) {
                return LevelOutcome::Err(format!(
                    "array `{}` index {i} differs: interpreter {expected}, simulator {actual:?}",
                    array.name
                ));
            }
        }
    }

    let interp_raw = filter_raw(&env.raw_log);
    if interp_raw != machine.raw_log {
        return LevelOutcome::Err(format!(
            "raw logs differ\n  interpreter: {interp_raw:?}\n  simulator:   {:?}",
            machine.raw_log
        ));
    }
    LevelOutcome::Ok
}

fn check_all(
    label: &str,
    base: &Module,
    map: &SourceMap,
    calls: &[String],
    setup: &Setup,
    pack_dir: Option<&Path>,
    source: Option<&str>,
) -> CheckResult {
    for level in LEVELS {
        match check_level(level, base, map, calls, setup, pack_dir) {
            LevelOutcome::Ok => {}
            LevelOutcome::OutOfFuel => return CheckResult::Skipped,
            LevelOutcome::Err(msg) => {
                let extra = match source {
                    Some(src) => format!("\nsource:\n{src}"),
                    None => String::new(),
                };
                panic!("{label} at {level:?}: {msg}{extra}");
            }
        }
    }
    CheckResult::Ok
}

fn check_source_dir(label: &str, src_dir: &Path, text: &str, pack_dir: &Path) {
    let spec = parse_spec(text);
    if spec.error || spec.sim_error {
        return;
    }
    let (base, map) = match lower_and_check(src_dir) {
        Ok(result) => result,
        Err(err) => panic!("{label}: compile failed:\n{err}"),
    };
    let calls = if spec.calls.is_empty() {
        vec!["main".to_string()]
    } else {
        spec.calls.clone()
    };
    let setup = Setup {
        stubs: spec.stubs,
        presets: Vec::new(),
    };
    check_all(label, &base, &map, &calls, &setup, Some(pack_dir), None);
}

#[test]
fn programs_agree_with_simulator() {
    let tmp = tempfile::tempdir().unwrap();
    let pack_dir = tmp.path().join("pack");
    let src_dir = tmp.path().join("src");
    fs::create_dir_all(&src_dir).unwrap();

    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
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
        if spec.error || spec.sim_error {
            continue;
        }
        for entry in fs::read_dir(&src_dir).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        let name = file.file_name().expect("program file name");
        fs::write(src_dir.join(name), &text).unwrap();
        check_source_dir(&file.display().to_string(), &src_dir, &text, &pack_dir);
    }

    let example = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("sum_squares");
    let text = "// call: main\n";
    check_source_dir("examples/sum_squares", &example, text, &pack_dir);
}

fn parse_bench_scores(path: &Path) -> Vec<(String, String, i32)> {
    let text = fs::read_to_string(path).unwrap_or_else(|err| {
        panic!("cannot read {}: {err}", path.display());
    });
    let mut scores = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        assert_eq!(parts.len(), 4, "bad score line `{trimmed}` in {}", path.display());
        assert_eq!(parts[2], "=", "bad score line `{trimmed}` in {}", path.display());
        let value: i32 = parts[3]
            .parse()
            .unwrap_or_else(|_| panic!("bad value in `{trimmed}` in {}", path.display()));
        scores.push((parts[0].to_string(), parts[1].to_string(), value));
    }
    scores
}

#[test]
fn benchmarks_agree_with_simulator() {
    let tmp = tempfile::tempdir().unwrap();
    let pack_dir = tmp.path().join("pack");
    let bench_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("bench");
    let mut dirs: Vec<PathBuf> = fs::read_dir(&bench_root)
        .expect("read bench dir")
        .map(|entry| entry.expect("bench entry").path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    assert_eq!(dirs.len(), 12, "expected 12 benchmarks in {}", bench_root.display());

    let calls = vec!["main".to_string()];
    for dir in dirs {
        let label = format!(
            "benchmark {}",
            dir.file_name().unwrap().to_string_lossy()
        );
        let (base, map) = match lower_and_check(&dir) {
            Ok(result) => result,
            Err(err) => panic!("{label}: compile failed:\n{err}"),
        };
        let presets = parse_bench_scores(&dir.join("inputs.txt"));
        let setup = Setup {
            stubs: Vec::new(),
            presets,
        };
        check_all(&label, &base, &map, &calls, &setup, Some(&pack_dir), None);
    }
}

fn env_u64(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

/// `SCORCH_FUZZ` is the number of seeds, `SCORCH_FUZZ_START` the first one, so a
/// long run can be split over several processes.
#[test]
fn random_programs() {
    let limit = env_u64("SCORCH_FUZZ").unwrap_or(300);
    let start = env_u64("SCORCH_FUZZ_START").unwrap_or(0);
    let tmp = tempfile::tempdir().unwrap();
    let src_dir = tmp.path().join("src");
    fs::create_dir_all(&src_dir).unwrap();
    let calls = vec!["main".to_string()];
    let mut skipped = 0u64;

    for seed in start..start + limit {
        let text = gen_mod::generate(seed);
        fs::write(src_dir.join("main.sco"), &text).unwrap();
        let (base, map) = match lower_and_check(&src_dir) {
            Ok(result) => result,
            Err(err) => panic!(
                "seed {seed}: generated program failed to compile:\n{err}\n--- source ---\n{text}"
            ),
        };
        if matches!(
            check_all(
                &format!("seed {seed}"),
                &base,
                &map,
                &calls,
                &Setup::default(),
                None,
                Some(&text)
            ),
            CheckResult::Skipped
        ) {
            skipped += 1;
        }
    }
    eprintln!("random_programs: {limit} seeds from {start}, {skipped} skipped");
}
