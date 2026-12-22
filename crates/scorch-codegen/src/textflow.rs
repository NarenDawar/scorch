//! Helpers to analyse the finished files: which holders are private to the generated
//! code, what a line can change, and which holders are read later.

use std::collections::{BTreeMap, BTreeSet};

pub type Files = BTreeMap<String, Vec<String>>;

/// A holder only generated code uses: a register `$f<n>.r<m>`, a temporary, or a
/// parameter or result of a function that is not exported.
pub fn is_private(token: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let Some((f, rest)) = token.strip_prefix("$f").and_then(|t| t.split_once('.')) else {
        return false;
    };
    digits(f) && (rest == "ret" || rest.strip_prefix(['r', 'p', 't']).is_some_and(digits))
}

/// The line without the `$` that marks a macro line; empty for a comment.
pub fn command(line: &str) -> &str {
    let line = line.trim();
    if line.starts_with('#') {
        return "";
    }
    line.strip_prefix('$').unwrap_or(line)
}

/// The function a line calls, and whether the current file ends with that call.
pub fn call(line: &str) -> Option<(&str, bool)> {
    let t: Vec<&str> = command(line).split_whitespace().collect();
    let at = t.iter().position(|&t| t == "function")?;
    let returns = at >= 2 && t[at - 2..at] == ["return", "run"];
    Some((t.get(at + 1)?, returns))
}

/// Whether a line is known to only change scores it names or the recursion stack.
/// Any other command could run a function that uses the same holders and slots.
pub fn is_local(line: &str) -> bool {
    let command = command(line);
    let t: Vec<&str> = command.split_whitespace().collect();
    match t[..] {
        [] | ["scoreboard", ..] => true,
        ["execute", "if" | "unless", "score", ..] => {
            let run = command.split(" run ").skip(1);
            run.last().is_some_and(|c| c.starts_with("scoreboard "))
        }
        ["execute", "store", "result" | "success", "score", _, _, "run" | "if" | "unless", next, ..] => {
            matches!(next, "scoreboard" | "score" | "data")
        }
        ["execute", "store", "result", "storage", _, path, ..]
        | ["data", "modify" | "remove", "storage", _, path, ..] => path.starts_with('s'),
        _ => false,
    }
}

/// The private holder a line only writes or updates, if the line has no other effect.
pub fn pure_target(line: &str) -> Option<&str> {
    let t: Vec<&str> = command(line).split_whitespace().collect();
    match t[..] {
        ["scoreboard", "players", "set" | "add" | "remove", reg, _, _]
        | ["scoreboard", "players", "operation", reg, _, _, _, _]
            if is_private(reg) && t.get(5) != Some(&"><") =>
        {
            Some(reg)
        }
        _ => None,
    }
}

/// The holder a line sets in every case, whatever it was before.
pub fn defined(line: &str) -> Option<&str> {
    let t: Vec<&str> = line.split_whitespace().collect();
    let to = match t[..] {
        ["scoreboard", "players", "set", to, ..]
        | ["scoreboard", "players", "operation", to, _, "=", ..]
        | ["execute", "store", "result" | "success", "score", to, ..] => to,
        _ => return None,
    };
    (t.iter().filter(|t| **t == to).count() == 1).then_some(to)
}

type Holders = BTreeSet<String>;

/// Which private holders each file reads from its start on, and which are read
/// after it returns.
pub struct Liveness {
    read_from: BTreeMap<String, Holders>,
    read_after: BTreeMap<String, Holders>,
}

impl Liveness {
    pub fn of(files: &Files) -> Liveness {
        let mut live = Liveness {
            read_from: BTreeMap::new(),
            read_after: BTreeMap::new(),
        };
        let mut callers: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (name, lines) in files {
            for (callee, _) in lines.iter().filter_map(|line| call(line)) {
                callers.entry(callee).or_default().insert(name);
            }
        }
        // A file is scanned again when more is read after it or by one it calls.
        let mut work: BTreeSet<&str> = files.keys().map(String::as_str).collect();
        while let Some(name) = work.pop_last() {
            let Some((name, lines)) = files.get_key_value(name) else {
                continue;
            };
            let mut calls = Vec::new();
            let on_call = |callee: &str, after: &Holders| {
                calls.push((callee.to_string(), after.clone()));
            };
            let at_start = live.scan(name, lines, on_call, |_, _| {});
            for (callee, after) in calls {
                let Some((callee, _)) = files.get_key_value(&callee) else {
                    continue;
                };
                let old = live.read_after.entry(callee.clone()).or_default();
                let before = old.len();
                old.extend(after);
                if old.len() != before {
                    work.insert(callee);
                }
            }
            if live.read_from.get(name) != Some(&at_start) {
                live.read_from.insert(name.clone(), at_start);
                work.extend(callers.get(name.as_str()).into_iter().flatten());
            }
        }
        live
    }

