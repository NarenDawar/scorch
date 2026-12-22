use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use scorch_cli::{OptLevel, compile_dir};
use scorch_mc::server::McServer;
use scorch_mc::tools_dir;
use scorch_sim::machine::Machine;
use scorch_sim::pack::load_pack;

static SERVER_LOCK: Mutex<()> = Mutex::new(());

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

/// Starts the server after removing packs these tests installed earlier: they
/// stay in the world, and two packs sharing a namespace (`demo`) shadow each other.
fn start_clean_server() -> McServer {
    let datapacks = tools_dir().join("server").join("world").join("datapacks");
    if let Ok(entries) = fs::read_dir(&datapacks) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let ours = ["scorch_e2e_", "scorch_p_", "scorch_b_"]
                .iter()
                .any(|p| name.starts_with(p))
                || name == "scorch_ref";
            if ours {
                fs::remove_dir_all(entry.path()).expect("remove stale pack");
            }
        }
    }
    McServer::start(&tools_dir()).expect("start server")
}

/// Removes a pack's own objective. Array contents live there and persist in the
/// world by design, while the simulator always starts empty.
fn forget_scores(server: &mut McServer, objective: &str) {
    server
        .cmd(&format!("scoreboard objectives remove {objective}"))
        .expect("remove objective");
}

fn pack_for(src: &Path, ns: &str) -> (PathBuf, tempfile::TempDir) {
    let (pack, _) = compile_dir(src, ns, OptLevel::O0).expect("compile");
    let tmp = tempfile::tempdir().unwrap();
    let pack_dir = tmp.path().join("pack");
    pack.write_to(&pack_dir).expect("write pack");
    (pack_dir, tmp)
}

fn sim_pack(pack_dir: &Path, call: &str) -> Machine {
    let loaded = load_pack(pack_dir).expect("load pack");
    let mut machine = Machine::new(loaded);
    machine.run_tag("minecraft:load").expect("load tag");
    machine.call(call).expect("call");
    machine
}

#[test]
#[ignore]
fn sum_squares_agrees_with_real_game() {
    let _guard = SERVER_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let src = workspace_root().join("examples").join("sum_squares");
    let (pack_dir, _tmp) = pack_for(&src, "demo");

    let machine = sim_pack(&pack_dir, "demo:main");
    let sim_value = machine.score("#result", "test");
    assert_eq!(sim_value, Some(285));

    let mut server = start_clean_server();
    server
        .install_pack(&pack_dir, "scorch_e2e_sum_squares")
        .expect("install pack");
    server.cmd("function demo:main").expect("run main");
    let game_value = server.get_score("#result", "test").expect("get score");
    server.stop().expect("stop server");
    assert_eq!(game_value, Some(285));
    assert_eq!(game_value, sim_value);
}

fn parse_score(value: &str, trimmed: &str) -> (String, String, i32) {
    let parts: Vec<&str> = value.split_whitespace().collect();
    assert_eq!(parts.len(), 4, "bad score header: {trimmed}");
    assert_eq!(parts[2], "=", "bad score header: {trimmed}");
    (
        parts[0].to_string(),
        parts[1].to_string(),
        parts[3].parse().expect("score value"),
    )
}

fn parse_expects(path: &Path) -> Vec<(String, String, i32)> {
    let text = fs::read_to_string(path).expect("read program");
    let mut expects = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(value) = trimmed.strip_prefix("// expect:") else {
            continue;
        };
        expects.push(parse_score(value, trimmed));
    }
    expects
}

enum Action {
    Set(String, String, i32),
    Call(String),
    Check(String, String, i32),
}

#[derive(Default)]
struct ProgramSpec {
    actions: Vec<Action>,
    expects: Vec<(String, String, i32)>,
    limit: Option<u64>,
}

impl ProgramSpec {
    fn with_objective(self, from: &str, to: &str) -> ProgramSpec {
        let map = |obj: String| if obj == from { to.to_string() } else { obj };
        ProgramSpec {
            actions: self
                .actions
                .into_iter()
                .map(|action| match action {
                    Action::Set(h, o, n) => Action::Set(h, map(o), n),
                    Action::Check(h, o, n) => Action::Check(h, map(o), n),
                    call => call,
                })
                .collect(),
            expects: self
                .expects
                .into_iter()
                .map(|(h, o, n)| (h, map(o), n))
                .collect(),
            limit: self.limit,
        }
    }
}

