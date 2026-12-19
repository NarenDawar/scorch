use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use scorch_sim::machine::Machine;
use scorch_sim::pack::{Pack, load_pack};

use crate::{OptLevel, compile_dir};

const CHAIN_LIMIT: u64 = 10_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchRow {
    pub name: String,
    pub ref_cmds: u64,
    pub o0: u64,
    pub o2: u64,
    pub ref_files: usize,
    pub ref_lines: usize,
    pub o2_files: usize,
    pub o2_lines: usize,
}

struct Score {
    holder: String,
    obj: String,
    value: i32,
}

pub fn run_bench(dir: &Path) -> Result<Vec<BenchRow>, String> {
    let entries = fs::read_dir(dir)
        .map_err(|err| format!("cannot read bench directory {}: {err}", dir.display()))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry
            .map_err(|err| format!("cannot read bench directory {}: {err}", dir.display()))?;
        let path = entry.path();
        if path.is_dir()
            && let Some(name) = path.file_name().and_then(|name| name.to_str())
        {
            names.push(name.to_string());
        }
    }
    names.sort();

    let mut rows = Vec::new();
    for name in names {
        let bench_dir = dir.join(&name);
        let inputs = parse_scores(&bench_dir.join("inputs.txt"), &name)?;
        let expects = parse_scores(&bench_dir.join("expect.txt"), &name)?;

        let ref_pack = load_pack(&bench_dir.join("ref"))
            .map_err(|err| format!("{name} ref: load pack: {err:?}"))?;
        let (ref_cmds, ref_files, ref_lines) =
            run_pack(ref_pack, "ref:main", &inputs, &expects, &name, "ref")?;

        let tmp = TempDir::new()
            .map_err(|err| format!("{name}: create temporary directory: {err}"))?;
        let (o0, _, _) = compile_and_run(
            &bench_dir,
            &name,
            OptLevel::O0,
            &tmp.path().join("o0"),
            &inputs,
            &expects,
            "O0",
        )?;
        let (o2, o2_files, o2_lines) = compile_and_run(
            &bench_dir,
            &name,
            OptLevel::O2,
            &tmp.path().join("o2"),
            &inputs,
            &expects,
            "O2",
        )?;

        rows.push(BenchRow {
            name,
            ref_cmds,
            o0,
            o2,
            ref_files,
            ref_lines,
            o2_files,
            o2_lines,
        });
    }
    Ok(rows)
}

fn compile_and_run(
    src_dir: &Path,
    ns: &str,
    level: OptLevel,
    pack_dir: &Path,
    inputs: &[Score],
    expects: &[Score],
    flavor: &str,
) -> Result<(u64, usize, usize), String> {
    let (pack, _) = compile_dir(src_dir, ns, level)
        .map_err(|diags| format!("{ns} {flavor}: compile failed:\n{diags}"))?;
    pack.write_to(pack_dir)
        .map_err(|err| format!("{ns} {flavor}: write pack: {err}"))?;
    let loaded = load_pack(pack_dir)
        .map_err(|err| format!("{ns} {flavor}: load pack: {err:?}"))?;
    run_pack(loaded, &format!("{ns}:main"), inputs, expects, ns, flavor)
}

fn run_pack(
    pack: Pack,
    entry: &str,
    inputs: &[Score],
    expects: &[Score],
    name: &str,
    flavor: &str,
) -> Result<(u64, usize, usize), String> {
    let files = pack.functions.len();
    let lines: usize = pack.functions.values().map(Vec::len).sum();
    let has_load = pack.tags.contains_key("minecraft:load");

    let mut machine = Machine::new(pack);
    machine.chain_limit = CHAIN_LIMIT;
    if has_load {
        machine
            .run_tag("minecraft:load")
            .map_err(|err| format!("{name} {flavor}: load tag: {err:?}"))?;
    }
    machine.set_score("__init", "bench", 0);
    for score in inputs {
        machine.set_score(&score.holder, &score.obj, score.value);
    }
    let stats = machine
        .call(entry)
        .map_err(|err| format!("{name} {flavor}: call {entry}: {err:?}"))?;
    for expect in expects {
        let got = machine.score(&expect.holder, &expect.obj);
        if got != Some(expect.value) {
            return Err(format!(
                "{name} {flavor}: expected {} {} = {}, got {got:?}",
                expect.holder, expect.obj, expect.value
            ));
        }
    }
    Ok((stats.commands, files, lines))
}

fn parse_scores(path: &Path, name: &str) -> Result<Vec<Score>, String> {
    let text = fs::read_to_string(path)
        .map_err(|err| format!("{name}: cannot read {}: {err}", path.display()))?;
    let mut scores = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() != 4 || parts[2] != "=" {
            return Err(format!(
                "{name}: bad score line {}:{} `{trimmed}`",
                path.display(),
                index + 1
            ));
        }
        let value = parts[3].parse::<i32>().map_err(|_| {
            format!(
                "{name}: bad integer in {}:{} `{trimmed}`",
                path.display(),
                index + 1
            )
        })?;
        scores.push(Score {
            holder: parts[0].to_string(),
            obj: parts[1].to_string(),
            value,
        });
    }
    Ok(scores)
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> io::Result<Self> {
        let base = std::env::temp_dir();
        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for attempt in 0..100u32 {
            let path = base.join(format!("scorch-bench-{pid}-{nanos}-{attempt}"));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not create a unique temporary directory",
        ))
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
