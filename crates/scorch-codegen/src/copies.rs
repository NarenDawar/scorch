//! Removes copies between private holders in the finished files. Most of them move a
//! value into a parameter or out of a result, which the register allocator does not
//! see because those holders are fixed.

use std::collections::BTreeMap;

use crate::macroize::written_holders;
use crate::textflow::{Files, Liveness, call, command, defined, is_local, is_private, pure_target};

/// `(to, from)` of `scoreboard players operation <to> O = <from> O`.
fn plain_copy(line: &str) -> Option<(&str, &str)> {
    let t: Vec<&str> = line.split_whitespace().collect();
    match t[..] {
        ["scoreboard", "players", "operation", to, a, "=", from, b]
            if a == b && is_private(to) && is_private(from) =>
        {
            Some((to, from))
        }
        _ => None,
    }
}

/// The holder a plain copy reads.
fn copied(line: &str) -> Option<&str> {
    plain_copy(line).map(|(_, from)| from)
}

fn mentions(line: &str, holder: &str) -> bool {
    command(line).split_whitespace().any(|t| t == holder)
}

fn rename(line: &str, from: &str, to: &str) -> String {
    let tokens: Vec<&str> = line
        .split(' ')
        .map(|t| if t == from { to } else { t })
        .collect();
    tokens.join(" ")
}

/// Reads the original instead of a copy, and drops copies that change nothing.
fn read_originals(lines: &mut Vec<String>) {
    let mut original: BTreeMap<String, String> = BTreeMap::new();
    lines.retain_mut(|line| {
        let is_call = call(line).is_some();
        if !is_call && !is_local(line) {
            original.clear();
            return true;
        }
        let written = written_holders(command(line));
        for (copy, from) in &original {
            if !written.contains(copy) && mentions(line, copy) {
                *line = rename(line, copy, from);
            }
        }
        if is_call {
            if !call(line).is_some_and(|(_, returns)| returns) {
                original.clear();
            }
            return true;
        }
        let copy = plain_copy(line).map(|(to, from)| (to.to_string(), from.to_string()));
        if let Some((to, from)) = &copy
            && (to == from || original.get(to) == Some(from) || original.get(from) == Some(to))
        {
            return false;
        }
        for holder in &written {
            original.remove(holder);
            original.retain(|_, from| from != holder);
        }
        original.extend(copy);
        true
    });
}

/// For a copy `to = from` at line `at` whose `from` is not read later: computes the
/// value in `to` directly. Returns the first changed line and the new lines, or `None`
/// if that is not possible.
fn compute_in_place(lines: &[String], at: usize) -> Option<(usize, Vec<String>)> {
    let (to, from) = plain_copy(&lines[at])?;
    let mut without_copy = lines.to_vec();
    without_copy.remove(at);
    // `from op= to; to = from` is `to op= from` when the order does not matter.
    if let Some(last) = at.checked_sub(1) {
        let t: Vec<&str> = lines[last].split_whitespace().collect();
        if let ["scoreboard", "players", "operation", a, obj, op, b, obj2] = t[..]
            && a == from
            && b == to
            && obj == obj2
            && matches!(op, "+=" | "*=" | "<" | ">")
        {
            without_copy[last] =
                format!("scoreboard players operation {to} {obj} {op} {from} {obj}");
            return Some((last, without_copy));
        }
    }
    let mut chain = Vec::new();
    let mut others = Vec::new();
    for i in (0..at).rev() {
        let line = &lines[i];
        if call(line).is_some() || !is_local(line) || command(line).contains("return ") {
            return None;
        }
        if !mentions(line, from) {
            others.push(i);
            continue;
        }
        chain.push(i);
        if defined(line) == Some(from) {
            break;
        }
        if mentions(line, to) {
            return None;
        }
    }
    let first = *chain.last()?;
    if defined(&lines[first]) != Some(from) {
        return None;
    }
    others.reverse();
    chain.reverse();
    if !others.iter().any(|&i| mentions(&lines[i], to)) {
        for i in chain {
            without_copy[i] = rename(&lines[i], from, to);
        }
        return Some((first, without_copy));
    }
    // `to` is still used in between, so compute the value after that.
    let movable = chain.iter().all(|&i| pure_target(&lines[i]) == Some(from));
    let inputs_change = others.iter().any(|&o| {
        let written = written_holders(command(&lines[o]));
        chain
            .iter()
            .any(|&c| written.iter().any(|holder| mentions(&lines[c], holder)))
    });
    if !movable || inputs_change {
        return None;
    }
    let mut out = lines[..first].to_vec();
    out.extend(others.iter().map(|&i| lines[i].clone()));
    out.extend(chain.iter().map(|&i| rename(&lines[i], from, to)));
    out.extend_from_slice(&lines[at + 1..]);
    Some((first, out))
}

