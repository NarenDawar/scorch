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
        if count_commands(target_lines) > 3 {
            continue;
        }
        let replacement = target_lines.clone();
        if let Some(lines) = files.get_mut(&name) {
            lines.splice(index..=index, replacement);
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
