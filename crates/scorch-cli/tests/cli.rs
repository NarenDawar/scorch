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
    let err = match scorch_cli::compile_dir(&src, "Bad", scorch_cli::OptLevel::O0) {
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
    assert!(stderr.contains("E0218"), "{stderr}");
    assert!(stderr.contains("main.sco"), "{stderr}");
}

#[test]
fn diagnostic_help_rendered() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write_src(
        &src,
        "main.sco",
        "fn f() -> int { let total = 1; return totl; }\n",
    );
    let output = scorch()
        .arg("build")
        .arg(&src)
        .arg("-o")
        .arg(tmp.path().join("pack"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("E0201"), "{stderr}");
    assert!(stderr.contains("did you mean `total`?"), "{stderr}");
    assert!(stderr.contains("Help:"), "{stderr}");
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
    for level in ["-O0", "-O1", "-O2"] {
        let output = scorch()
            .arg("build")
            .arg(&src)
            .arg("-o")
            .arg(&out)
            .arg(level)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{level}: stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn collect_mcfunction(dir: &Path, out: &mut Vec<String>) {
    if !dir.is_dir() {
        return;
    }
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_mcfunction(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("mcfunction") {
            out.push(fs::read_to_string(path).unwrap());
        }
    }
}

#[test]
fn build_default_is_o2() {
    let tmp = tempfile::tempdir().unwrap();
    let example = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("sum_squares");
    let text = fs::read_to_string(example.join("main.sco")).expect("example source");
    let text = text.replace(
        "sum_squares(10)",
        "sum_squares(score(\"#n\", \"test\"))",
    );
    let src = tmp.path().join("sum_squares");
    write_src(&src, "main.sco", &text);
    let out = tmp.path().join("pack");
    let output = scorch()
        .arg("build")
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut texts = Vec::new();
    collect_mcfunction(
        &out.join("data").join("sum_squares").join("function"),
        &mut texts,
    );
    assert!(!texts.is_empty());
    let mut saw_register = false;
    for text in &texts {
        for token in text.split_whitespace() {
            if token.starts_with("$f") && token.contains(".v") {
                panic!("O2 build still has SSA value holder `{token}`:\n{text}");
            }
            if token.starts_with("$f") && token.contains(".r") {
                saw_register = true;
            }
        }
    }
    assert!(
        saw_register,
        "expected `$f<id>.r<k>` registers in O2 output"
    );
}

#[test]
fn run_set_presets_score() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write_src(
        &src,
        "main.sco",
        "#[load]\nfn init() { run \"scoreboard objectives add x dummy\"; }\nexport fn main() -> int { return score(\"#in\", \"x\") * 2; }\n",
    );
    let output = scorch()
        .arg("run")
        .arg(&src)
        .arg("main")
        .arg("--ns")
        .arg("demo")
        .arg("--set")
        .arg("#in x=21")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("result: 42"), "{stdout}");
}

#[test]
fn bad_opt_level_exits_2() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write_src(&src, "main.sco", "export fn main() {}\n");
    for cmd in ["build", "run"] {
        let mut c = scorch();
        c.arg(cmd).arg(&src);
        if cmd == "build" {
            c.arg("-o").arg(tmp.path().join("pack"));
        } else {
            c.arg("main");
        }
        let output = c.arg("-O3").output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{cmd}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("unknown optimization level -O3"),
            "{cmd}: {stderr}"
        );
    }
}

#[test]
fn bench_all_outputs_match() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("bench");
    let rows = scorch_cli::bench::run_bench(&dir).expect("benchmarks pass");
    assert_eq!(rows.len(), 12, "expected 12 benchmarks");
    for row in &rows {
        assert!(
            row.o2 < row.o0,
            "{}: O2 commands {} not less than O0 commands {}",
            row.name,
            row.o2,
            row.o0
        );
    }
    println!("name | ref | O0 | O2 | O2/ref | ref files/lines | O2 files/lines");
    for row in &rows {
        let ratio = if row.ref_cmds == 0 {
            "inf".to_string()
        } else {
            format!("{:.2}", row.o2 as f64 / row.ref_cmds as f64)
        };
        println!(
            "{} | {} | {} | {} | {} | {}/{} | {}/{}",
            row.name,
            row.ref_cmds,
            row.o0,
            row.o2,
            ratio,
            row.ref_files,
            row.ref_lines,
            row.o2_files,
            row.o2_lines
        );
    }
}

#[test]
fn explain_shows_passes() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write_src(
        &src,
        "main.sco",
        "export fn main() {\n    if 1 > 2 {\n        score(\"#a\", \"res\") = 1;\n    }\n}\n",
    );
    let output = scorch()
        .arg("explain")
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
    assert!(stdout.contains("== source =="), "{stdout}");
    assert!(stdout.contains("== ir =="), "{stdout}");
    assert!(stdout.contains("== after sccp =="), "{stdout}");
    assert!(stdout.contains("== files =="), "{stdout}");
    assert!(stdout.contains("static cost"), "{stdout}");
}
