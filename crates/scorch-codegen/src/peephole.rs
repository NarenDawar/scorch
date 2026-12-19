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
        if commands > 3 && in_call_cycle(files, target) {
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

fn commutative_swap(window: &[String]) -> Option<[String; 3]> {
    if window.len() != 4 {
        return None;
    }
    let [op1, op2, op3, op4] = [
        operation_tokens(&window[0])?,
        operation_tokens(&window[1])?,
        operation_tokens(&window[2])?,
        operation_tokens(&window[3])?,
    ];
    let [x, obj, op, y, y_obj] = op1;
    if !matches!(op, "+=" | "*=" | "<" | ">") || obj != y_obj {
        return None;
    }
    let [t, t_obj, eq2, x2, x_obj2] = op2;
    if eq2 != "=" || t_obj != obj || x2 != x || x_obj2 != obj || !is_temp(t) {
        return None;
    }
    let [x3, obj3, eq3, y3, y_obj3] = op3;
    if eq3 != "=" || x3 != x || obj3 != obj || y3 != y || y_obj3 != obj {
        return None;
    }
    let [y4, obj4, eq4, t4, t_obj4] = op4;
    if eq4 != "=" || y4 != y || obj4 != obj || t4 != t || t_obj4 != obj {
        return None;
    }
    if x == y {
        return None;
    }
    Some([
        format!("scoreboard players operation {t} {obj} = {x} {obj}"),
        format!("scoreboard players operation {x} {obj} = {y} {obj}"),
        format!("scoreboard players operation {y} {obj} {op} {t} {obj}"),
    ])
}

fn commutative_swaps(files: &mut BTreeMap<String, Vec<String>>) {
    for lines in files.values_mut() {
        let mut i = 0;
        while i + 3 < lines.len() {
            if let Some(replacement) = commutative_swap(&lines[i..i + 4]) {
                lines.splice(i..i + 4, replacement);
                i += 3;
            } else {
                i += 1;
            }
        }
    }
}

fn called_functions(files: &BTreeMap<String, Vec<String>>, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(lines) = files.get(name) else {
        return out;
    };
    for line in lines {
        if !is_command(line) {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        for pair in tokens.windows(2) {
            if pair[0] == "function" {
                out.push(pair[1].to_string());
            }
        }
    }
    out
}

fn in_call_cycle(files: &BTreeMap<String, Vec<String>>, name: &str) -> bool {
    let mut seen = BTreeSet::new();
    let mut stack = called_functions(files, name);
    while let Some(next) = stack.pop() {
        if next == name {
            return true;
        }
        if seen.insert(next.clone()) {
            stack.extend(called_functions(files, &next));
        }
    }
    false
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
}
