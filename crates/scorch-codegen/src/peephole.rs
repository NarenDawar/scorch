use std::collections::{BTreeMap, BTreeSet};

const MAX_ROUNDS: usize = 32;

pub fn optimize(files: &mut BTreeMap<String, Vec<String>>, protected: &BTreeSet<String>) {
    for _ in 0..MAX_ROUNDS {
        let before = files.clone();
        round(files, protected);
        if *files == before {
            break;
        }
    }
}

fn round(files: &mut BTreeMap<String, Vec<String>>, protected: &BTreeSet<String>) {
    for lines in files.values_mut() {
        lines.retain(|line| !is_self_copy(line));
    }
    tail_paste(files);
    commutative_swaps(files);
    forward_calls(files);
    delete_unreferenced(files, protected);
    for lines in files.values_mut() {
        normalize_comments(lines);
    }
}

fn is_command(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty() && !trimmed.starts_with('#')
}

fn is_comment(line: &str) -> bool {
    line.trim().starts_with('#')
}

fn count_commands(lines: &[String]) -> usize {
    lines.iter().filter(|line| is_command(line)).count()
}

fn is_self_copy(line: &str) -> bool {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    tokens.len() == 8
        && tokens[0] == "scoreboard"
        && tokens[1] == "players"
        && tokens[2] == "operation"
        && tokens[5] == "="
        && tokens[3] == tokens[6]
        && tokens[4] == tokens[7]
}

fn exact_function_call(line: &str) -> Option<&str> {
    let target = line.trim().strip_prefix("function ")?;
    if target.is_empty() || target.chars().any(char::is_whitespace) {
        return None;
    }
    Some(target)
}

fn tail_paste(files: &mut BTreeMap<String, Vec<String>>) {
    let keys: Vec<String> = files.keys().cloned().collect();
    for name in keys {
        let Some(lines) = files.get(&name) else {
            continue;
        };
        let Some(index) = lines.iter().rposition(|line| is_command(line)) else {
            continue;
        };
        let Some(target) = exact_function_call(&lines[index]) else {
            continue;
        };
        if target == name {
            continue;
        }
        let Some(target_lines) = files.get(target) else {
            continue;
        };
        let commands = count_commands(target_lines);
        if commands > 6 {
            continue;
        }
        let replacement = target_lines.clone();
        if let Some(lines) = files.get_mut(&name) {
            lines.splice(index..=index, replacement);
        }
    }
}

fn operation_tokens(line: &str) -> Option<[&str; 5]> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() != 8
        || tokens[0] != "scoreboard"
        || tokens[1] != "players"
        || tokens[2] != "operation"
    {
        return None;
    }
    Some([
        tokens[3], tokens[4], tokens[5], tokens[6], tokens[7],
    ])
}

fn is_temp(t: &str) -> bool {
    let Some(rest) = t.strip_prefix("$f") else {
        return false;
    };
    let Some((f_digits, rest)) = rest.split_once(".t") else {
        return false;
    };
    !f_digits.is_empty()
        && f_digits.bytes().all(|b| b.is_ascii_digit())
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
}

/// `X op= Y` (commutative op) followed, possibly after unrelated scoreboard
/// commands, by a swap of X and Y through a dead temp T (either copy order).
/// Returns the index of the swap's first line and the 3-line replacement
/// `T = X; X = Y; Y op= T`, which goes where the swap was; the op line is dropped.
fn commutative_swap_at(lines: &[String], i: usize) -> Option<(usize, [String; 3])> {
    let [x, obj, op, y, y_obj] = operation_tokens(&lines[i])?;
    if !matches!(op, "+=" | "*=" | "<" | ">") || obj != y_obj || x == y {
        return None;
    }
    let mut s = i + 1;
    loop {
        let line = lines.get(s)?;
        if let Some([t, t_obj, "=", src, src_obj]) = operation_tokens(line)
            && is_temp(t)
            && t_obj == obj
            && src_obj == obj
            && (src == x || src == y)
        {
            let (first, second) = if src == x { (x, y) } else { (y, x) };
            let copy = |dst: &str, from: &str| {
                format!("scoreboard players operation {dst} {obj} = {from} {obj}")
            };
            let swap = lines.get(s + 1..s + 3)?;
            if swap[0] != copy(first, second) || swap[1] != copy(second, t) {
                return None;
            }
            return Some((
                s,
                [
                    copy(t, x),
                    copy(x, y),
                    format!("scoreboard players operation {y} {obj} {op} {t} {obj}"),
                ],
            ));
        }
        let unrelated = is_comment(line)
            || (line.starts_with("scoreboard players ")
                && !line
                    .split_whitespace()
                    .any(|tok| tok == x || tok == y || is_temp(tok)));
        if !unrelated {
            return None;
        }
        s += 1;
    }
}

