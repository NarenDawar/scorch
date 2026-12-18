use std::io;
use std::process::ExitCode;

use scorch_mc::{McServer, probe, server, tools_dir};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("setup") if args.len() == 1 => server::setup(&tools_dir()),
        Some("exec") if args.len() >= 2 => run_exec(&args[1..].join(" ")),
        Some("probe") if args.len() == 1 => run_probe(),
        _ => {
            eprintln!("usage: scorch-mc <setup | exec <command> | probe>");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_exec(command: &str) -> io::Result<()> {
    let mut mc = McServer::start(&tools_dir())?;
    let output = mc.cmd(command);
    let stopped = mc.stop();
    let output = output?;
    println!("{output}");
    stopped
}

fn run_probe() -> io::Result<()> {
    let tools = tools_dir();
    let repo_root = tools
        .parent()
        .ok_or_else(|| io::Error::other("tools directory has no parent"))?;
    let mut mc = McServer::start(&tools)?;
    let result = probe::run(&mut mc, repo_root);
    let stopped = mc.stop();
    let rows = result?;
    for (label, value) in rows {
        println!("{label}\t{value}");
    }
    stopped
}
