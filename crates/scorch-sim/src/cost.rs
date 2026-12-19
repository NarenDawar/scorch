use crate::cmd::Cmd;

// Q7: the invocation of the top-level function counts 1, plain commands count 1,
// `execute ... run C` counts 1 + cost(C), `function f` counts 1 plus f's body
// (the body is counted as it executes), and `return run C` counts cost(C) only.
pub fn cost_of(cmd: &Cmd) -> u64 {
    match cmd {
        Cmd::Execute(_, Some(inner)) => 1 + cost_of(inner),
        Cmd::ReturnRun(inner) => cost_of(inner),
        _ => 1,
    }
}