fn commutative_swaps(files: &mut BTreeMap<String, Vec<String>>) {
    for lines in files.values_mut() {
        let mut i = 0;
        while i < lines.len() {
            if let Some((s, replacement)) = commutative_swap_at(lines, i) {
                lines.splice(s..s + 3, replacement);
                lines.remove(i);
            } else {
                i += 1;
            }
        }
    }
}

fn forward_calls(files: &mut BTreeMap<String, Vec<String>>) {
    let forward: BTreeMap<String, String> = files
        .iter()
        .filter_map(|(name, lines)| {
            let mut commands = lines.iter().filter(|line| is_command(line));
            let first = commands.next()?;
            if commands.next().is_some() {
                return None;
            }
            let target = exact_function_call(first)?;
            if target == name {
                return None;
            }
            Some((name.clone(), target.to_string()))
        })
        .collect();
    if forward.is_empty() {
        return;
    }
    for lines in files.values_mut() {
        for line in lines.iter_mut() {
            if let Some(rewritten) = rewrite_forward(line, &forward) {
                *line = rewritten;
            }
        }
    }
}

fn rewrite_forward(line: &str, forward: &BTreeMap<String, String>) -> Option<String> {
    let trimmed = line.trim();
    let (prefix, x) = if let Some(rest) = trimmed.strip_prefix("function ") {
        if rest.is_empty() || rest.chars().any(char::is_whitespace) {
            return None;
        }
        ("", rest)
    } else if let Some(pos) = trimmed.rfind("function ") {
        let rest = &trimmed[pos + "function ".len()..];
        if rest.is_empty() || rest.chars().any(char::is_whitespace) {
            return None;
        }
        let prefix = &trimmed[..pos];
        if !prefix.ends_with("run ") {
            return None;
        }
        (prefix, rest)
    } else {
        return None;
    };
    let y = forward.get(x)?;
    Some(format!("{prefix}function {y}"))
}

fn delete_unreferenced(files: &mut BTreeMap<String, Vec<String>>, protected: &BTreeSet<String>) {
    let mut referenced = BTreeSet::new();
    for (name, lines) in files.iter() {
        for line in lines {
            if !is_command(line) {
                continue;
            }
            let tokens: Vec<&str> = line.split_whitespace().collect();
            for pair in tokens.windows(2) {
                if pair[0] == "function" && pair[1] != name {
                    referenced.insert(pair[1].to_string());
                }
            }
        }
    }
    files.retain(|name, _| protected.contains(name) || referenced.contains(name));
}