    /// For every line, whether the holder `of` picks from it is read after it.
    pub fn read_later(
        &self,
        name: &str,
        lines: &[String],
        of: fn(&str) -> Option<&str>,
    ) -> Vec<bool> {
        let mut out = vec![false; lines.len()];
        let at_line = |i: usize, live: &Holders| {
            out[i] = of(&lines[i]).is_some_and(|holder| live.contains(holder));
        };
        self.scan(name, lines, |_, _| {}, at_line);
        out
    }

    /// Walks a file backwards and returns the holders read from its start on. Calls
    /// `at_line` with those read after each line. A write nobody reads counts as
    /// removed.
    fn scan(
        &self,
        name: &str,
        lines: &[String],
        mut on_call: impl FnMut(&str, &Holders),
        mut at_line: impl FnMut(usize, &Holders),
    ) -> Holders {
        let at_end = self.read_after.get(name).cloned().unwrap_or_default();
        let mut live = at_end.clone();
        for (i, line) in lines.iter().enumerate().rev() {
            at_line(i, &live);
            if let Some(holder) = pure_target(line) {
                if !live.contains(holder) {
                    continue;
                }
                let t: Vec<&str> = command(line).split_whitespace().collect();
                if t[2] == "set" || t.get(5) == Some(&"=") {
                    live.remove(holder);
                }
                live.extend(t[4..].iter().filter(|t| is_private(t)).map(|t| t.to_string()));
                continue;
            }
            // The line writes its result last, so anything it runs can still read it.
            let result = defined(line);
            if let Some(holder) = result {
                live.remove(holder);
            }
            if let Some((callee, returns)) = call(line) {
                on_call(callee, if returns { &at_end } else { &live });
                live.extend(self.read_from.get(callee).into_iter().flatten().cloned());
            }
            if command(line).contains("return ") {
                live.extend(at_end.iter().cloned());
            }
            let tokens = command(line).split_whitespace();
            let reads = tokens.filter(|t| is_private(t) && Some(*t) != result);
            live.extend(reads.map(str::to_string));
        }
        live
    }
}

/// Drops writes of private holders nobody reads.
pub fn remove_dead_writes(files: &mut Files) {
    let live = Liveness::of(files);
    for (name, lines) in files.iter_mut() {
        let mut read = live.read_later(name, lines, pure_target).into_iter();
        lines.retain(|line| {
            let read = read.next().expect("one answer per line");
            read || pure_target(line).is_none()
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn files(list: &[(&str, &[&str])]) -> Files {
        list.iter()
            .map(|(name, lines)| {
                (name.to_string(), lines.iter().map(|l| l.to_string()).collect())
            })
            .collect()
    }

    #[test]
    fn a_function_reads_the_score_its_result_replaces() {
        let set = "scoreboard players set $f0.r1 __d 1";
        let call = "execute store result score $f0.r1 __d run function d:sub";
        for (reads, kept) in [("say x", 2), ("scoreboard players get $f0.r1 __d", 3)] {
            let out = "scoreboard players operation #out o = $f0.r1 __d";
            let mut f = files(&[("d:x", &[set, call, out]), ("d:sub", &[reads])]);
            remove_dead_writes(&mut f);
            assert_eq!(f["d:x"].len(), kept);
        }
    }

    #[test]
    fn writes_read_after_a_call_returns_stay() {
        let mut f = files(&[
            (
                "d:x",
                &[
                    "scoreboard players set $f0.r1 __d 1",
                    "scoreboard players set $f0.r2 __d 1",
                    "function d:sub",
                    "scoreboard players operation #out o = $f0.r3 __d",
                    "scoreboard players operation #out o += $f0.r1 __d",
                ],
            ),
            (
                "d:sub",
                &[
                    "scoreboard players set $f0.r3 __d 5",
                    "scoreboard players add $f0.r4 __d 5",
                    "scoreboard players set $n.arg0 __d 5",
                ],
            ),
        ]);
        remove_dead_writes(&mut f);
        assert_eq!(f["d:x"].len(), 4);
        assert!(!f["d:x"].iter().any(|l| l.contains("$f0.r2")));
        assert_eq!(
            f["d:sub"],
            ["scoreboard players set $f0.r3 __d 5", "scoreboard players set $n.arg0 __d 5"]
        );
    }
}
