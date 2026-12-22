use std::collections::{BTreeMap, BTreeSet};

const MARK: char = '\u{1}';

pub fn marked_element(array: &str, index_holder: &str) -> String {
    format!("$a.{array}.{MARK}{index_holder}{MARK}")
}

pub fn has_marker(line: &str) -> bool {
    line.contains(MARK)
}

pub(crate) fn markers(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find(MARK) {
        let after = &rest[start + MARK.len_utf8()..];
        let Some(end) = after.find(MARK) else {
            break;
        };
        out.push(&after[..end]);
        rest = &after[end + MARK.len_utf8()..];
    }
    out
}

fn scoreboard_write_holder(line: &str) -> Option<String> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() >= 4
        && tokens[0] == "scoreboard"
        && tokens[1] == "players"
        && matches!(tokens[2], "set" | "add" | "remove" | "operation" | "reset")
    {
        Some(tokens[3].to_string())
    } else {
        None
    }
}

/// The second holder of a swap, which is written too.
fn swapped_holder(command: &str) -> Option<String> {
    let tokens: Vec<&str> = command.split_whitespace().collect();
    (tokens.len() > 6 && tokens[0] == "scoreboard" && tokens[5] == "><")
        .then(|| tokens[6].to_string())
}

fn execute_store_holders(line: &str) -> Vec<String> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let mut out = Vec::new();
    if tokens.first() != Some(&"execute") {
        return out;
    }
    for i in 0..tokens.len() {
        if i + 3 < tokens.len()
            && tokens[i] == "store"
            && matches!(tokens[i + 1], "result" | "success")
            && tokens[i + 2] == "score"
        {
            out.push(tokens[i + 3].to_string());
        }
    }
    out
}

fn collect_written(command: &str, out: &mut Vec<String>) {
    if let Some(holder) = scoreboard_write_holder(command) {
        out.push(holder);
    }
    out.extend(swapped_holder(command));
    out.extend(execute_store_holders(command));
}

pub(crate) fn written_holders(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    collect_written(line, &mut out);
    let mut rest = line;
    while let Some(pos) = rest.find(" run ") {
        let after = &rest[pos + " run ".len()..];
        collect_written(after, &mut out);
        rest = after;
    }
    out
}

fn replace_markers(line: &str, captured: &[String]) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = rest.find(MARK) {
        out.push_str(&rest[..start]);
        let after = &rest[start + MARK.len_utf8()..];
        let end = after.find(MARK).expect("unterminated marker");
        let reg = &after[..end];
        let k = captured
            .iter()
            .position(|c| c == reg)
            .unwrap_or_else(|| panic!("marker register `{reg}` not captured"));
        out.push_str(&format!("$(v{k})"));
        rest = &after[end + MARK.len_utf8()..];
    }
    out.push_str(rest);
    out
}

fn process_file(
    mut lines: Vec<String>,
    files: &mut BTreeMap<String, Vec<String>>,
    ns: &str,
    obj: &str,
    storage: &str,
    next: &mut u32,
) -> Vec<String> {
    loop {
        let Some(p) = lines.iter().position(|line| has_marker(line)) else {
            break;
        };
        let mut written: BTreeSet<String> = BTreeSet::new();
        let mut captured: Vec<String> = Vec::new();
        let mut q = lines.len();
        for (j, line) in lines.iter().enumerate().skip(p) {
            let regs = markers(line);
            if regs.iter().any(|reg| written.contains(*reg)) {
                q = j;
                break;
            }
            for reg in regs {
                if !captured.iter().any(|c| c == reg) {
                    captured.push(reg.to_string());
                }
            }
            for holder in written_holders(line) {
                written.insert(holder);
            }
        }
        let name = format!("{ns}:__/a{}", *next);
        *next += 1;
        let mut body = Vec::with_capacity(lines.len() - p);
        for (j, line) in lines.iter().enumerate().skip(p) {
            if j < q {
                assert!(
                    !line.starts_with('$'),
                    "marked file line already starts with `$`: {line}"
                );
                if has_marker(line) {
                    body.push(format!("${}", replace_markers(line, &captured)));
                } else {
                    body.push(line.clone());
                }
            } else {
                body.push(line.clone());
            }
        }
        let mut caller: Vec<String> = lines[..p].to_vec();
        for (k, reg) in captured.iter().enumerate() {
            caller.push(format!(
                "execute store result storage {storage} m.v{k} int 1 run scoreboard players get {reg} {obj}"
            ));
        }
        caller.push(format!("function {name} with storage {storage} m"));
        let body = process_file(body, files, ns, obj, storage, next);
        files.insert(name, body);
        lines = caller;
    }
    lines
}