fn normalize_comments(lines: &mut Vec<String>) {
    let mut collapsed: Vec<String> = Vec::with_capacity(lines.len());
    for line in lines.drain(..) {
        if is_comment(&line) && collapsed.last().is_some_and(|prev| is_comment(prev)) {
            collapsed.pop();
        }
        collapsed.push(line);
    }
    if let Some(last) = collapsed.iter().rposition(|line| is_command(line)) {
        collapsed.truncate(last + 1);
    } else {
        collapsed.clear();
    }
    *lines = collapsed;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| line.to_string()).collect()
    }

    #[test]
    fn commutative_swap_peephole() {
        for op in ["+=", "*=", "<", ">"] {
            let mut files = BTreeMap::new();
            files.insert(
                "d:f".to_string(),
                file(&[
                    "scoreboard players operation $f0.r1 __d += $f0.r2 __d",
                    "scoreboard players operation $f0.t0 __d = $f0.r1 __d",
                    "scoreboard players operation $f0.r1 __d = $f0.r2 __d",
                    "scoreboard players operation $f0.r2 __d = $f0.t0 __d",
                ]),
            );
            let lines = files.get_mut("d:f").unwrap();
            lines[0] = lines[0].replacen("+=", op, 1);
            let protected: BTreeSet<String> = ["d:f".to_string()].into_iter().collect();
            optimize(&mut files, &protected);
            let expected = vec![
                "scoreboard players operation $f0.t0 __d = $f0.r1 __d".to_string(),
                "scoreboard players operation $f0.r1 __d = $f0.r2 __d".to_string(),
                format!("scoreboard players operation $f0.r2 __d {op} $f0.t0 __d"),
            ];
            assert_eq!(files["d:f"], expected, "op {op}");
        }

        let mut files = BTreeMap::new();
        let unchanged = file(&[
            "scoreboard players operation $f0.r1 __d -= $f0.r2 __d",
            "scoreboard players operation $f0.t0 __d = $f0.r1 __d",
            "scoreboard players operation $f0.r1 __d = $f0.r2 __d",
            "scoreboard players operation $f0.r2 __d = $f0.t0 __d",
        ]);
        files.insert("d:f".to_string(), unchanged.clone());
        let protected: BTreeSet<String> = ["d:f".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        assert_eq!(files["d:f"], unchanged);
    }

    #[test]
    fn commutative_swap_reversed_copies_with_gap() {
        let mut files = BTreeMap::new();
        files.insert(
            "d:f".to_string(),
            file(&[
                "scoreboard players operation $f0.r1 __d += $f0.r2 __d",
                "# main.sco:14",
                "scoreboard players add $f0.r3 __d 1",
                "scoreboard players operation $f0.t0 __d = $f0.r2 __d",
                "scoreboard players operation $f0.r2 __d = $f0.r1 __d",
                "scoreboard players operation $f0.r1 __d = $f0.t0 __d",
            ]),
        );
        let protected: BTreeSet<String> = ["d:f".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        let commands: Vec<&String> = files["d:f"].iter().filter(|l| is_command(l)).collect();
        assert_eq!(
            commands,
            vec![
                "scoreboard players add $f0.r3 __d 1",
                "scoreboard players operation $f0.t0 __d = $f0.r1 __d",
                "scoreboard players operation $f0.r1 __d = $f0.r2 __d",
                "scoreboard players operation $f0.r2 __d += $f0.t0 __d",
            ]
        );

        // A gap line touching X blocks the rewrite.
        let mut files = BTreeMap::new();
        let blocked = file(&[
            "scoreboard players operation $f0.r1 __d += $f0.r2 __d",
            "scoreboard players add $f0.r1 __d 1",
            "scoreboard players operation $f0.t0 __d = $f0.r2 __d",
            "scoreboard players operation $f0.r2 __d = $f0.r1 __d",
            "scoreboard players operation $f0.r1 __d = $f0.t0 __d",
        ]);
        files.insert("d:f".to_string(), blocked.clone());
        optimize(&mut files, &protected);
        assert_eq!(files["d:f"], blocked);
    }

    #[test]
    fn tail_paste_limit_six() {
        let mut files = BTreeMap::new();
        files.insert(
            "d:caller".to_string(),
            file(&["function d:callee"]),
        );
        files.insert(
            "d:callee".to_string(),
            file(&[
                "say 1", "say 2", "say 3", "say 4", "say 5", "say 6",
            ]),
        );
        let protected: BTreeSet<String> = ["d:caller".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        assert_eq!(
            files["d:caller"],
            file(&["say 1", "say 2", "say 3", "say 4", "say 5", "say 6"])
        );

        let mut files = BTreeMap::new();
        files.insert(
            "d:caller".to_string(),
            file(&["function d:callee"]),
        );
        files.insert(
            "d:callee".to_string(),
            file(&[
                "say 1", "say 2", "say 3", "say 4", "say 5", "say 6", "say 7",
            ]),
        );
        let protected: BTreeSet<String> = ["d:caller".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        assert_eq!(files["d:caller"], file(&["function d:callee"]));
    }

    #[test]
    fn storage_stack_commands_are_barriers() {
        let mut files = BTreeMap::new();
        let unchanged = file(&[
            "scoreboard players operation $f0.r1 __d += $f0.r2 __d",
            "data modify storage d:__ s append value {}",
            "execute store result storage d:__ s[-1].h0 int 1 run scoreboard players get $f0.r1 __d",
            "execute store result storage d:__ s[-1].h1 int 1 run scoreboard players get $f0.r2 __d",
            "execute store result score $f0.r1 __d run data get storage d:__ s[-1].h0",
            "data remove storage d:__ s[-1]",
            "scoreboard players operation $f0.t0 __d = $f0.r1 __d",
            "scoreboard players operation $f0.r1 __d = $f0.r2 __d",
            "scoreboard players operation $f0.r2 __d = $f0.t0 __d",
        ]);
        files.insert("d:f".to_string(), unchanged.clone());
        let protected: BTreeSet<String> = ["d:f".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        assert_eq!(files["d:f"], unchanged);

        let mut files = BTreeMap::new();
        let unchanged = file(&[
            "scoreboard players operation $f0.r1 __d += $f0.r2 __d",
            "execute store result score $f0.r1 __d run data get storage d:__ s[-1].h0",
            "scoreboard players operation $f0.t0 __d = $f0.r1 __d",
            "scoreboard players operation $f0.r1 __d = $f0.r2 __d",
            "scoreboard players operation $f0.r2 __d = $f0.t0 __d",
        ]);
        files.insert("d:f".to_string(), unchanged.clone());
        optimize(&mut files, &protected);
        assert_eq!(files["d:f"], unchanged);
    }
}
