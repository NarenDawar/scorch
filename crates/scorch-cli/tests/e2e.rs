use std::fs;
use std::path::{Path, PathBuf};

use scorch_cli::{OptLevel, compile_dir};
use scorch_sim::SimError;
use scorch_sim::machine::Machine;
use scorch_sim::pack::load_pack;

const CHAIN_LIMIT: u64 = 1_000;
const LEVELS: [OptLevel; 3] = [OptLevel::O0, OptLevel::O1, OptLevel::O2];

enum Action {
    Set(String, String, i32),
    Call(String),
    Check(String, String, i32),
}

#[derive(Default)]
struct Spec {
    actions: Vec<Action>,
    expects: Vec<(String, String, i32)>,
    stubs: Vec<(String, bool)>,
    limit: Option<u64>,
    error: Option<String>,
    sim_error: Option<String>,
}

fn parse_score(value: &str, trimmed: &str) -> (String, String, i32) {
    let parts: Vec<&str> = value.split_whitespace().collect();
    assert_eq!(parts.len(), 4, "bad score header: {trimmed}");
    assert_eq!(parts[2], "=", "bad score header: {trimmed}");
    let n: i32 = parts[3].parse().expect("score value");
    (parts[0].to_string(), parts[1].to_string(), n)
}

fn parse_spec(text: &str) -> Spec {
    let mut spec = Spec::default();
    for line in text.lines() {
        let trimmed = line.trim();
        let rest = if let Some(rest) = trimmed.strip_prefix("// ") {
            rest
        } else {
            continue;
        };
        if let Some(value) = rest.strip_prefix("call:") {
            spec.actions
                .push(Action::Call(value.trim().to_string()));
        } else if let Some(value) = rest.strip_prefix("expect:") {
            spec.expects.push(parse_score(value, trimmed));
        } else if let Some(value) = rest.strip_prefix("set:") {
            let (holder, obj, n) = parse_score(value, trimmed);
            spec.actions.push(Action::Set(holder, obj, n));
        } else if let Some(value) = rest.strip_prefix("check:") {
            let (holder, obj, n) = parse_score(value, trimmed);
            spec.actions.push(Action::Check(holder, obj, n));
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
        } else if let Some(value) = rest.strip_prefix("limit:") {
            assert!(spec.limit.is_none(), "duplicate limit header: {trimmed}");
            spec.limit = Some(
                value
                    .trim()
                    .parse()
                    .unwrap_or_else(|_| panic!("bad limit header: {trimmed}")),
            );
        } else if let Some(code) = rest.strip_prefix("error:") {
            assert!(spec.error.is_none(), "duplicate error header: {trimmed}");
            spec.error = Some(code.trim().to_string());
        } else if let Some(kind) = rest.strip_prefix("sim-error:") {
            assert!(
                spec.sim_error.is_none(),
                "duplicate sim-error header: {trimmed}"
            );
            spec.sim_error = Some(kind.trim().to_string());
        }
    }
    spec
}

fn setup_pack(program: &Path, tmp: &Path, level: OptLevel) -> Result<PathBuf, String> {
    let src = tmp.join("src");
    fs::create_dir_all(&src).map_err(|err| err.to_string())?;
    let name = program
        .file_name()
        .ok_or_else(|| format!("program has no file name: {}", program.display()))?;
    fs::copy(program, src.join(name)).map_err(|err| err.to_string())?;
    let (pack, _) = compile_dir(&src, "t", level)?;
    for (path, text) in &pack.files {
        assert!(
            !text.contains('\u{1}'),
            "{}: marker survived in {} at {level:?}",
            program.display(),
            path.display()
        );
    }
    let pack_dir = tmp.join("pack");
    pack.write_to(&pack_dir).map_err(|err| err.to_string())?;
    Ok(pack_dir)
}

fn run_program(path: &Path) {
    let text = fs::read_to_string(path).expect("read program");
    let spec = parse_spec(&text);
    let mut first_error: Option<String> = None;

    for level in LEVELS {
        let tmp = tempfile::tempdir().unwrap();
        let compiled = setup_pack(path, tmp.path(), level);

        if let Some(code) = &spec.error {
            let err = match compiled {
                Ok(_) => panic!(
                    "{}: expected compile error {code} at {level:?}, but compiled",
                    path.display()
                ),
                Err(err) => err,
            };
            assert!(
                err.contains(code),
                "{}: expected diagnostic `{code}` at {level:?}, got:\n{err}",
                path.display()
            );
            if let Some(first) = &first_error {
                assert_eq!(
                    first,
                    &err,
                    "{}: compile error differs at {level:?}",
                    path.display()
                );
            } else {
                first_error = Some(err);
            }
            continue;
        }

        let pack_dir = match compiled {
            Ok(pack_dir) => pack_dir,
            Err(err) => panic!("{}: compile failed at {level:?}:\n{err}", path.display()),
        };
        let pack = match load_pack(&pack_dir) {
            Ok(pack) => pack,
            Err(err) => panic!(
                "{}: load_pack failed at {level:?}: {err:?}",
                path.display()
            ),
        };
        let mut machine = Machine::new(pack);
        machine.chain_limit = spec.limit.unwrap_or(CHAIN_LIMIT);
        for (cond, value) in &spec.stubs {
            machine.stubs.insert(cond.clone(), *value);
        }

        let result = (|| -> Result<(), SimError> {
            machine.run_tag("minecraft:load")?;
            for action in &spec.actions {
                match action {
                    Action::Set(holder, obj, n) => machine.set_score(holder, obj, *n),
                    Action::Call(name) => {
                        machine.call(&format!("t:{name}"))?;
                    }
                    Action::Check(holder, obj, expected) => {
                        let actual = machine.score(holder, obj);
                        assert_eq!(
                            actual,
                            Some(*expected),
                            "{}: expected {holder} {obj} = {expected} at {level:?}, got {actual:?}",
                            path.display()
                        );
                    }
                }
            }
            Ok(())
        })();

        if let Some(kind) = &spec.sim_error {
            match (kind.as_str(), result) {
                ("chain-limit", Err(SimError::ChainLimit { .. })) => {}
                (_, other) => panic!(
                    "{}: expected sim-error `{kind}` at {level:?}, got {other:?}",
                    path.display()
                ),
            }
            continue;
        }
        if let Err(err) = result {
            panic!(
                "{}: simulation failed at {level:?}: {err:?}",
                path.display()
            );
        }

        for (holder, obj, expected) in &spec.expects {
            let actual = machine.score(holder, obj);
            assert_eq!(
                actual,
                Some(*expected),
                "{}: expected {holder} {obj} = {expected} at {level:?}",
                path.display()
            );
        }
    }
}

