use std::fs;
use std::path::Path;
use std::process::Command;

fn scorch() -> Command {
    Command::new(env!("CARGO_BIN_EXE_scorch"))
}

fn write_src(dir: &Path, name: &str, text: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(name), text).unwrap();
}

#[test]
fn build_writes_pack() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write_src(&src, "main.sco", "export fn main() -> int { return 42; }\n");
    let out = tmp.path().join("pack");
    let output = scorch()
        .arg("build")
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .arg("--ns")
        .arg("demo")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(out.join("pack.mcmeta").is_file());
    assert!(out.join("data/demo/function/main.mcfunction").is_file());
    let load = out.join("data/minecraft/tags/function/load.json");
    assert!(load.is_file());
    let text = fs::read_to_string(&load).unwrap();
    assert!(text.contains("\"demo:__/load\""), "{text}");
    let pack = scorch_sim::pack::load_pack(&out).unwrap();
    assert!(pack.functions.contains_key("demo:main"));
    assert!(pack.tags.contains_key("minecraft:load"));
}

#[test]
fn bad_namespace_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write_src(&src, "main.sco", "export fn main() {}\n");
    let err = match scorch_cli::compile_dir(&src, "Bad") {
        Ok(_) => panic!("expected namespace error"),
        Err(err) => err,
    };
    assert!(err.contains("E0301"), "{err}");

    let output = scorch()
        .arg("build")
        .arg(&src)
        .arg("-o")
        .arg(tmp.path().join("pack"))
        .arg("--ns")
        .arg("Bad")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("E0301"));
}

#[test]
fn run_reports_result_and_count() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write_src(&src, "main.sco", "export fn main() -> int { return 42; }\n");
    let output = scorch()
        .arg("run")
        .arg(&src)
        .arg("main")
        .arg("--ns")
        .arg("demo")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("result: 42"), "{stdout}");
    assert!(
        stdout.lines().any(|line| line.starts_with("commands:")),
        "{stdout}"
    );
}

#[test]
fn diagnostics_rendered() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write_src(&src, "main.sco", "fn f() -> int { return true; }\n");
    let output = scorch()
        .arg("build")
        .arg(&src)
        .arg("-o")
        .arg(tmp.path().join("pack"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("E0203"), "{stderr}");
    assert!(stderr.contains("main.sco"), "{stderr}");
}

#[test]
fn dot_path_derives_default_namespace() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("demo_src");
    write_src(&src, "main.sco", "export fn main() -> int { return 42; }\n");
    let out = tmp.path().join("pack");
    let build = scorch()
        .current_dir(&src)
        .arg("build")
        .arg(".")
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(out.join("data/demo_src/function/main.mcfunction").is_file());
    let run = scorch()
        .current_dir(&src)
        .arg("run")
        .arg(".")
        .arg("main")
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(
        String::from_utf8_lossy(&run.stdout).contains("result: 42"),
        "{}",
        String::from_utf8_lossy(&run.stdout)
    );
}

#[test]
fn deep_inputs_build() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    let mut text = String::from("export fn main() {\n    var x = 0;\n");
    for _ in 0..1000 {
        text.push_str("    if x > 0 { x -= 1; }\n");
    }
    text.push_str("    let y = 1");
    for _ in 0..999 {
        text.push_str(" + 1");
    }
    text.push_str(";\n}\n");
    write_src(&src, "main.sco", &text);
    let out = tmp.path().join("pack");
    let output = scorch()
        .arg("build")
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .arg("--ns")
        .arg("demo")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(out.join("data/demo/function/main.mcfunction").is_file());
}

#[test]
fn opt_levels() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write_src(&src, "main.sco", "export fn main() {}\n");
    let out = tmp.path().join("pack");
    let ok = scorch()
        .arg("build")
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .arg("-O0")
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    for level in ["-O1", "-O2"] {
        let output = scorch()
            .arg("build")
            .arg(&src)
            .arg("-o")
            .arg(&out)
            .arg(level)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{level}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("not yet implemented"),
            "{level}"
        );
    }
}
