use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Args, Parser, Subcommand};
use scorch_cli::{OptLevel, compile_dir};
use scorch_sim::SimError;
use scorch_sim::machine::Machine;
use scorch_sim::pack::load_pack;

#[derive(Parser)]
#[command(name = "scorch", version, about = "Scorch compiler and simulator")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Compile a source directory into a datapack
    Build(BuildArgs),
    /// Compile and simulate one function
    Run(RunArgs),
    /// Show source, IR passes, and emitted files for one function
    Explain(ExplainArgs),
    /// Run the benchmark suite
    Bench(BenchArgs),
}

#[derive(Args)]
struct BuildArgs {
    /// Source directory
    src: PathBuf,
    /// Output datapack directory
    #[arg(short = 'o', long = "output", value_name = "OUT")]
    out: PathBuf,
    /// Datapack namespace
    #[arg(long, value_name = "NS")]
    ns: Option<String>,
    /// Optimization level (0, 1, or 2)
    #[arg(short = 'O', default_value = "2", value_name = "LEVEL")]
    opt_level: String,
}

#[derive(Args)]
struct RunArgs {
    /// Source directory
    src: PathBuf,
    /// Exported function to call
    func: String,
    /// Datapack namespace
    #[arg(long, value_name = "NS")]
    ns: Option<String>,
    /// Optimization level (0, 1, or 2)
    #[arg(short = 'O', default_value = "2", value_name = "LEVEL")]
    opt_level: String,
    /// Stub a raw condition: "<cond>=true|false"
    #[arg(long = "stub", value_name = "COND=BOOL")]
    stubs: Vec<String>,
    /// Preset a score: "<holder> <obj>=<n>"
    #[arg(long = "set", value_name = "SCORE")]
    sets: Vec<String>,
}

#[derive(Args)]
struct BenchArgs {
    /// Benchmarks directory
    #[arg(default_value = "bench")]
    dir: PathBuf,
    /// Reserved comparison mode
    #[arg(long)]
    compare: bool,
}

#[derive(Args)]
struct ExplainArgs {
    /// Source directory
    src: PathBuf,
    /// Function to explain
    func: String,
    /// Datapack namespace
    #[arg(long, value_name = "NS")]
    ns: Option<String>,
    /// Optimization level (0, 1, or 2)
    #[arg(short = 'O', default_value = "2", value_name = "LEVEL")]
    opt_level: String,
}

fn main() -> ExitCode {
    match std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(run_cli)
    {
        Ok(handle) => match handle.join() {
            Ok(code) => code,
            Err(_) => ExitCode::from(1),
        },
        Err(err) => {
            eprintln!("failed to spawn worker thread: {err}");
            ExitCode::from(1)
        }
    }
}

fn run_cli() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Build(args) => cmd_build(args),
        Command::Run(args) => cmd_run(args),
        Command::Explain(args) => cmd_explain(args),
        Command::Bench(args) => cmd_bench(args),
    }
}

