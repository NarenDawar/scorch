//! Last cleanup of the macro arguments in storage, over the finished files.
//!
//! `reuse_slots` tracks which registers each slot `m.v<k>` is known to equal. A store
//! of a register the slot already holds is dropped, and one whose value is in another
//! slot becomes a storage-to-storage copy (1 command instead of 2).
//! `remove_dead_writes` then drops register writes nobody reads any more.

use std::collections::{BTreeMap, BTreeSet};

use crate::macroize::written_holders;

type Files = BTreeMap<String, Vec<String>>;
/// Slot path (`m.v0`) to the registers with the same value.
type Slots = BTreeMap<String, BTreeSet<String>>;

/// A register `$f<n>.r<m>`; these are private to the generated code.
fn is_register(token: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    token
        .strip_prefix("$f")
        .and_then(|rest| rest.split_once(".r"))
        .is_some_and(|(f, r)| digits(f) && digits(r))
}

/// The line without the `$` that marks a macro line; empty for a comment.
fn command(line: &str) -> &str {
    let line = line.trim();
    if line.starts_with('#') {
        return "";
    }
    line.strip_prefix('$').unwrap_or(line)
}

/// `(slot, register)` of a line that stores a register as a macro argument.
fn slot_store<'a>(line: &'a str, storage: &str) -> Option<(&'a str, &'a str)> {
    let t: Vec<&str> = line.split_whitespace().collect();
    let ["execute", "store", "result", "storage", id, slot, "int", "1", "run", "scoreboard", "players", "get", reg, _] =
        t[..]
    else {
        return None;
    };
    (id == storage && slot.starts_with("m.v") && is_register(reg)).then_some((slot, reg))
}

/// The function a line calls, and whether the current file ends with that call.
fn call(line: &str) -> Option<(&str, bool)> {
    let t: Vec<&str> = command(line).split_whitespace().collect();
    let at = t.iter().position(|&t| t == "function")?;
    let returns = at >= 2 && t[at - 2..at] == ["return", "run"];
    Some((t.get(at + 1)?, returns))
}

/// Applies a line that is not a slot store or a call to the known slots.
fn step(slots: &mut Slots, line: &str) {
    let command = command(line);
    let t: Vec<&str> = command.split_whitespace().collect();
    let known = match t[..] {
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
    };
    // Any other command could run a function that uses the same slots.
    if !known {
        slots.clear();
        return;
    }
    for holder in written_holders(command) {
        for regs in slots.values_mut() {
            regs.remove(&holder);
        }
    }
    if let ["scoreboard", "players", "operation", to, obj, "=", from, from_obj] = t[..]
        && is_register(to)
        && is_register(from)
        && obj == from_obj
    {
        for regs in slots.values_mut() {
            if regs.contains(from) {
                regs.insert(to.to_string());
            }
        }
    }
}

/// Rewrites one file from the slots known at its start, and reports the slots known
/// at each call.
fn rewrite(
    lines: &[String],
    mut slots: Slots,
    storage: &str,
    mut on_call: impl FnMut(&str, &Slots),
) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        // Neighbouring stores do not depend on each other's order, so the ones that
        // read a slot go before the store that overwrites it.
        let mut run: Vec<(&str, &str)> = lines[i..]
            .iter()
            .map_while(|line| slot_store(line, storage))
            .collect();
        if run.is_empty() {
            let line = &lines[i];
            if let Some((name, returns)) = call(line) {
                on_call(name, &slots);
                if !returns {
                    slots.clear();
                }
            } else {
                step(&mut slots, line);
            }
            out.push(line.clone());
            i += 1;
            continue;
        }
        let first = i;
        i += run.len();
        let mut unique: BTreeSet<&str> = BTreeSet::new();
        if !run.iter().all(|(slot, _)| unique.insert(slot)) {
            for (slot, reg) in run {
                slots.insert(slot.to_string(), BTreeSet::from([reg.to_string()]));
            }
            out.extend_from_slice(&lines[first..i]);
            continue;
        }
        while !run.is_empty() {
            run.retain(|(slot, reg)| !slots.get(*slot).is_some_and(|regs| regs.contains(*reg)));
            let copy = run.iter().enumerate().find_map(|(at, (_, reg))| {
                let from = slots.iter().find(|(_, regs)| regs.contains(*reg))?;
                Some((at, from.0.clone(), from.1.clone()))
            });
            if let Some((at, from, regs)) = copy {
                let (slot, _) = run.remove(at);
                out.push(format!(
                    "data modify storage {storage} {slot} set from storage {storage} {from}"
                ));
                slots.insert(slot.to_string(), regs);
            } else if !run.is_empty() {
                let (slot, reg) = run.remove(0);
                let line = lines[first..i]
                    .iter()
                    .find(|line| slot_store(line, storage) == Some((slot, reg)));
                out.extend(line.cloned());
                slots.insert(slot.to_string(), BTreeSet::from([reg.to_string()]));
            }
        }
    }
    out
}

