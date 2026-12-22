use std::io;
use std::path::Path;
use std::thread;
use std::time::Duration;

use crate::McServer;

const HOLDERS: [&str; 80] = [
    "q1_a",
    "q1_b",
    "q1_c",
    "q1_d",
    "q2_div",
    "q2_div_ok",
    "q2_mod",
    "q2_mod_ok",
    "q3",
    "q4_add",
    "q4_mul",
    "q4_neg",
    "q5_s0",
    "q5_r0",
    "q5_s3",
    "q5_r3",
    "q5_cmp_s",
    "q5_cmp_r",
    "q5_cmp_false",
    "q6_plain",
    "q6_ret",
    "q7_plain",
    "q7_exec",
    "q7_func",
    "q7_comment",
    "q8",
    "q8_noop",
    "q11_add",
    "q11_add_ok",
    "q11_copy",
    "q11_copy_ok",
    "q12_add",
    "q12_rem",
    "q12_zero",
    "q12_zero_ran",
    "q13_chain",
    "q14_a",
    "q14_b",
    "q14_c",
    "q14_x",
    "q15_unless",
    "q15_eq",
    "q16_n",
    "q16_m",
    "q17_a",
    "q17_b",
    "q17_c",
    "q17_d",
    "q17_e",
    "st_append",
    "st_store",
    "st_load",
    "st_x",
    "st_remove",
    "mc_call",
    "mc_val",
    "mc_neg",
    "mc_zero",
    "mc_max",
    "mc_min",
    "mc_hit",
    "mc_miss",
    "mc_hit_s",
    "mc_miss_s",
    "mc_tcost",
    "mc_tcost_miss",
    "ar_new",
    "ar_keep",
    "ar_val",
    "ar_lt",
    "ar_oob",
    "ar_ret",
    "ar_after",
    "ar_nest",
    "ar_deep",
    "ar_cost7",
    "ar_cost8",
    "ar_copy",
    "ar_copy8",
    "ar_copy9",
];

const GAMERULE: &str = "max_command_sequence_length";

pub fn run(server: &mut McServer, repo_root: &Path) -> io::Result<Vec<(String, String)>> {
    let mut rows = Vec::new();

    for name in ["mcmeta_a", "mcmeta_b", "mcmeta_c"] {
        install(server, &repo_root.join("probes").join(name), name)?;
        cmd(server, &mut rows, &format!("datapack enable \"file/{name}\""))?;
        cmd(server, &mut rows, &format!("function {name}:hi"))?;
    }

    install(server, &repo_root.join("probes").join("semantics"), "scorch_probe")?;
    cmd(server, &mut rows, "datapack enable \"file/scorch_probe\"")?;
    cmd(server, &mut rows, "datapack list enabled")?;

    cmd(server, &mut rows, "function probe:setup")?;
    thread::sleep(Duration::from_secs(3));

    for function in [
        "div", "divzero", "addneg", "overflow", "store", "retrun", "unset",
        "addmax", "removemax", "addzero", "matches_neg", "unless_eq",
        "st_prep", "mc_prep", "mc_values", "mc_test",
        "ar_prep", "ar_read", "ar_copy",
    ] {
        cmd(server, &mut rows, &format!("function probe:{function}"))?;
    }

    cmd(server, &mut rows, &format!("gamerule {GAMERULE} 10000000"))?;
    cmd(server, &mut rows, "function probe:depth_plain")?;
    cmd(server, &mut rows, "function probe:depth_ret")?;
    cmd(server, &mut rows, "function probe:ar_deep with storage probe:ar a")?;
    cmd(server, &mut rows, &format!("gamerule {GAMERULE} 65536"))?;

    cmd(server, &mut rows, &format!("gamerule {GAMERULE} 10"))?;
    for function in [
        "count_plain",
        "count_exec",
        "count_func",
        "count_comment",
        "chain_if",
        "unless_score",
        "store_run",
        "store_cond",
        "fail_run",
        "fail_chain2",
        "fail_chain1",
        "fail_store",
        "ok_chain3",
        "st_append",
        "st_store",
        "st_load",
        "st_remove",
        "mc_call",
        "mc_tcost",
        "mc_tcost_miss",
        "ar_cost7",
        "ar_cost8",
        "ar_copy8",
        "ar_copy9",
    ] {
        cmd(server, &mut rows, &format!("function probe:{function}"))?;
    }
    cmd(server, &mut rows, &format!("gamerule {GAMERULE} 65536"))?;

    for holder in HOLDERS {
        let value = server.get_score(holder, "probe")?;
        let text = value
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unset".to_string());
        rows.push((holder.to_string(), text));
    }

    cmd(server, &mut rows, "forceload remove 0 0")?;

    Ok(rows)
}

fn install(server: &mut McServer, pack_dir: &Path, name: &str) -> io::Result<()> {
    if let Err(err) = server.install_pack(pack_dir, name) {
        let _ = server.cmd(&format!("gamerule {GAMERULE} 65536"));
        return Err(err);
    }
    Ok(())
}

fn cmd(server: &mut McServer, rows: &mut Vec<(String, String)>, command: &str) -> io::Result<()> {
    match server.cmd(command) {
        Ok(reply) => {
            rows.push((format!("reply:{command}"), reply));
            Ok(())
        }
        Err(err) => {
            let _ = server.cmd(&format!("gamerule {GAMERULE} 65536"));
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn holder_list_complete() {
        assert_eq!(HOLDERS.len(), 80);
        let unique: HashSet<&str> = HOLDERS.into_iter().collect();
        assert_eq!(unique.len(), HOLDERS.len());
    }
}