fn parse_program_spec(path: &Path) -> ProgramSpec {
    let text = fs::read_to_string(path).expect("read program");
    let mut spec = ProgramSpec::default();
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("// ") else {
            continue;
        };
        if let Some(value) = rest.strip_prefix("set:") {
            let (holder, obj, n) = parse_score(value, trimmed);
            spec.actions.push(Action::Set(holder, obj, n));
        } else if let Some(value) = rest.strip_prefix("call:") {
            spec.actions.push(Action::Call(value.trim().to_string()));
        } else if let Some(value) = rest.strip_prefix("check:") {
            let (holder, obj, n) = parse_score(value, trimmed);
            spec.actions.push(Action::Check(holder, obj, n));
        } else if let Some(value) = rest.strip_prefix("expect:") {
            spec.expects.push(parse_score(value, trimmed));
        } else if let Some(value) = rest.strip_prefix("limit:") {
            assert!(spec.limit.is_none(), "duplicate limit header: {trimmed}");
            spec.limit = Some(
                value
                    .trim()
                    .parse()
                    .unwrap_or_else(|_| panic!("bad limit header: {trimmed}")),
            );
        }
    }
    spec
}

#[test]
#[ignore]
fn arith_agrees_with_real_game() {
    let _guard = SERVER_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let program = workspace_root()
        .join("crates")
        .join("scorch-cli")
        .join("tests")
        .join("programs")
        .join("arith.sco");
    let src_tmp = tempfile::tempdir().unwrap();
    let src = src_tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();
    fs::copy(&program, src.join("arith.sco")).unwrap();
    let (pack_dir, _tmp) = pack_for(&src, "demo");

    let expects = parse_expects(&program);
    assert!(!expects.is_empty());

    let machine = sim_pack(&pack_dir, "demo:main");

    let mut server = start_clean_server();
    server
        .install_pack(&pack_dir, "scorch_e2e_arith")
        .expect("install pack");
    server.cmd("function demo:main").expect("run main");

    for (holder, obj, expected) in &expects {
        let sim = machine.score(holder, obj);
        let game = server.get_score(holder, obj).expect("get score");
        assert_eq!(sim, Some(*expected), "sim {holder} {obj}");
        assert_eq!(game, Some(*expected), "game {holder} {obj}");
        assert_eq!(game, sim, "game/sim {holder} {obj}");
    }
    server.stop().expect("stop server");
}

fn assert_score(
    server: &mut McServer,
    machine: &Machine,
    holder: &str,
    obj: &str,
    expected: i32,
    label: &str,
) {
    let sim = machine.score(holder, obj);
    let game = server.get_score(holder, obj).expect("get score");
    assert_eq!(sim, Some(expected), "{label}: sim {holder} {obj}");
    assert_eq!(game, Some(expected), "{label}: game {holder} {obj}");
    assert_eq!(game, sim, "{label}: game/sim {holder} {obj}");
}

fn run_program_actions(
    server: &mut McServer,
    machine: &mut Machine,
    ns: &str,
    spec: &ProgramSpec,
    label: &str,
) {
    for (holder, obj, _) in &spec.expects {
        server
            .cmd(&format!("scoreboard players reset {holder} {obj}"))
            .unwrap();
    }
    for action in &spec.actions {
        if let Action::Check(holder, obj, _) = action {
            server
                .cmd(&format!("scoreboard players reset {holder} {obj}"))
                .unwrap();
        }
    }
    for action in &spec.actions {
        match action {
            Action::Set(holder, obj, value) => {
                machine.set_score(holder, obj, *value);
                server
                    .cmd(&format!("scoreboard objectives add {obj} dummy"))
                    .unwrap();
                server
                    .cmd(&format!("scoreboard players set {holder} {obj} {value}"))
                    .unwrap();
            }
            Action::Call(name) => {
                machine.call(&format!("{ns}:{name}")).expect("sim call");
                server
                    .cmd(&format!("function {ns}:{name}"))
                    .expect("run in game");
            }
            Action::Check(holder, obj, expected) => {
                assert_score(server, machine, holder, obj, *expected, label);
            }
        }
    }
}

fn parse_score_file(path: &Path) -> Vec<(String, String, i32)> {
    let text = fs::read_to_string(path).expect("read scores");
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let parts: Vec<&str> = l.split_whitespace().collect();
            assert_eq!(parts.len(), 4, "bad score line: {l}");
            (parts[0].to_string(), parts[1].to_string(), parts[3].parse().unwrap())
        })
        .collect()
}

fn write_pack(src: &Path, ns: &str, level: OptLevel, dir: &Path) -> PathBuf {
    let (pack, _) = compile_dir(src, ns, level).expect("compile");
    let pack_dir = dir.join(ns);
    pack.write_to(&pack_dir).expect("write pack");
    pack_dir
}

