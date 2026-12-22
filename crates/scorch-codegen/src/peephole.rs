use std::collections::{BTreeMap, BTreeSet};

use crate::macroize::has_marker;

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

pub fn finish(files: &mut BTreeMap<String, Vec<String>>, protected: &BTreeSet<String>) {
    for _ in 0..MAX_ROUNDS {
        let before = files.clone();
        tail_paste(files, true);
        forward_calls(files);
        delete_unreferenced(files, protected);
        if *files == before {
            break;
        }
    }
    store_before_loop_test(files, protected);
    delete_unreferenced(files, protected);
}

/// The function names a line calls.
fn callees(line: &str) -> impl Iterator<Item = &str> {
    let command = if is_command(line) { line } else { "" };
    let mut tokens = command.split_whitespace();
    std::iter::from_fn(move || {
        tokens.by_ref().find(|&t| t == "function")?;
        tokens.next()
    })
}

/// A loop over an array ends with `execute C run return run function H`, where `H`
/// only stores one or two indexes and calls the loop body macro. Storing before the test and
/// calling the macro directly saves the call of `H` in every iteration. It wastes
/// the store when the loop ends, so this is only done for jumps back to a macro that
/// is still running, and not for more indexes.
fn store_before_loop_test(
    files: &mut BTreeMap<String, Vec<String>>,
    protected: &BTreeSet<String>,
) {
    const JUMP: &str = " run return run function ";
    let mut edits: Vec<(String, usize, Vec<String>, String)> = Vec::new();
    let mut seen = BTreeSet::new();
    for root in protected {
        // Depth-first over calls; `path` holds the files being visited.
        let mut path: Vec<(String, Vec<String>)> = Vec::new();
        let mut next = Some(root.clone());
        loop {
            if let Some(name) = next.take()
                && let Some(lines) = files.get(&name)
                && seen.insert(name.clone())
            {
                let mut calls: Vec<String> = lines
                    .iter()
                    .flat_map(|line| callees(line))
                    .map(str::to_string)
                    .collect();
                calls.reverse();
                path.push((name.clone(), calls));
                for (i, line) in lines.iter().enumerate() {
                    let Some((test, header)) = line.split_once(JUMP) else {
                        continue;
                    };
                    let body: Vec<&String> = files
                        .get(header)
                        .into_iter()
                        .flatten()
                        .filter(|l| is_command(l))
                        .collect();
                    if let [stores @ .., call] = &body[..]
                        && matches!(stores.len(), 1 | 2)
                        && stores
                            .iter()
                            .all(|l| l.starts_with("execute store result storage "))
                        && call.starts_with("function ")
                        && call.contains(" with storage ")
                        && callees(call).all(|g| path.iter().any(|(p, _)| p == g))
                    {
                        let jump = format!("{test} run return run {call}");
                        let stores = stores.iter().map(|l| l.to_string()).collect();
                        edits.push((name.clone(), i, stores, jump));
                    }
                }
            }
            let Some((_, calls)) = path.last_mut() else {
                break;
            };
            next = calls.pop();
            if next.is_none() {
                path.pop();
            }
        }
    }
    edits.sort_by(|a, b| b.1.cmp(&a.1));
    for (name, i, stores, jump) in edits {
        let lines = files.get_mut(&name).expect("edited file exists");
        lines[i] = jump;
        lines.splice(i..i, stores);
    }
}

fn round(files: &mut BTreeMap<String, Vec<String>>, protected: &BTreeSet<String>) {
    for lines in files.values_mut() {
        lines.retain(|line| !is_self_copy(line));
    }
    frame_reuse(files);
    inline_return_targets(files);
    tail_paste(files, false);
    commutative_swaps(files);
    swap_then_ops(files);
    forward_calls(files);
    delete_unreferenced(files, protected);
    for lines in files.values_mut() {
        normalize_comments(lines);
    }
}

fn storage_pop_id(line: &str) -> Option<&str> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() == 5
        && tokens[0] == "data"
        && tokens[1] == "remove"
        && tokens[2] == "storage"
        && tokens[4] == "s[-1]"
    {
        Some(tokens[3])
    } else {
        None
    }
}

fn storage_push_id(line: &str) -> Option<&str> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() == 8
        && tokens[0] == "data"
        && tokens[1] == "modify"
        && tokens[2] == "storage"
        && tokens[4] == "s"
        && tokens[5] == "append"
        && tokens[6] == "value"
        && tokens[7] == "{}"
    {
        Some(tokens[3])
    } else {
        None
    }
}

