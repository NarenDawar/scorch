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

    let mut server = McServer::start(&tools_dir()).expect("start server");
    server
        .install_pack(&pack_dir, "scorch_e2e_sum_squares")
        .expect("install pack");
    server.cmd("function demo:main").expect("run main");
    let game_value = server.get_score("#result", "test").expect("get score");
    server.stop().expect("stop server");
    assert_eq!(game_value, Some(285));
    assert_eq!(game_value, sim_value);
}

fn parse_expects(path: &Path) -> Vec<(String, String, i32)> {
    let text = fs::read_to_string(path).expect("read program");
    let mut expects = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(value) = trimmed.strip_prefix("// expect:") else {
            continue;
        };
        let parts: Vec<&str> = value.split_whitespace().collect();
        assert_eq!(parts.len(), 4, "bad expect header: {trimmed}");
        assert_eq!(parts[2], "=", "bad expect header: {trimmed}");
        expects.push((
            parts[0].to_string(),
            parts[1].to_string(),
            parts[3].parse().expect("expect value"),
        ));
    }
    expects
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

    let mut server = McServer::start(&tools_dir()).expect("start server");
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
