use crate::cmd::{Cmd, ExecPart};

// Q7/Q13/Q15/Q16/Q20: the invocation of the top-level function counts 1,
// plain commands count 1, `function f` counts 1 plus f's body (the body is
// counted as it executes), and `return run C` counts cost(C) only. With
// k = number of `if`/`unless` parts, `execute ... run C` counts
// 1 + max(k-1, 0) + cost(C), and `execute` with no `run` counts
// 1 + max(k-1, 0) + (1 if it has any store part else 0).
pub fn cost_of(cmd: &Cmd) -> u64 {
    match cmd {
        Cmd::Execute(parts, run) => {
            let k = parts
                .iter()
                .filter(|p| matches!(p, ExecPart::If(_) | ExecPart::Unless(_)))
                .count() as u64;
            match run {
                Some(inner) => 1 + k.saturating_sub(1) + cost_of(inner),
                None => {
                    let has_store = parts.iter().any(|p| {
                        matches!(
                            p,
                            ExecPart::StoreResult(_)
                                | ExecPart::StoreSuccess(_)
                                | ExecPart::StoreResultStorage { .. }
                        )
                    });
                    1 + k.saturating_sub(1) + if has_store { 1 } else { 0 }
                }
            }
        }
        Cmd::ReturnRun(inner) => cost_of(inner),
        _ => 1,
    }
}