pub fn merge_copies(files: &mut Files) {
    for lines in files.values_mut() {
        read_originals(lines);
    }
    let live = Liveness::of(files);
    for (name, lines) in files.iter_mut() {
        let read_later = live.read_later(name, lines, copied);
        // Backwards, because a change never makes more holders read after an earlier
        // line. The lines it touched wait for the next round.
        let mut at = lines.len();
        while at > 0 {
            at -= 1;
            if plain_copy(&lines[at]).is_some()
                && !read_later[at]
                && let Some((first, better)) = compute_in_place(lines, at)
            {
                *lines = better;
                lines.retain(|line| plain_copy(line).is_none_or(|(to, from)| to != from));
                at = first;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textflow::{remove_dead_writes, tests::files};

    fn op(to: &str, op: &str, from: &str) -> String {
        format!("scoreboard players operation {to} __d {op} {from} __d")
    }

    /// Runs the pass on a file whose results are the holders `out` reads.
    fn merged(lines: &[&str], out: &[&str]) -> Vec<String> {
        let reads: Vec<String> = out.iter().map(|h| op("#out", "+=", h)).collect();
        let after: Vec<&str> = reads.iter().map(String::as_str).collect();
        let mut f = files(&[("d:x", lines), ("d:after", &after)]);
        let call = "function d:after".to_string();
        f.get_mut("d:x").unwrap().push(call.clone());
        merge_copies(&mut f);
        remove_dead_writes(&mut f);
        let mut x = f.remove("d:x").unwrap();
        assert_eq!(x.pop(), Some(call));
        x
    }

    #[test]
    fn argument_is_updated_in_place() {
        let save = "execute store result storage d:__ s[-1].h0 int 1 run scoreboard players get";
        let got = merged(
            &[
                &op("$f1.r0", "=", "$f1.p0"),
                &op("$f1.r1", "=", "$f1.r0"),
                "scoreboard players remove $f1.r1 __d 1",
                &format!("{save} $f1.r0 __d"),
                &op("$f1.p0", "=", "$f1.r1"),
            ],
            &["$f1.p0"],
        );
        assert_eq!(
            got,
            [format!("{save} $f1.p0 __d"), "scoreboard players remove $f1.p0 __d 1".into()]
        );
    }

    #[test]
    fn result_is_added_in_place() {
        let load = "execute store result score $f1.r1 __d run data get storage d:__ s[-1].h0";
        let got = merged(
            &[
                &op("$f1.r0", "=", "$f1.ret"),
                load,
                &op("$f1.r1", "+=", "$f1.r0"),
                &op("$f1.ret", "=", "$f1.r1"),
            ],
            &["$f1.ret"],
        );
        assert_eq!(got, [load.to_string(), op("$f1.ret", "+=", "$f1.r1")]);
    }

    #[test]
    fn subtraction_and_changed_inputs_keep_the_copy() {
        let sub = [op("$f1.r1", "-=", "$f1.ret"), op("$f1.ret", "=", "$f1.r1")];
        assert_eq!(merged(&[&sub[0], &sub[1]], &["$f1.ret"]), sub);
        let lines = [
            op("$f1.r1", "=", "$f1.r2"),
            op("#a", "=", "$f1.p0"),
            "scoreboard players add $f1.r2 __d 1".to_string(),
            op("$f1.p0", "=", "$f1.r1"),
        ];
        let all: Vec<&str> = lines.iter().map(String::as_str).collect();
        assert_eq!(merged(&all, &["$f1.p0", "$f1.r2"]), lines);
    }

    #[test]
    fn calls_raw_commands_and_early_returns_block_merging() {
        for between in [
            "function d:y",
            "execute as @a run function x:y",
            "execute if score $f1.r5 __d matches 1 run return run scoreboard players get $f1.p0 __d",
        ] {
            let lines = [
                "scoreboard players set $f1.r1 __d 1",
                between,
                "scoreboard players add $f1.r1 __d 1",
                &op("$f1.p0", "=", "$f1.r1"),
            ];
            assert_eq!(merged(&lines, &["$f1.p0"]), lines, "{between}");
        }
    }

    #[test]
    fn a_copy_read_later_or_on_another_path_stays() {
        let copy = op("$f1.r1", "=", "$f1.p0");
        let lines = [&copy, "function d:y"];
        assert_eq!(merged(&lines, &["$f1.r1"]), lines);
        let leave = "execute if score $f1.p0 __d matches 1 run return run function d:after";
        let lines = [&copy, leave, "scoreboard players set $f1.r1 __d 2"];
        assert_eq!(merged(&lines, &["$f1.r1"]), lines);
    }
}