#[test]
fn programs() {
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
        run_program(&file);
    }
}

#[test]
fn array_hidden_write() {
    let source = r##"
#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

var a: [int; 4];

export fn main() {
    a[0] = 5;
    let x = a[0];
    run "function t:bump";
    let y = a[0];
    score("#x", "res") = x;
    score("#y", "res") = y;
}

export fn bump() {
    a[0] += 1;
}
"##;
    for level in LEVELS {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("main.sco"), source).unwrap();
        let (pack, _) = compile_dir(&src, "t", level).expect("hidden write compiles");
        for (path, text) in &pack.files {
            assert!(!text.contains('\u{1}'), "{}", path.display());
        }
        let pack_dir = tmp.path().join("pack");
        pack.write_to(&pack_dir).unwrap();
        let loaded = load_pack(&pack_dir).unwrap();
        let mut machine = Machine::new(loaded);
        machine.chain_limit = CHAIN_LIMIT;
        machine.run_tag("minecraft:load").expect("load tag");
        machine.call("t:main").expect("main");
        assert_eq!(machine.score("#x", "res"), Some(5), "{level:?}");
        assert_eq!(machine.score("#y", "res"), Some(6), "{level:?}");
        assert_eq!(machine.score("$a.a.0", "__t"), Some(6), "{level:?}");
    }
}

#[test]
fn loop_array_command_count() {
    let source = r##"
var a: [int; 8];

export fn main() {
    let n = score("#n", "res");
    var s = 0;
    for k in 0..n { s += a[k]; }
    score("#s", "res") = s;
}
"##;
    let mut counts = Vec::new();
    for n in 0..=3 {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("main.sco"), source).unwrap();
        let (pack, _) = compile_dir(&src, "t", OptLevel::O2).expect("loop compiles");
        for (path, text) in &pack.files {
            assert!(!text.contains('\u{1}'), "{}", path.display());
        }
        let pack_dir = tmp.path().join("pack");
        pack.write_to(&pack_dir).unwrap();
        let loaded = load_pack(&pack_dir).unwrap();
        let mut machine = Machine::new(loaded);
        machine.chain_limit = CHAIN_LIMIT;
        machine.run_tag("minecraft:load").expect("load tag");
        machine.set_score("#n", "res", n);
        let stats = machine.call("t:main").expect("main");
        assert_eq!(machine.score("#s", "res"), Some(0));
        counts.push(stats.commands);
    }
    // With n = 0 no iteration runs, so main costs 6 commands (1 for the call
    // itself, 3 setup lines, 1 failing entry test, 1 exit store). Each iteration
    // costs 6: 2 to store the index into macro storage, 1 for the loop test, 1 for
    // the macro call, and 2 macro-body lines (add the element to the sum, increment
    // the index). A loop that runs at all also costs 3 once: the entry's jump to
    // the loop and the index stored before the last, failing test.
    assert_eq!(counts, vec![6, 15, 21, 27], "n = 0..=3");
}

#[test]
fn example_sum_squares() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("sum_squares");
    let mut counts = Vec::new();
    for level in LEVELS {
        let (pack, _) = compile_dir(&src, "t", level).expect("sum_squares compiles");
        for (path, text) in &pack.files {
            assert!(!text.contains('\u{1}'), "{}", path.display());
        }
        let tmp = tempfile::tempdir().unwrap();
        let pack_dir = tmp.path().join("pack");
        pack.write_to(&pack_dir).unwrap();
        let loaded = load_pack(&pack_dir).unwrap();
        let mut machine = Machine::new(loaded);
        machine.chain_limit = CHAIN_LIMIT;
        machine.run_tag("minecraft:load").expect("load tag");
        let stats = machine.call("t:main").expect("main");
        assert_eq!(machine.score("#result", "test"), Some(285), "{level:?}");
        counts.push(stats.commands);
    }
    println!(
        "sum_squares commands: O0={}, O1={}, O2={}",
        counts[0], counts[1], counts[2]
    );
    assert!(
        counts[2] <= counts[1] && counts[1] <= counts[0],
        "expected commands(O2) <= commands(O1) <= commands(O0), got O0={}, O1={}, O2={}",
        counts[0],
        counts[1],
        counts[2]
    );
}
