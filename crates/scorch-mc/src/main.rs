use std::io;
use std::process::ExitCode;

use scorch_mc::{McServer, server, tools_dir};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("setup") if args.len() == 1 => server::setup(&tools_dir()),
        Some("exec") if args.len() >= 2 => run_exec(&args[1..].join(" ")),
        _ => {
            eprintln!("usage: scorch-mc <setup | exec <command>>");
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