/// Seeds inputs, clears expected holders, runs `call` in the game, and checks
/// every expected score against the simulator and the expected value.
fn check_game_run(
    server: &mut McServer,
    pack_dir: &Path,
    call: &str,
    inputs: &[(String, String, i32)],
    expects: &[(String, String, i32)],
    label: &str,
) {
    let loaded = load_pack(pack_dir).expect("load pack");
    let mut machine = Machine::new(loaded);
    machine.run_tag("minecraft:load").expect("load tag");
    for (holder, obj, value) in inputs {
        machine.set_score(holder, obj, *value);
    }
    machine.call(call).expect("sim call");

    for (holder, obj, value) in inputs {
        server.cmd(&format!("scoreboard objectives add {obj} dummy")).unwrap();
        server
            .cmd(&format!("scoreboard players set {holder} {obj} {value}"))
            .unwrap();
    }
    for (holder, obj, _) in expects {
        server.cmd(&format!("scoreboard players reset {holder} {obj}")).unwrap();
    }
    server.cmd(&format!("function {call}")).expect("run in game");
    for (holder, obj, expected) in expects {
        let sim = machine.score(holder, obj);
        let game = server.get_score(holder, obj).expect("get score");
        assert_eq!(sim, Some(*expected), "{label}: sim {holder} {obj}");
        assert_eq!(game, Some(*expected), "{label}: game {holder} {obj}");
    }
}

#[test]
#[ignore]
fn o2_programs_and_benches_agree_with_real_game() {
    let _guard = SERVER_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let root = workspace_root();
    let tmp = tempfile::tempdir().unwrap();
    let mut server = start_clean_server();

    let programs = root.join("crates").join("scorch-cli").join("tests").join("programs");
    let mut entries: Vec<PathBuf> = fs::read_dir(&programs)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "sco"))
        .collect();
    entries.sort();
    let mut ran = 0;
    for program in entries {
        let text = fs::read_to_string(&program).unwrap();
        let spec = parse_program_spec(&program);
        let has_check = spec
            .actions
            .iter()
            .any(|action| matches!(action, Action::Check(..)));
        // test_stub relies on simulator entity stubs; error and sim-error
        // programs have nothing to check; runaway expects the chain limit.
        if (spec.expects.is_empty() && !has_check) || text.contains("// stub:") {
            continue;
        }
        let stem = program.file_stem().unwrap().to_str().unwrap().to_string();
        let src = tmp.path().join("src").join(&stem);
        fs::create_dir_all(&src).unwrap();
        let ns = format!("p_{stem}");
        // Programs that call their own functions by name use the e2e namespace `t`.
        let source = text.replace("function t:", &format!("function {ns}:"));
        fs::write(src.join(format!("{stem}.sco")), source).unwrap();
        // Headers name the e2e namespace's objective (`__t`); here it is `__<ns>`.
        let spec = spec.with_objective("__t", &format!("__{ns}"));
        let pack_dir = write_pack(&src, &ns, OptLevel::O2, tmp.path());
        forget_scores(&mut server, &format!("__{ns}"));
        server
            .install_pack(&pack_dir, &format!("scorch_{ns}"))
            .expect("install");
        let loaded = load_pack(&pack_dir).expect("load pack");
        let mut machine = Machine::new(loaded);
        if let Some(limit) = spec.limit {
            machine.chain_limit = limit;
            server
                .cmd(&format!("gamerule max_command_sequence_length {limit}"))
                .unwrap();
        }
        machine.run_tag("minecraft:load").expect("load tag");
        run_program_actions(&mut server, &mut machine, &ns, &spec, &stem);
        if spec.limit.is_some() {
            server
                .cmd("gamerule max_command_sequence_length 65536")
                .unwrap();
            machine.chain_limit = 65_536;
        }
        for (holder, obj, expected) in &spec.expects {
            assert_score(&mut server, &machine, holder, obj, *expected, &stem);
        }
        ran += 1;
    }
    assert!(ran >= 10, "only {ran} programs ran");

    let bench = root.join("bench");
    let mut names: Vec<String> = fs::read_dir(&bench)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .map(|p| p.file_name().unwrap().to_str().unwrap().to_string())
        .collect();
    names.sort();
    assert!(!names.is_empty());
    let mut packs = Vec::new();
    for name in &names {
        let pack_dir = write_pack(&bench.join(name), name, OptLevel::O2, tmp.path());
        forget_scores(&mut server, &format!("__{name}"));
        server.copy_pack(&pack_dir, &format!("scorch_b_{name}")).expect("copy");
        packs.push(pack_dir);
    }
    server.reload().expect("reload");
    for (name, pack_dir) in names.iter().zip(&packs) {
        let dir = bench.join(name);
        let inputs = parse_score_file(&dir.join("inputs.txt"));
        let expects = parse_score_file(&dir.join("expect.txt"));
        check_game_run(
            &mut server,
            pack_dir,
            &format!("{name}:main"),
            &inputs,
            &expects,
            &format!("{name} O2"),
        );
        // All reference packs share the `ref` namespace: install one at a time.
        forget_scores(&mut server, "ref");
        server.install_pack(&dir.join("ref"), "scorch_ref").expect("install ref");
        check_game_run(
            &mut server,
            &dir.join("ref"),
            "ref:main",
            &inputs,
            &expects,
            &format!("{name} ref"),
        );
    }
    server.stop().expect("stop server");
}