fn cmd_build(args: BuildArgs) -> ExitCode {
    let level = match check_opt_level(&args.opt_level) {
        Ok(level) => level,
        Err(code) => return code,
    };
    let src = fs::canonicalize(&args.src).unwrap_or(args.src);
    let ns = args.ns.unwrap_or_else(|| default_namespace(&src));
    let (pack, _) = match compile_dir(&src, &ns, level) {
        Ok(result) => result,
        Err(diags) => return report_diagnostics(&diags),
    };
    if let Err(err) = pack.write_to(&args.out) {
        eprintln!("failed to write datapack to {}: {err}", args.out.display());
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn cmd_run(args: RunArgs) -> ExitCode {
    let level = match check_opt_level(&args.opt_level) {
        Ok(level) => level,
        Err(code) => return code,
    };
    let src = fs::canonicalize(&args.src).unwrap_or(args.src);
    let ns = args.ns.unwrap_or_else(|| default_namespace(&src));
    let (pack, _) = match compile_dir(&src, &ns, level) {
        Ok(result) => result,
        Err(diags) => return report_diagnostics(&diags),
    };

    let mut stubs = Vec::new();
    for spec in &args.stubs {
        match parse_stub(spec) {
            Ok(pair) => stubs.push(pair),
            Err(msg) => {
                eprintln!("{msg}");
                return ExitCode::from(1);
            }
        }
    }
    let mut sets = Vec::new();
    for spec in &args.sets {
        match parse_set(spec) {
            Ok(triple) => sets.push(triple),
            Err(msg) => {
                eprintln!("{msg}");
                return ExitCode::from(1);
            }
        }
    }

    let temp = match TempDir::new() {
        Ok(temp) => temp,
        Err(err) => {
            eprintln!("failed to create temporary directory: {err}");
            return ExitCode::from(1);
        }
    };
    if let Err(err) = pack.write_to(temp.path()) {
        eprintln!("failed to write temporary datapack: {err}");
        return ExitCode::from(1);
    }
    let loaded = match load_pack(temp.path()) {
        Ok(loaded) => loaded,
        Err(err) => return report_sim_error(&err),
    };

    let mut machine = Machine::new(loaded);
    for (cond, value) in stubs {
        machine.stubs.insert(cond, value);
    }
    if let Err(err) = machine.run_tag("minecraft:load") {
        return report_sim_error(&err);
    }
    for (holder, obj, value) in sets {
        machine.set_score(&holder, &obj, value);
    }
    let stats = match machine.call(&format!("{ns}:{}", args.func)) {
        Ok(stats) => stats,
        Err(err) => return report_sim_error(&err),
    };

    let objective = format!("__{ns}");
    let ret_holder = format!("${}.ret", args.func);
    if let Some(value) = machine.score(&ret_holder, &objective) {
        println!("result: {value}");
    }
    println!("commands: {}", stats.commands);
    for line in &machine.raw_log {
        println!("raw: {line}");
    }
    ExitCode::SUCCESS
}

fn cmd_explain(args: ExplainArgs) -> ExitCode {
    let level = match check_opt_level(&args.opt_level) {
        Ok(level) => level,
        Err(code) => return code,
    };
    let src = fs::canonicalize(&args.src).unwrap_or(args.src);
    let ns = args.ns.unwrap_or_else(|| default_namespace(&src));
    match scorch_cli::explain::explain(&src, &args.func, &ns, level) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(msg) => {
            eprint!("{msg}");
            if !msg.ends_with('\n') {
                eprintln!();
            }
            ExitCode::from(1)
        }
    }
}

fn cmd_bench(args: BenchArgs) -> ExitCode {
    let _ = args.compare;
    let rows = match scorch_cli::bench::run_bench(&args.dir) {
        Ok(rows) => rows,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(1);
        }
    };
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
    ExitCode::SUCCESS
}

fn check_opt_level(level: &str) -> Result<OptLevel, ExitCode> {
    match level {
        "0" => Ok(OptLevel::O0),
        "1" => Ok(OptLevel::O1),
        "2" => Ok(OptLevel::O2),
        other => {
            eprintln!("unknown optimization level -O{other}");
            Err(ExitCode::from(2))
        }
    }
}

fn default_namespace(src: &Path) -> String {
    let raw = src
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    raw.to_lowercase()
        .chars()
        .map(|ch| {
            if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

fn parse_set(spec: &str) -> Result<(String, String, i32), String> {
    let Some((left, value)) = spec.rsplit_once('=') else {
        return Err(format!(
            "invalid set `{spec}`: expected <holder> <obj>=<n>"
        ));
    };
    let value: i32 = value
        .parse()
        .map_err(|_| format!("invalid set `{spec}`: invalid integer `{value}`"))?;
    let parts: Vec<&str> = left.split_whitespace().collect();
    let [holder, obj] = parts.as_slice() else {
        return Err(format!(
            "invalid set `{spec}`: expected <holder> <obj>=<n>"
        ));
    };
    Ok((holder.to_string(), obj.to_string(), value))
}

fn parse_stub(spec: &str) -> Result<(String, bool), String> {
    let Some((cond, value)) = spec.rsplit_once('=') else {
        return Err(format!("invalid stub `{spec}`: expected <cond>=true|false"));
    };
    let value = match value {
        "true" => true,
        "false" => false,
        _ => return Err(format!("invalid stub `{spec}`: expected true or false")),
    };
    Ok((cond.to_string(), value))
}

fn report_diagnostics(diags: &str) -> ExitCode {
    eprint!("{diags}");
    if !diags.ends_with('\n') {
        eprintln!();
    }
    ExitCode::from(1)
}

fn report_sim_error(err: &SimError) -> ExitCode {
    let message = match err {
        SimError::ChainLimit { function } => {
            format!("chain limit exceeded in {function}")
        }
        SimError::UnknownFunction(name) => format!("unknown function `{name}`"),
        SimError::UnstubbedCondition(cond) => format!("unstubbed condition `{cond}`"),
        SimError::MissingObjective(obj) => format!("missing objective `{obj}`"),
        SimError::Parse { file, line, msg } => {
            format!("parse error in {}:{line}: {msg}", file.display())
        }
        SimError::Storage(msg) => format!("storage error: {msg}"),
        SimError::Macro(msg) => format!("macro error: {msg}"),
    };
    eprintln!("{message}");
    ExitCode::from(1)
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
            let path = base.join(format!("scorch-{pid}-{nanos}-{attempt}"));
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