pub fn macroize(files: &mut BTreeMap<String, Vec<String>>, ns: &str, obj: &str) {
    let storage = crate::lower::storage_id(obj);
    let mut next = 0u32;
    let keys: Vec<String> = files.keys().cloned().collect();
    for key in keys {
        let Some(lines) = files.remove(&key) else {
            continue;
        };
        let processed = process_file(lines, files, ns, obj, &storage, &mut next);
        files.insert(key, processed);
    }
    debug_assert!(files.values().flatten().all(|line| !has_marker(line)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_line(dest: &str, index: &str) -> String {
        format!(
            "scoreboard players operation {dest} __d = {} __d",
            marked_element("a", index)
        )
    }

    fn run_file(lines: &[String]) -> BTreeMap<String, Vec<String>> {
        let mut files = BTreeMap::new();
        files.insert("d:f".to_string(), lines.to_vec());
        macroize(&mut files, "d", "__d");
        assert!(
            files.values().flatten().all(|line| !has_marker(line)),
            "{files:?}"
        );
        files
    }

    #[test]
    fn one_access_one_macro() {
        let files = run_file(&[load_line("$f0.r0", "$f0.r1")]);
        assert_eq!(
            files["d:f"],
            vec![
                "execute store result storage d:__ m.v0 int 1 run scoreboard players get $f0.r1 __d"
                    .to_string(),
                "function d:__/a0 with storage d:__ m".to_string(),
            ]
        );
        assert_eq!(
            files["d:__/a0"],
            vec!["$scoreboard players operation $f0.r0 __d = $a.a.$(v0) __d".to_string()]
        );
    }

    #[test]
    fn two_different_registers_share_one_macro() {
        let files = run_file(&[
            load_line("$f0.r0", "$f0.r1"),
            load_line("$f0.r2", "$f0.r3"),
        ]);
        let caller = &files["d:f"];
        let stores = caller.iter().filter(|l| l.contains(" m.v")).count();
        let calls = caller
            .iter()
            .filter(|l| l.starts_with("function d:__/a"))
            .count();
        assert_eq!(stores, 2, "{files:?}");
        assert_eq!(calls, 1, "{files:?}");
        assert_eq!(
            files["d:__/a0"],
            vec![
                "$scoreboard players operation $f0.r0 __d = $a.a.$(v0) __d".to_string(),
                "$scoreboard players operation $f0.r2 __d = $a.a.$(v1) __d".to_string(),
            ]
        );
    }

    #[test]
    fn same_register_twice_one_store() {
        let files = run_file(&[
            load_line("$f0.r0", "$f0.r1"),
            load_line("$f0.r2", "$f0.r1"),
        ]);
        let stores = files["d:f"].iter().filter(|l| l.contains(" m.v")).count();
        assert_eq!(stores, 1, "{files:?}");
        assert_eq!(
            files["d:__/a0"],
            vec![
                "$scoreboard players operation $f0.r0 __d = $a.a.$(v0) __d".to_string(),
                "$scoreboard players operation $f0.r2 __d = $a.a.$(v0) __d".to_string(),
            ]
        );
    }

    #[test]
    fn rewrite_between_uses_starts_nested_macro() {
        let rewrite = "scoreboard players set $f0.r1 __d 5".to_string();
        let files = run_file(&[
            load_line("$f0.r0", "$f0.r1"),
            rewrite.clone(),
            load_line("$f0.r2", "$f0.r1"),
        ]);
        assert!(files.contains_key("d:__/a1"), "{files:?}");
        let body = &files["d:__/a0"];
        let rewrite_pos = body
            .iter()
            .position(|l| l == &rewrite)
            .expect("rewrite stays in outer body");
        let store_pos = body
            .iter()
            .position(|l| l.contains(" m.v"))
            .expect("nested store in outer body");
        assert!(
            store_pos > rewrite_pos,
            "second store must come after the rewrite: {body:?}"
        );
        assert_eq!(
            files["d:__/a1"],
            vec!["$scoreboard players operation $f0.r2 __d = $a.a.$(v0) __d".to_string()]
        );
    }

    #[test]
    fn load_overwriting_index_starts_nested_macro() {
        let files = run_file(&[
            load_line("$f0.r1", "$f0.r1"),
            load_line("$f0.r2", "$f0.r1"),
        ]);
        assert!(files.contains_key("d:__/a1"), "{files:?}");
        assert_eq!(
            files["d:__/a0"][0],
            "$scoreboard players operation $f0.r1 __d = $a.a.$(v0) __d"
        );
    }

    #[test]
    fn return_run_function_lands_inside_body() {
        let ret = "execute if score $f0.r0 __d matches 1 run return run function d:x".to_string();
        let files = run_file(&[load_line("$f0.r0", "$f0.r1"), ret.clone()]);
        assert!(files["d:__/a0"].contains(&ret), "{files:?}");
    }

    #[test]
    fn execute_run_add_counts_as_write() {
        let rewrite =
            "execute if score $f0.r0 __d matches 1 run scoreboard players add $f0.r1 __d 1"
                .to_string();
        let files = run_file(&[
            load_line("$f0.r0", "$f0.r1"),
            rewrite,
            load_line("$f0.r2", "$f0.r1"),
        ]);
        assert!(files.contains_key("d:__/a1"), "{files:?}");
    }

    #[test]
    fn execute_store_result_counts_as_write() {
        let rewrite =
            "execute store result score $f0.r1 __d if score $f0.r0 __d matches 1".to_string();
        let files = run_file(&[
            load_line("$f0.r0", "$f0.r1"),
            rewrite,
            load_line("$f0.r2", "$f0.r1"),
        ]);
        assert!(files.contains_key("d:__/a1"), "{files:?}");
    }
}