pub fn reuse_slots(files: &mut Files, protected: &BTreeSet<String>, storage: &str) {
    // Known slots at the start of each file: what all its callers agree on.
    let mut at_start: BTreeMap<String, Slots> = BTreeMap::new();
    let mut work: Vec<String> = Vec::new();
    for name in protected {
        at_start.insert(name.clone(), Slots::new());
        work.push(name.clone());
    }
    while let Some(name) = work.pop() {
        let Some(lines) = files.get(&name) else {
            continue;
        };
        rewrite(lines, at_start[&name].clone(), storage, |callee, slots| {
            let merged = match at_start.get(callee) {
                None => slots.clone(),
                Some(old) => old
                    .iter()
                    .filter_map(|(slot, regs)| {
                        let both: BTreeSet<String> =
                            regs.intersection(slots.get(slot)?).cloned().collect();
                        (!both.is_empty()).then(|| (slot.clone(), both))
                    })
                    .collect(),
            };
            if at_start.get(callee) != Some(&merged) {
                at_start.insert(callee.to_string(), merged);
                work.push(callee.to_string());
            }
        });
    }
    for (name, lines) in files.iter_mut() {
        let slots = at_start.remove(name).unwrap_or_default();
        *lines = rewrite(lines, slots, storage, |_, _| {});
    }
}

/// The register a line only writes or updates, if the line has no other effect.
fn pure_target(line: &str) -> Option<&str> {
    let t: Vec<&str> = command(line).split_whitespace().collect();
    match t[..] {
        ["scoreboard", "players", "set" | "add" | "remove", reg, _, _]
        | ["scoreboard", "players", "operation", reg, _, _, _, _]
            if is_register(reg) && t.get(5) != Some(&"><") =>
        {
            Some(reg)
        }
        _ => None,
    }
}

/// Walks a file backwards from the registers read after it. Returns those read from
/// its start on and the lines whose result is never read.
fn scan(
    lines: &[String],
    at_end: &BTreeSet<String>,
    read_from: &BTreeMap<String, BTreeSet<String>>,
    mut on_call: impl FnMut(&str, &BTreeSet<String>),
) -> (BTreeSet<String>, BTreeSet<usize>) {
    let mut live = at_end.clone();
    let mut dead = BTreeSet::new();
    for (i, line) in lines.iter().enumerate().rev() {
        if let Some(reg) = pure_target(line) {
            if !live.contains(reg) {
                dead.insert(i);
                continue;
            }
            let t: Vec<&str> = command(line).split_whitespace().collect();
            if t[2] == "set" || t.get(5) == Some(&"=") {
                live.remove(reg);
            }
            live.extend(t[4..].iter().filter(|t| is_register(t)).map(|t| t.to_string()));
            continue;
        }
        if let Some((name, returns)) = call(line) {
            on_call(name, if returns { at_end } else { &live });
            live.extend(read_from.get(name).into_iter().flatten().cloned());
        }
        if command(line).contains("return ") {
            live.extend(at_end.iter().cloned());
        }
        let tokens = command(line).split_whitespace();
        live.extend(tokens.filter(|t| is_register(t)).map(str::to_string));
    }
    (live, dead)
}