fn frame_reuse(files: &mut BTreeMap<String, Vec<String>>) {
    for lines in files.values_mut() {
        loop {
            let mut removed = false;
            for i in 0..lines.len() {
                let Some(storage) = storage_pop_id(&lines[i]) else {
                    continue;
                };
                let needle = format!("storage {storage} s");
                let mut pair = None;
                for (j, line) in lines.iter().enumerate().skip(i + 1) {
                    if !is_command(line) {
                        continue;
                    }
                    if storage_push_id(line) == Some(storage) {
                        pair = Some(j);
                        break;
                    }
                    if line.contains(&needle) || line.split_whitespace().any(|tok| tok == "return") {
                        break;
                    }
                }
                if let Some(j) = pair {
                    lines.remove(j);
                    lines.remove(i);
                    removed = true;
                    break;
                }
            }
            if !removed {
                break;
            }
        }
    }
}

fn inline_return_targets(files: &mut BTreeMap<String, Vec<String>>) {
    let singles: BTreeMap<String, String> = files
        .iter()
        .filter_map(|(name, lines)| {
            let mut commands = lines.iter().filter(|line| is_command(line));
            let only = commands.next()?.trim();
            if commands.next().is_some() || only.starts_with('$') || only.starts_with("function") {
                return None;
            }
            Some((name.clone(), only.to_string()))
        })
        .collect();
    if singles.is_empty() {
        return;
    }
    for (name, lines) in files.iter_mut() {
        for line in lines.iter_mut() {
            let trimmed = line.trim();
            let Some(pos) = trimmed.rfind(" run return run function ") else {
                continue;
            };
            let prefix = &trimmed[..pos];
            if !prefix.starts_with("execute ") {
                continue;
            }
            let target = &trimmed[pos + " run return run function ".len()..];
            if target.is_empty() || target.chars().any(char::is_whitespace) || target == name {
                continue;
            }
            if let Some(command) = singles.get(target) {
                *line = format!("{prefix} run return run {command}");
            }
        }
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

fn tail_paste(files: &mut BTreeMap<String, Vec<String>>, allow_storage: bool) {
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
        if target_lines.iter().any(|line| {
            let trimmed = line.trim();
            trimmed.starts_with('$')
                || (!allow_storage && trimmed.contains(" with storage "))
                || has_marker(line)
        }) {
            continue;
        }
        let commands = count_commands(target_lines);
        let limit = if calls_function(target_lines, &name) {
            12
        } else {
            6
        };
        if commands > limit {
            continue;
        }
        let replacement = target_lines.clone();
        if let Some(lines) = files.get_mut(&name) {
            lines.splice(index..=index, replacement);
        }
    }
}

fn calls_function(lines: &[String], name: &str) -> bool {
    lines.iter().any(|line| {
        if !is_command(line) {
            return false;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        tokens.len() >= 2 && tokens[tokens.len() - 2] == "function" && tokens[tokens.len() - 1] == name
    })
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
            if lines
                .get(i..=s + 2)?
                .iter()
                .any(|line| has_marker(line))
            {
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

fn swap_then_op_at(lines: &[String], i: usize) -> Option<([usize; 4], [String; 3])> {
    let [t, obj, op0, x, x_obj] = operation_tokens(lines.get(i)?)?;
    if op0 != "=" || x_obj != obj || x == t || !is_temp(t) {
        return None;
    }
    let skip_comments = |mut k: usize| {
        while lines.get(k).is_some_and(|line| is_comment(line)) {
            k += 1;
        }
        k
    };

    let i1 = skip_comments(i + 1);
    let [x1, obj1, op1, y, y_obj] = operation_tokens(lines.get(i1)?)?;
    if op1 != "=" || x1 != x || obj1 != obj || y_obj != obj || y == x || y == t {
        return None;
    }

    let i2 = skip_comments(i1 + 1);
    let [y2, obj2, op2, t2, t_obj] = operation_tokens(lines.get(i2)?)?;
    if op2 != "=" || y2 != y || obj2 != obj || t_obj != obj || t2 != t {
        return None;
    }

    let i3 = skip_comments(i2 + 1);
    let [y3, obj3, op, x3, x3_obj] = operation_tokens(lines.get(i3)?)?;
    if y3 != y || obj3 != obj || x3_obj != obj || x3 != x || !matches!(op, "+=" | "*=" | "<" | ">") {
        return None;
    }

    let copy = |dst: &str, from: &str| {
        format!("scoreboard players operation {dst} {obj} = {from} {obj}")
    };
    if lines
        .get(i..=i3)?
        .iter()
        .any(|line| has_marker(line))
    {
        return None;
    }
    Some((
        [i, i1, i2, i3],
        [
            copy(t, x),
            copy(x, y),
            format!("scoreboard players operation {y} {obj} {op} {t} {obj}"),
        ],
    ))
}

fn swap_then_ops(files: &mut BTreeMap<String, Vec<String>>) {
    for lines in files.values_mut() {
        let mut i = 0;
        while i < lines.len() {
            if let Some(([i0, i1, i2, i3], [r0, r1, r2])) = swap_then_op_at(lines, i) {
                lines[i0] = r0;
                lines[i1] = r1;
                lines[i2] = r2;
                lines.remove(i3);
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
    if trimmed.starts_with('$') || trimmed.contains(" with storage ") {
        return None;
    }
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
    fn index_is_stored_before_the_loop_test() {
        let store = "execute store result storage d:__ m.v0 int 1 run scoreboard players get $i __d";
        let call = "function d:body with storage d:__ m";
        let test = "execute if score $i __d matches ..9";
        let mut files = BTreeMap::new();
        files.insert("d:main".to_string(), file(&[store, call]));
        files.insert(
            "d:body".to_string(),
            file(&[
                "$scoreboard players add $a.x.$(v0) __d 1",
                "scoreboard players add $i __d 1",
                &format!("{test} run return run function d:head"),
                "say done",
            ]),
        );
        files.insert("d:head".to_string(), file(&["# main.sco:3", store, call]));
        // A jump forward to a macro that is not running yet stays as it is.
        let forward = format!("{test} run return run function d:head2");
        files.insert("d:other".to_string(), file(&[&forward]));
        let call2 = "function d:body2 with storage d:__ m";
        files.insert("d:head2".to_string(), file(&[store, call2]));
        files.insert("d:body2".to_string(), file(&["$say $(v0)"]));
        let protected = ["d:main", "d:other"].map(str::to_string).into();
        store_before_loop_test(&mut files, &protected);
        delete_unreferenced(&mut files, &protected);
        assert_eq!(
            files["d:body"],
            file(&[
                "$scoreboard players add $a.x.$(v0) __d 1",
                "scoreboard players add $i __d 1",
                store,
                &format!("{test} run return run {call}"),
                "say done",
            ])
        );
        assert!(!files.contains_key("d:head"));
        assert_eq!(files["d:other"], file(&[&forward]));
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
    fn swap_then_op_rewrites() {
        let mut files = BTreeMap::new();
        files.insert(
            "d:f".to_string(),
            file(&[
                "scoreboard players operation $f0.t0 __d = $f0.r2 __d",
                "scoreboard players operation $f0.r2 __d = $f0.r1 __d",
                "scoreboard players operation $f0.r1 __d = $f0.t0 __d",
                "scoreboard players operation $f0.r1 __d += $f0.r2 __d",
            ]),
        );
        let protected: BTreeSet<String> = ["d:f".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        assert_eq!(
            files["d:f"],
            file(&[
                "scoreboard players operation $f0.t0 __d = $f0.r2 __d",
                "scoreboard players operation $f0.r2 __d = $f0.r1 __d",
                "scoreboard players operation $f0.r1 __d += $f0.t0 __d",
            ])
        );
    }

    #[test]
    fn swap_then_op_needs_temp() {
        let mut files = BTreeMap::new();
        let unchanged = file(&[
            "scoreboard players operation $f0.r0 __d = $f0.r2 __d",
            "scoreboard players operation $f0.r2 __d = $f0.r1 __d",
            "scoreboard players operation $f0.r1 __d = $f0.r0 __d",
            "scoreboard players operation $f0.r1 __d += $f0.r2 __d",
        ]);
        files.insert("d:f".to_string(), unchanged.clone());
        let protected: BTreeSet<String> = ["d:f".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        assert_eq!(files["d:f"], unchanged);
    }

    #[test]
    fn swap_then_op_needs_commutative() {
        let mut files = BTreeMap::new();
        let unchanged = file(&[
            "scoreboard players operation $f0.t0 __d = $f0.r2 __d",
            "scoreboard players operation $f0.r2 __d = $f0.r1 __d",
            "scoreboard players operation $f0.r1 __d = $f0.t0 __d",
            "scoreboard players operation $f0.r1 __d -= $f0.r2 __d",
        ]);
        files.insert("d:f".to_string(), unchanged.clone());
        let protected: BTreeSet<String> = ["d:f".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        assert_eq!(files["d:f"], unchanged);
    }

    #[test]
    fn swap_then_op_other_operand() {
        let mut files = BTreeMap::new();
        let unchanged = file(&[
            "scoreboard players operation $f0.t0 __d = $f0.r2 __d",
            "scoreboard players operation $f0.r2 __d = $f0.r1 __d",
            "scoreboard players operation $f0.r1 __d = $f0.t0 __d",
            "scoreboard players operation $f0.r1 __d += $f0.r3 __d",
        ]);
        files.insert("d:f".to_string(), unchanged.clone());
        let protected: BTreeSet<String> = ["d:f".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        assert_eq!(files["d:f"], unchanged);
    }

    #[test]
    fn loop_paste_into_back_edge() {
        let mut files = BTreeMap::new();
        files.insert(
            "d:e0".to_string(),
            file(&[
                "scoreboard players operation $f0.r1 __d = $f0.r2 __d",
                "function d:b2",
            ]),
        );
        let body = file(&[
            "say 1",
            "say 2",
            "say 3",
            "say 4",
            "execute if score $f0.r2 __d < $f0.r1 __d run return run function d:e0",
            "scoreboard players operation $f0.r0 __d = $f0.r1 __d",
            "scoreboard players operation #out __d = $f0.r0 __d",
        ]);
        files.insert("d:b2".to_string(), body.clone());
        let protected: BTreeSet<String> = ["d:e0".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        let mut expected = vec!["scoreboard players operation $f0.r1 __d = $f0.r2 __d".to_string()];
        expected.extend(body);
        assert_eq!(files["d:e0"], expected);
    }

    #[test]
    fn no_large_paste_without_back_edge() {
        let mut files = BTreeMap::new();
        files.insert("d:caller".to_string(), file(&["function d:callee"]));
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
    fn exact_function_call_rejects_extra_tokens() {
        assert_eq!(exact_function_call("function d:x"), Some("d:x"));
        assert_eq!(
            exact_function_call("function d:__/f0/m0 with storage d:__ m"),
            None
        );
        assert_eq!(exact_function_call("$function d:x"), None);
        assert_eq!(exact_function_call("function d:x extra"), None);
    }

    #[test]
    fn macro_files_survive_peephole() {
        let mut files = BTreeMap::new();
        files.insert("d:__/f0/m0".to_string(), file(&["$say $(v0)"]));
        files.insert(
            "d:__/f0/m1".to_string(),
            file(&["$return run execute if score #k res matches $(v0)"]),
        );
        files.insert("d:__/f0/m2".to_string(), file(&["$say $(v0)"]));
        files.insert(
            "d:main".to_string(),
            file(&[
                "execute store result storage d:__ m.v0 int 1 run scoreboard players get $f0.r0 __d",
                "function d:__/f0/m0 with storage d:__ m",
                "execute store result score $f0.r1 __d run function d:__/f0/m1 with storage d:__ m",
            ]),
        );
        let protected: BTreeSet<String> = ["d:main".to_string(), "d:__/f0/m2".to_string()]
            .into_iter()
            .collect();
        optimize(&mut files, &protected);
        assert_eq!(files["d:__/f0/m0"], file(&["$say $(v0)"]));
        assert_eq!(
            files["d:__/f0/m1"],
            file(&["$return run execute if score #k res matches $(v0)"])
        );
        assert_eq!(files["d:__/f0/m2"], file(&["$say $(v0)"]));
        assert_eq!(
            files["d:main"],
            file(&[
                "execute store result storage d:__ m.v0 int 1 run scoreboard players get $f0.r0 __d",
                "function d:__/f0/m0 with storage d:__ m",
                "execute store result score $f0.r1 __d run function d:__/f0/m1 with storage d:__ m",
            ])
        );
    }

    #[test]
    fn forward_calls_ignores_macro_lines() {
        let mut files = BTreeMap::new();
        files.insert("d:fwd".to_string(), file(&["function d:target"]));
        files.insert("d:target".to_string(), file(&["say ok"]));
        files.insert("d:macro".to_string(), file(&["$say run function d:fwd"]));
        let protected: BTreeSet<String> = ["d:macro".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        assert_eq!(files["d:macro"], file(&["$say run function d:fwd"]));
    }

    #[test]
    fn tail_paste_skips_macro_lines() {
        let mut files = BTreeMap::new();
        files.insert("d:caller".to_string(), file(&["function d:mac"]));
        files.insert("d:mac".to_string(), file(&["$say $(v0)"]));
        let protected: BTreeSet<String> = ["d:caller".to_string(), "d:mac".to_string()]
            .into_iter()
            .collect();
        optimize(&mut files, &protected);
        assert_eq!(files["d:caller"], file(&["function d:mac"]));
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

    #[test]
    fn frame_reuse_adjacent() {
        let mut files = BTreeMap::new();
        files.insert(
            "fib_rec:__/f1/b0".to_string(),
            file(&[
                "scoreboard players operation $f1.r1 __fib_rec = $f1.ret __fib_rec",
                "execute store result score $f1.r0 __fib_rec run data get storage fib_rec:__ s[-1].h0",
                "data remove storage fib_rec:__ s[-1]",
                "scoreboard players remove $f1.r0 __fib_rec 2",
                "data modify storage fib_rec:__ s append value {}",
                "execute store result storage fib_rec:__ s[-1].h0 int 1 run scoreboard players get $f1.r1 __fib_rec",
            ]),
        );
        let protected: BTreeSet<String> = ["fib_rec:__/f1/b0".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        assert_eq!(
            files["fib_rec:__/f1/b0"],
            file(&[
                "scoreboard players operation $f1.r1 __fib_rec = $f1.ret __fib_rec",
                "execute store result score $f1.r0 __fib_rec run data get storage fib_rec:__ s[-1].h0",
                "scoreboard players remove $f1.r0 __fib_rec 2",
                "execute store result storage fib_rec:__ s[-1].h0 int 1 run scoreboard players get $f1.r1 __fib_rec",
            ])
        );
    }

    #[test]
    fn frame_reuse_blocked_by_return() {
        let mut files = BTreeMap::new();
        let unchanged = file(&[
            "data remove storage d:__ s[-1]",
            "execute if score $f0.r0 __d matches 0.. run return run function d:x",
            "data modify storage d:__ s append value {}",
        ]);
        files.insert("d:f".to_string(), unchanged.clone());
        let protected: BTreeSet<String> = ["d:f".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        assert_eq!(files["d:f"], unchanged);
    }

    #[test]
    fn frame_reuse_blocked_by_stack_use() {
        let mut files = BTreeMap::new();
        let unchanged = file(&[
            "data remove storage d:__ s[-1]",
            "execute store result score $f0.r0 __d run data get storage d:__ s[-1].h0",
            "data modify storage d:__ s append value {}",
        ]);
        files.insert("d:f".to_string(), unchanged.clone());
        let protected: BTreeSet<String> = ["d:f".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        assert_eq!(files["d:f"], unchanged);
    }

    #[test]
    fn inline_single_command_return() {
        let mut files = BTreeMap::new();
        files.insert(
            "fib_rec:__/f1/b0".to_string(),
            file(&[
                "execute if score $f1.r0 __fib_rec matches ..1 run return run function fib_rec:__/f1/b1",
            ]),
        );
        files.insert(
            "fib_rec:__/f1/b1".to_string(),
            file(&[
                "scoreboard players operation $f1.ret __fib_rec = $f1.r0 __fib_rec",
            ]),
        );
        let protected: BTreeSet<String> = ["fib_rec:__/f1/b0".to_string()].into_iter().collect();
        optimize(&mut files, &protected);
        assert_eq!(
            files["fib_rec:__/f1/b0"],
            file(&[
                "execute if score $f1.r0 __fib_rec matches ..1 run return run scoreboard players operation $f1.ret __fib_rec = $f1.r0 __fib_rec",
            ])
        );
        assert!(!files.contains_key("fib_rec:__/f1/b1"));
    }

    #[test]
    fn no_inline_multi_command() {
        let mut files = BTreeMap::new();
        files.insert(
            "d:caller".to_string(),
            file(&[
                "execute if score $f0.r0 __d matches ..1 run return run function d:target",
            ]),
        );
        files.insert("d:target".to_string(), file(&["say 1", "say 2"]));
        let protected: BTreeSet<String> = ["d:caller".to_string()].into_iter().collect();
        let before = files.clone();
        optimize(&mut files, &protected);
        assert_eq!(files, before);
    }

    #[test]
    fn no_inline_macro_or_function_line() {
        let protected: BTreeSet<String> = ["d:caller".to_string()].into_iter().collect();

        let mut files = BTreeMap::new();
        files.insert(
            "d:caller".to_string(),
            file(&[
                "execute if score $f0.r0 __d matches ..1 run return run function d:target",
            ]),
        );
        files.insert("d:target".to_string(), file(&["$say $(v0)"]));
        let before = files.clone();
        optimize(&mut files, &protected);
        assert_eq!(files, before);

        let mut files = BTreeMap::new();
        files.insert(
            "d:caller".to_string(),
            file(&[
                "execute if score $f0.r0 __d matches ..1 run return run function a:b",
            ]),
        );
        files.insert("a:b".to_string(), file(&["function a:b"]));
        let before = files.clone();
        optimize(&mut files, &protected);
        assert_eq!(files, before);
    }
}