pub fn remove_dead_writes(files: &mut Files) {
    let mut read_from: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut read_after: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let nothing = BTreeSet::new();
    loop {
        let mut changed = false;
        for (name, lines) in files.iter() {
            let at_end = read_after.get(name).unwrap_or(&nothing).clone();
            let (live, _) = scan(lines, &at_end, &read_from, |callee, after| {
                let old = read_after.entry(callee.to_string()).or_default();
                let before = old.len();
                old.extend(after.iter().cloned());
                changed |= old.len() != before;
            });
            let old = read_from.entry(name.clone()).or_default();
            changed |= live.len() != old.len();
            *old = live;
        }
        if !changed {
            break;
        }
    }
    for (name, lines) in files.iter_mut() {
        let at_end = read_after.get(name).unwrap_or(&nothing);
        let (_, dead) = scan(lines, at_end, &read_from, |_, _| {});
        let mut i = 0;
        lines.retain(|_| {
            i += 1;
            !dead.contains(&(i - 1))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "d:__";

    fn store(k: u32, reg: &str) -> String {
        format!(
            "execute store result storage d:__ m.v{k} int 1 run scoreboard players get {reg} __d"
        )
    }

    fn copy(to: u32, from: u32) -> String {
        format!("data modify storage d:__ m.v{to} set from storage d:__ m.v{from}")
    }

    fn files(list: &[(&str, &[&str])]) -> Files {
        list.iter()
            .map(|(name, lines)| {
                (name.to_string(), lines.iter().map(|l| l.to_string()).collect())
            })
            .collect()
    }

    fn roots(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn previous_index_is_copied_between_slots() {
        let (v0, v1, first) = (store(0, "$f0.r2"), store(1, "$f0.r4"), store(1, "$f0.r9"));
        let body = "function d:body with storage d:__ m";
        let again = format!("execute if score $f0.r2 __d matches 0.. run return run {body}");
        let mut f = files(&[
            ("d:main", &[&v0, &first, body]),
            (
                "d:body",
                &[
                    "$scoreboard players operation $a.a.$(v1) __d = $a.a.$(v0) __d",
                    "scoreboard players operation $f0.r4 __d = $f0.r2 __d",
                    "scoreboard players remove $f0.r2 __d 1",
                    &v0,
                    &v1,
                    &again,
                ],
            ),
        ]);
        reuse_slots(&mut f, &roots(&["d:main"]), S);
        assert_eq!(f["d:main"], [&v0, &first, body]);
        assert_eq!(f["d:body"][3..], [copy(1, 0), v0, again.clone()]);
        remove_dead_writes(&mut f);
        assert_eq!(f["d:body"].len(), 5);
        assert_eq!(f["d:body"][1], "scoreboard players remove $f0.r2 __d 1");
    }

    #[test]
    fn a_slot_is_only_known_when_all_callers_agree() {
        let (a, b) = (store(0, "$f0.r1"), store(0, "$f0.r2"));
        let sub = "function d:sub with storage d:__ m";
        for (second, kept) in [(&a, 0), (&b, 1)] {
            let mut f = files(&[
                ("d:x", &[&a, sub]),
                ("d:y", &[second, sub]),
                ("d:sub", &[&a, "$say $(v0)"]),
            ]);
            reuse_slots(&mut f, &roots(&["d:x", "d:y"]), S);
            assert_eq!(f["d:sub"].len(), 1 + kept);
        }
    }

    #[test]
    fn unknown_commands_and_writes_forget_slots() {
        let a = store(0, "$f0.r1");
        for (between, kept) in [
            ("say hi", true),
            ("function d:other", true),
            ("execute as @a run function x:y", true),
            ("execute if entity @a run scoreboard players set #a b 1", true),
            ("scoreboard players add $f0.r1 __d 1", true),
            ("execute if score $f0.r2 __d matches 1 run scoreboard players set $f0.r1 __d 1", true),
            ("execute store result score $f0.r1 __d run data get storage d:__ s[-1].h0", true),
            ("scoreboard players add $f0.r2 __d 1", false),
            ("data remove storage d:__ s[-1]", false),
            ("execute if score $f0.r2 __d matches 1 run return run function d:other", false),
        ] {
            let mut f = files(&[("d:x", &[&a, between, &a]), ("d:other", &["say x"])]);
            reuse_slots(&mut f, &roots(&["d:x"]), S);
            assert_eq!(f["d:x"].len(), if kept { 3 } else { 2 }, "{between}");
        }
    }

    #[test]
    fn swapped_slots_keep_their_values() {
        let (a0, b1, b0, a1) = (
            store(0, "$f0.r1"),
            store(1, "$f0.r2"),
            store(0, "$f0.r2"),
            store(1, "$f0.r1"),
        );
        let mut f = files(&[("d:x", &[&a0, &b1, "scoreboard players add $f0.r3 __d 1", &b0, &a1])]);
        reuse_slots(&mut f, &roots(&["d:x"]), S);
        assert_eq!(f["d:x"][3..], [copy(0, 1), a1]);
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
                    "scoreboard players set $f1.p0 __d 5",
                ],
            ),
        ]);
        remove_dead_writes(&mut f);
        assert_eq!(f["d:x"].len(), 4);
        assert!(!f["d:x"].iter().any(|l| l.contains("$f0.r2")));
        assert_eq!(
            f["d:sub"],
            ["scoreboard players set $f0.r3 __d 5", "scoreboard players set $f1.p0 __d 5"]
        );
    }
}
