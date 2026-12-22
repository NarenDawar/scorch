use std::collections::{BTreeMap, HashMap, HashSet};

use crate::SimError;
use crate::cmd::{
    Cmd, CmpKind, Cond, DataOp, ExecPart, Holder, OpKind, Range, normalize_resloc,
};
use crate::cost::cost_of;
use crate::nbt::{self, Nbt, Path};
use crate::pack::Pack;
use crate::parse::parse_line;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunStats {
    pub commands: u64,
    pub max_depth: u32,
}

struct Frame {
    func: String,
    pc: usize,
    cont_base: usize,
    macro_args: Option<BTreeMap<String, Nbt>>,
}

enum Store {
    Result(Holder),
    Success(Holder),
    ResultStorage { storage: String, path: Path },
}

enum Cont {
    Execute(Vec<Store>),
    ReturnRun,
}

struct State {
    frames: Vec<Frame>,
    conts: Vec<Cont>,
    total: u64,
    max_depth: u32,
    result: (bool, i32),
}

pub struct Machine {
    pack: Pack,
    objectives: HashSet<String>,
    scores: HashMap<String, HashMap<String, i32>>,
    pub storage: BTreeMap<String, Nbt>,
    pub raw_log: Vec<String>,
    pub stubs: HashMap<String, bool>,
    pub chain_limit: u64,
}

impl Machine {
    pub fn new(pack: Pack) -> Machine {
        Machine {
            pack,
            objectives: HashSet::new(),
            scores: HashMap::new(),
            storage: BTreeMap::new(),
            raw_log: Vec::new(),
            stubs: HashMap::new(),
            chain_limit: 65_536,
        }
    }

    pub fn call(&mut self, func: &str) -> Result<RunStats, SimError> {
        let key = normalize_resloc(func);
        if !self.pack.functions.contains_key(&key) {
            return Err(SimError::UnknownFunction(func.to_string()));
        }
        let mut st = State {
            frames: vec![Frame {
                func: key,
                pc: 0,
                cont_base: 0,
                macro_args: None,
            }],
            conts: Vec::new(),
            total: 0,
            max_depth: 1,
            result: (true, 0),
        };
        self.charge(&mut st, 1)?;
        self.run_state(&mut st)?;
        Ok(RunStats {
            commands: st.total,
            max_depth: st.max_depth,
        })
    }

    pub fn run_tag(&mut self, tag: &str) -> Result<RunStats, SimError> {
        let stripped = tag.strip_prefix('#').unwrap_or(tag);
        let key = normalize_resloc(stripped);
        let funcs = self
            .pack
            .tags
            .get(&key)
            .cloned()
            .ok_or_else(|| SimError::UnknownFunction(tag.to_string()))?;
        let mut st = State {
            frames: Vec::new(),
            conts: Vec::new(),
            total: 0,
            max_depth: 0,
            result: (true, 0),
        };
        for fname in funcs {
            if fname.starts_with('#') {
                return Err(SimError::UnknownFunction(fname));
            }
            let fkey = normalize_resloc(&fname);
            if !self.pack.functions.contains_key(&fkey) {
                return Err(SimError::UnknownFunction(fname));
            }
            st.frames.push(Frame {
                func: fkey,
                pc: 0,
                cont_base: st.conts.len(),
                macro_args: None,
            });
            self.note_depth(&mut st);
            self.charge(&mut st, 1)?;
            self.run_state(&mut st)?;
        }
        Ok(RunStats {
            commands: st.total,
            max_depth: st.max_depth,
        })
    }

    pub fn score(&self, holder: &str, obj: &str) -> Option<i32> {
        self.get_score(holder, obj)
    }

    pub fn set_score(&mut self, holder: &str, obj: &str, v: i32) {
        self.objectives.insert(obj.to_string());
        self.put_score(holder, obj, v);
    }

    fn get_score(&self, holder: &str, obj: &str) -> Option<i32> {
        self.scores
            .get(holder)
            .and_then(|m| m.get(obj))
            .copied()
    }

    fn put_score(&mut self, holder: &str, obj: &str, v: i32) {
        self.scores
            .entry(holder.to_string())
            .or_default()
            .insert(obj.to_string(), v);
    }

    fn require_objective(&self, obj: &str) -> Result<(), SimError> {
        if self.objectives.contains(obj) {
            Ok(())
        } else {
            Err(SimError::MissingObjective(obj.to_string()))
        }
    }

    fn charge(&self, st: &mut State, amount: u64) -> Result<(), SimError> {
        st.total = st.total.saturating_add(amount);
        if st.total > self.chain_limit {
            let function = st
                .frames
                .last()
                .map(|f| f.func.clone())
                .unwrap_or_default();
            return Err(SimError::ChainLimit { function });
        }
        Ok(())
    }

    fn note_depth(&self, st: &mut State) {
        let depth = st.frames.len() as u32;
        if depth > st.max_depth {
            st.max_depth = depth;
        }
    }

    fn run_state(&mut self, st: &mut State) -> Result<(), SimError> {
        while !st.frames.is_empty() {
            let idx = st.frames.len() - 1;
            let func = st.frames[idx].func.clone();
            let pc = st.frames[idx].pc;
            let cmd = self
                .pack
                .functions
                .get(&func)
                .and_then(|body| body.get(pc).cloned());
            match cmd {
                None => {
                    st.frames.pop();
                    // Falling off the end of a function yields result 0.
                    self.finish_command(st, (true, 0))?;
                }
                Some(cmd) => {
                    st.frames[idx].pc += 1;
                    self.start_cmd(st, cmd)?;
                }
            }
        }
        Ok(())
    }

    fn finish_command(&mut self, st: &mut State, mut result: (bool, i32)) -> Result<(), SimError> {
        loop {
            let base = st.frames.last().map_or(0, |f| f.cont_base);
            if st.conts.len() <= base {
                st.result = result;
                return Ok(());
            }
            match st.conts.pop() {
                None => {
                    st.result = result;
                    return Ok(());
                }
                Some(Cont::Execute(stores)) => {
                    result = self.apply_stores(stores, result)?;
                }
                Some(Cont::ReturnRun) => {
                    // Q8: `return run C` runs C, then ends the current function.
                    st.frames.pop();
                    // The function's result is C's result; deliver it to any
                    // caller-side continuation or the parent frame.
                }
            }
        }
    }

    fn apply_stores(
        &mut self,
        stores: Vec<Store>,
        result: (bool, i32),
    ) -> Result<(bool, i32), SimError> {
        for store in stores {
            match store {
                Store::Result(h) => {
                    self.require_objective(&h.obj)?;
                    self.put_score(&h.name, &h.obj, result.1);
                }
                Store::Success(h) => {
                    self.require_objective(&h.obj)?;
                    // Q5: booleans are materialized as 1/0 by `store success`.
                    self.put_score(&h.name, &h.obj, if result.0 { 1 } else { 0 });
                }
                Store::ResultStorage { storage, path } => {
                    let root = self
                        .storage
                        .entry(storage)
                        .or_insert_with(|| Nbt::Compound(BTreeMap::new()));
                    nbt::set(root, &path, Nbt::Int(result.1)).map_err(SimError::Storage)?;
                }
            }
        }
        Ok(result)
    }

    fn start_cmd(&mut self, st: &mut State, cmd: Cmd) -> Result<(), SimError> {
        let cost = cost_of(&cmd);
        match cmd {
            Cmd::Execute(parts, run) => {
                // Q13/Q15/Q16/Q20: each `if`/`unless` part counts toward the
                // line. `execute ... run C` counts 1 + max(k-1, 0) and charges
                // C on its own only when every condition passes; `execute`
                // with no `run` counts 1 + max(k-1, 0) plus 1 if it stores.
                let k = parts
                    .iter()
                    .filter(|p| matches!(p, ExecPart::If(_) | ExecPart::Unless(_)))
                    .count() as u64;
                let has_store = parts.iter().any(|p| {
                    matches!(
                        p,
                        ExecPart::StoreResult(_)
                            | ExecPart::StoreSuccess(_)
                            | ExecPart::StoreResultStorage { .. }
                    )
                });
                let line_cost = if run.is_some() {
                    1 + k.saturating_sub(1)
                } else {
                    1 + k.saturating_sub(1) + u64::from(has_store)
                };
                self.charge(st, line_cost)?;
                let mut all_ok = true;
                let mut stores = Vec::new();
                for part in parts {
                    match part {
                        ExecPart::If(cond) => {
                            if all_ok && !self.eval_cond(&cond)? {
                                all_ok = false;
                            }
                        }
                        ExecPart::Unless(cond) => {
                            if all_ok && self.eval_cond(&cond)? {
                                all_ok = false;
                            }
                        }
                        ExecPart::StoreResult(h) => stores.push(Store::Result(h)),
                        ExecPart::StoreSuccess(h) => stores.push(Store::Success(h)),
                        ExecPart::StoreResultStorage { storage, path } => {
                            stores.push(Store::ResultStorage { storage, path })
                        }
                    }
                }
                if all_ok {
                    if let Some(inner) = run {
                        st.conts.push(Cont::Execute(stores));
                        self.start_cmd(st, *inner)?;
                    } else {
                        let result = self.apply_stores(stores, (true, 1))?;
                        self.finish_command(st, result)?;
                    }
                } else {
                    let result = self.apply_stores(stores, (false, 0))?;
                    self.finish_command(st, result)?;
                }
            }
            Cmd::ReturnRun(inner) => {
                // Q7: `return run C` costs only cost(C).
                st.conts.push(Cont::ReturnRun);
                self.start_cmd(st, *inner)?;
            }
            Cmd::Function(loc) => {
                let key = loc.0;
                if !self.pack.functions.contains_key(&key) {
                    return Err(SimError::UnknownFunction(key));
                }
                self.charge(st, cost)?;
                let cont_base = st.conts.len();
                st.frames.push(Frame {
                    func: key,
                    pc: 0,
                    cont_base,
                    macro_args: None,
                });
                self.note_depth(st);
            }
            Cmd::FunctionWith { loc, storage, path } => {
                let key = loc.0;
                if !self.pack.functions.contains_key(&key) {
                    return Err(SimError::UnknownFunction(key));
                }
                let root = self
                    .storage
                    .get(&storage)
                    .ok_or_else(|| SimError::Storage(format!("missing storage `{storage}`")))?;
                let value = match &path {
                    Some(path) => nbt::get(root, path).map_err(SimError::Storage)?,
                    None => root,
                };
                let Nbt::Compound(map) = value else {
                    return Err(SimError::Storage(format!(
                        "macro arguments for `{key}` are not a compound"
                    )));
                };
                let args = map.clone();
                self.charge(st, cost)?;
                let cont_base = st.conts.len();
                st.frames.push(Frame {
                    func: key,
                    pc: 0,
                    cont_base,
                    macro_args: Some(args),
                });
                self.note_depth(st);
            }
            Cmd::Macro(template) => {
                self.run_macro(st, &template)?;
            }
            Cmd::DataModify {
                storage,
                path,
                op,
                value,
            } => {
                self.charge(st, cost)?;
                let root = self
                    .storage
                    .entry(storage)
                    .or_insert_with(|| Nbt::Compound(BTreeMap::new()));
                let result = match op {
                    DataOp::Set => nbt::set(root, &path, value),
                    DataOp::Append => nbt::append(root, &path, value),
                };
                result.map_err(SimError::Storage)?;
                self.finish_command(st, (true, 1))?;
            }
            Cmd::DataCopy {
                storage,
                path,
                from_storage,
                from_path,
            } => {
                self.charge(st, cost)?;
                let source = self
                    .storage
                    .get(&from_storage)
                    .and_then(|root| nbt::get(root, &from_path).ok())
                    .cloned();
                let copied = source.is_some();
                if let Some(value) = source {
                    let root = self
                        .storage
                        .entry(storage)
                        .or_insert_with(|| Nbt::Compound(BTreeMap::new()));
                    nbt::set(root, &path, value).map_err(SimError::Storage)?;
                }
                self.finish_command(st, (copied, i32::from(copied)))?;
            }
            Cmd::DataRemove { storage, path } => {
                self.charge(st, cost)?;
                let removed = match self.storage.get_mut(&storage) {
                    Some(root) => nbt::remove(root, &path),
                    None => false,
                };
                let result = if removed { (true, 1) } else { (false, 0) };
                self.finish_command(st, result)?;
            }
            Cmd::DataGet { storage, path } => {
                self.charge(st, cost)?;
                let root = self
                    .storage
                    .get(&storage)
                    .ok_or_else(|| SimError::Storage(format!("missing storage `{storage}`")))?;
                let value = nbt::get(root, &path).map_err(SimError::Storage)?;
                let Nbt::Int(value) = value else {
                    return Err(SimError::Storage(format!(
                        "data get storage `{storage}` did not resolve to an int"
                    )));
                };
                let value = *value;
                self.finish_command(st, (true, value))?;
            }
            Cmd::FunctionTag(loc) => {
                let key = loc.0;
                let funcs = self
                    .pack
                    .tags
                    .get(&key)
                    .cloned()
                    .ok_or_else(|| SimError::UnknownFunction(format!("#{key}")))?;
                for f in &funcs {
                    if !self.pack.functions.contains_key(f) {
                        return Err(SimError::UnknownFunction(f.clone()));
                    }
                }
                self.charge(st, cost)?;
                let caller_depth = st.frames.len() as u32;
                let mut result = (true, 0);
                for f in funcs {
                    let mut sub = State {
                        frames: vec![Frame {
                            func: f,
                            pc: 0,
                            cont_base: 0,
                            macro_args: None,
                        }],
                        conts: Vec::new(),
                        total: st.total,
                        max_depth: 1,
                        result: (true, 0),
                    };
                    self.run_state(&mut sub)?;
                    st.total = sub.total;
                    st.max_depth = st.max_depth.max(caller_depth + sub.max_depth);
                    result = sub.result;
                }
                self.finish_command(st, result)?;
            }
            Cmd::Return(value) => {
                self.charge(st, cost)?;
                st.frames.pop();
                self.finish_command(st, (true, value))?;
            }
            Cmd::ReturnFail => {
                self.charge(st, cost)?;
                st.frames.pop();
                self.finish_command(st, (false, 0))?;
            }
            Cmd::Raw(text) => {
                self.charge(st, cost)?;
                self.raw_log.push(text);
                self.finish_command(st, (true, 1))?;
            }
            Cmd::ObjectiveAdd(name) => {
                self.charge(st, cost)?;
                self.objectives.insert(name);
                self.finish_command(st, (true, 1))?;
            }
            Cmd::Set(h, value) => {
                self.charge(st, cost)?;
                self.require_objective(&h.obj)?;
                self.put_score(&h.name, &h.obj, value);
                self.finish_command(st, (true, value))?;
            }
            Cmd::Add(h, amount) => {
                self.charge(st, cost)?;
                self.require_objective(&h.obj)?;
                let cur = self.get_score(&h.name, &h.obj).unwrap_or(0);
                let value = cur.wrapping_add(amount);
                self.put_score(&h.name, &h.obj, value);
                self.finish_command(st, (true, value))?;
            }
            Cmd::Remove(h, amount) => {
                self.charge(st, cost)?;
                self.require_objective(&h.obj)?;
                let cur = self.get_score(&h.name, &h.obj).unwrap_or(0);
                let value = cur.wrapping_sub(amount);
                self.put_score(&h.name, &h.obj, value);
                self.finish_command(st, (true, value))?;
            }
            Cmd::Get(h) => {
                self.charge(st, cost)?;
                self.require_objective(&h.obj)?;
                let value = self.get_score(&h.name, &h.obj).unwrap_or(0);
                self.finish_command(st, (true, value))?;
            }
            Cmd::Op(target, kind, source) => {
                self.charge(st, cost)?;
                let result = self.eval_op(&target, kind, &source)?;
                self.finish_command(st, result)?;
            }
        }
        Ok(())
    }

    fn run_macro(&mut self, st: &mut State, template: &str) -> Result<(), SimError> {
        let text = {
            let frame = st
                .frames
                .last()
                .ok_or_else(|| SimError::Macro("macro line outside a function".into()))?;
            let args = frame.macro_args.as_ref().ok_or_else(|| {
                SimError::Macro("macro line in function called without `with storage`".into())
            })?;
            substitute_macro(template, args)?
        };
        let cmd = parse_line(&text)
            .map_err(|err| SimError::Macro(format!("`{text}`: {}", err.msg)))?;
        match cmd {
            Some(cmd) => self.start_cmd(st, cmd)?,
            None => self.finish_command(st, (true, 0))?,
        }
        Ok(())
    }

    fn eval_op(
        &mut self,
        target: &Holder,
        kind: OpKind,
        source: &Holder,
    ) -> Result<(bool, i32), SimError> {
        self.require_objective(&target.obj)?;
        self.require_objective(&source.obj)?;
        // Q11: an unset holder read as an operation source is 0.
        let src = self.get_score(&source.name, &source.obj).unwrap_or(0);
        let tgt = self.get_score(&target.name, &target.obj).unwrap_or(0);
        let value = match kind {
            OpKind::Assign => src,
            OpKind::Add => tgt.wrapping_add(src),
            OpKind::Sub => tgt.wrapping_sub(src),
            OpKind::Mul => tgt.wrapping_mul(src),
            OpKind::Div => {
                // Q2: divide by zero leaves the target unchanged and fails.
                if src == 0 {
                    return Ok((false, 0));
                }
                // Q1: floor division.
                floor_div(tgt, src)
            }
            OpKind::Mod => {
                if src == 0 {
                    return Ok((false, 0));
                }
                // Q1: floor modulo.
                floor_mod(tgt, src)
            }
            OpKind::Min => tgt.min(src),
            OpKind::Max => tgt.max(src),
            OpKind::Swap => {
                self.put_score(&target.name, &target.obj, src);
                self.put_score(&source.name, &source.obj, tgt);
                return Ok((true, src));
            }
        };
        self.put_score(&target.name, &target.obj, value);
        Ok((true, value))
    }

    fn eval_cond(&self, cond: &Cond) -> Result<bool, SimError> {
        match cond {
            Cond::Raw(text) => self
                .stubs
                .get(text)
                .copied()
                .ok_or_else(|| SimError::UnstubbedCondition(text.clone())),
            Cond::ScoreCmp(a, cmp, b) => {
                self.require_objective(&a.obj)?;
                self.require_objective(&b.obj)?;
                let av = self.get_score(&a.name, &a.obj).unwrap_or(0);
                let bv = self.get_score(&b.name, &b.obj).unwrap_or(0);
                Ok(match cmp {
                    CmpKind::Lt => av < bv,
                    CmpKind::Le => av <= bv,
                    CmpKind::Eq => av == bv,
                    CmpKind::Ge => av >= bv,
                    CmpKind::Gt => av > bv,
                })
            }
            Cond::ScoreMatches(h, range) => {
                self.require_objective(&h.obj)?;
                let v = self.get_score(&h.name, &h.obj).unwrap_or(0);
                Ok(range_matches(v, *range))
            }
        }
    }
}

fn substitute_macro(template: &str, args: &BTreeMap<String, Nbt>) -> Result<String, SimError> {
    let mut out = String::new();
    let mut rest = template;
    while let Some(pos) = rest.find("$(") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 2..];
        let close = after
            .find(')')
            .ok_or_else(|| SimError::Macro(format!("unterminated macro in `{template}`")))?;
        let name = &after[..close];
        let value = args
            .get(name)
            .ok_or_else(|| SimError::Macro(format!("missing macro argument `{name}`")))?;
        match value {
            Nbt::Int(v) => out.push_str(&v.to_string()),
            Nbt::Str(s) => out.push_str(s),
            _ => {
                return Err(SimError::Macro(format!(
                    "macro argument `{name}` is not an int or string"
                )));
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn range_matches(v: i32, range: Range) -> bool {
    let ok_min = range.min.is_none_or(|m| v >= m);
    let ok_max = range.max.is_none_or(|m| v <= m);
    ok_min && ok_max
}

// Q1/Q4: floor division with 32-bit wrapping arithmetic.
fn floor_div(a: i32, b: i32) -> i32 {
    debug_assert!(b != 0);
    let q = a.wrapping_div(b);
    let r = a.wrapping_rem(b);
    if r != 0 && ((r < 0) != (b < 0)) {
        q.wrapping_sub(1)
    } else {
        q
    }
}

// Q1/Q4: floor modulo with 32-bit wrapping arithmetic.
fn floor_mod(a: i32, b: i32) -> i32 {
    debug_assert!(b != 0);
    let r = a.wrapping_rem(b);
    if r != 0 && ((r < 0) != (b < 0)) {
        r.wrapping_add(b)
    } else {
        r
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::pack::load_pack;

    fn write_function(root: &Path, key: &str, body: &str) {
        let (ns, path) = key.split_once(':').unwrap();
        let mut dir = root.join("data").join(ns).join("function");
        let mut parts: Vec<&str> = path.split('/').collect();
        let file = parts.pop().unwrap();
        for part in parts {
            dir = dir.join(part);
        }
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("{file}.mcfunction")), body).unwrap();
    }

    fn machine(funcs: &[(&str, &str)]) -> Machine {
        let dir = tempfile::tempdir().unwrap();
        for (key, body) in funcs {
            write_function(dir.path(), key, body);
        }
        Machine::new(load_pack(dir.path()).unwrap())
    }

    fn machine_with_tag(funcs: &[(&str, &str)], tag: &str, values: &[&str]) -> Machine {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for (key, body) in funcs {
            write_function(root, key, body);
        }
        let (ns, path) = tag.split_once(':').unwrap();
        let tag_dir = root
            .join("data")
            .join(ns)
            .join("tags")
            .join("function");
        fs::create_dir_all(&tag_dir).unwrap();
        let vals = values
            .iter()
            .map(|v| format!("\"{v}\""))
            .collect::<Vec<_>>()
            .join(",");
        fs::write(
            tag_dir.join(format!("{path}.json")),
            format!("{{\"values\":[{vals}]}}"),
        )
        .unwrap();
        Machine::new(load_pack(root).unwrap())
    }

    #[test]
    fn loop_sums_squares() {
        let mut m = machine(&[
            (
                "d:main",
                "scoreboard objectives add v dummy\nscoreboard players set $t v 0\nscoreboard players set $i v 0\nfunction d:loop",
            ),
            (
                "d:loop",
                "scoreboard players operation $x v = $i v\nscoreboard players operation $x v *= $i v\nscoreboard players operation $t v += $x v\nscoreboard players add $i v 1\nexecute if score $i v matches ..9 run function d:loop",
            ),
        ]);
        let s = m.call("d:main").unwrap();
        assert_eq!(m.score("$t", "v"), Some(285));
        // Q7 cost: invocation 1 + main's 4 lines + 9 iterations x 6
        // (4 ops + execute 1 + nested `function` line 1) + final iteration of 5
        // (4 ops + a failing execute).
        assert_eq!(s.commands, 64);
    }

    fn exec_cost(body: &str, a: i32, b: i32) -> u64 {
        let mut m = machine(&[("d:main", body)]);
        m.set_score("$a", "o", a);
        m.set_score("$b", "o", b);
        m.set_score("$x", "o", 0);
        m.set_score("$r", "o", 0);
        // Subtract the top-level invocation (Q7: counts 1).
        m.call("d:main").unwrap().commands - 1
    }

    #[test]
    fn cost_chain_two_true() {
        let cost = exec_cost(
            "execute if score $a o matches 1 if score $b o matches 1 run scoreboard players add $x o 1",
            1,
            1,
        );
        assert_eq!(cost, 3);
    }

    #[test]
    fn cost_chain_fail_first() {
        let cost = exec_cost(
            "execute if score $a o matches 1 if score $b o matches 1 run scoreboard players add $x o 1",
            0,
            1,
        );
        assert_eq!(cost, 2);
    }

    #[test]
    fn cost_chain_fail_second() {
        let cost = exec_cost(
            "execute if score $a o matches 1 if score $b o matches 1 run scoreboard players add $x o 1",
            1,
            0,
        );
        assert_eq!(cost, 2);
    }

    #[test]
    fn cost_store_success_no_run() {
        let body = "execute store success score $r o if score $a o matches 1";
        assert_eq!(exec_cost(body, 1, 1), 2);
        assert_eq!(exec_cost(body, 0, 1), 2);
    }

    #[test]
    fn cost_store_result_run() {
        let cost = exec_cost(
            "execute store result score $r o run scoreboard players add $x o 1",
            1,
            1,
        );
        assert_eq!(cost, 2);
    }

    #[test]
    fn cost_single_if_fail() {
        let cost = exec_cost(
            "execute if score $a o matches 1 run scoreboard players add $x o 1",
            0,
            1,
        );
        assert_eq!(cost, 1);
    }

    #[test]
    fn runaway_hits_chain_limit() {
        let mut m = machine(&[("d:spin", "function d:spin")]);
        assert_eq!(
            m.call("d:spin").unwrap_err(),
            SimError::ChainLimit {
                function: "d:spin".into()
            }
        );
    }

    #[test]
    fn division_matches_semantics_doc() {
        let mut m = machine(&[(
            "d:main",
            "scoreboard objectives add o dummy\n\
             scoreboard players set a o -7\n\
             scoreboard players set b o 2\n\
             scoreboard players operation a o /= b o\n\
             scoreboard players set c o 7\n\
             scoreboard players set d o -2\n\
             scoreboard players operation c o /= d o\n\
             scoreboard players set e o -7\n\
             scoreboard players set f o 2\n\
             scoreboard players operation e o %= f o\n\
             scoreboard players set g o 7\n\
             scoreboard players set h o -2\n\
             scoreboard players operation g o %= h o\n\
             scoreboard players set p o 7\n\
             scoreboard players set z o 0\n\
             scoreboard players operation p o /= z o\n\
             scoreboard players set q o 7\n\
             scoreboard players operation q o %= z o\n\
             scoreboard players set x o 7\n\
             scoreboard players set zero o 0\n\
             scoreboard players set ok o 99\n\
             execute store success score ok o run scoreboard players operation x o /= zero o",
        )]);
        m.call("d:main").unwrap();
        assert_eq!(m.score("a", "o"), Some(-4));
        assert_eq!(m.score("c", "o"), Some(-4));
        assert_eq!(m.score("e", "o"), Some(1));
        assert_eq!(m.score("g", "o"), Some(-1));
        assert_eq!(m.score("p", "o"), Some(7));
        assert_eq!(m.score("q", "o"), Some(7));
        assert_eq!(m.score("x", "o"), Some(7));
        assert_eq!(m.score("ok", "o"), Some(0));
    }

    #[test]
    fn overflow_wraps() {
        let mut m = machine(&[(
            "d:main",
            "scoreboard objectives add o dummy\n\
             scoreboard players set a o 2147483647\n\
             scoreboard players add a o 1\n\
             scoreboard players set b o 65536\n\
             scoreboard players operation b o *= b o\n\
             scoreboard players set c o -2147483648\n\
             scoreboard players set d o -1\n\
             scoreboard players operation c o *= d o",
        )]);
        m.call("d:main").unwrap();
        assert_eq!(m.score("a", "o"), Some(i32::MIN));
        assert_eq!(m.score("b", "o"), Some(0));
        assert_eq!(m.score("c", "o"), Some(i32::MIN));
    }

    #[test]
    fn store_success_uses_stub() {
        let mut m = machine(&[(
            "d:main",
            "scoreboard objectives add o dummy\n\
             scoreboard players set v o 9\n\
             execute store success score v o if entity @s[tag=boss]",
        )]);
        m.stubs.insert("entity @s[tag=boss]".into(), true);
        m.call("d:main").unwrap();
        assert_eq!(m.score("v", "o"), Some(1));

        m.stubs.insert("entity @s[tag=boss]".into(), false);
        m.call("d:main").unwrap();
        assert_eq!(m.score("v", "o"), Some(0));

        m.stubs.clear();
        assert_eq!(
            m.call("d:main").unwrap_err(),
            SimError::UnstubbedCondition("entity @s[tag=boss]".into())
        );
    }

    #[test]
    fn return_run_stops_caller() {
        let mut m = machine(&[
            (
                "d:main",
                "scoreboard objectives add o dummy\n\
                 scoreboard players set a o 0\n\
                 return run function d:x\n\
                 scoreboard players set a o 5",
            ),
            ("d:x", "scoreboard players set b o 7\nreturn 3"),
        ]);
        m.call("d:main").unwrap();
        assert_eq!(m.score("a", "o"), Some(0));
        assert_eq!(m.score("b", "o"), Some(7));
    }

    #[test]
    fn function_result_feeds_store() {
        let mut m = machine(&[
            (
                "d:main",
                "scoreboard objectives add o dummy\n\
                 execute store result score r o run function d:ret\n\
                 execute store result score n o run function d:no_ret",
            ),
            ("d:ret", "return 42"),
            ("d:no_ret", "scoreboard players set q o 1"),
        ]);
        m.call("d:main").unwrap();
        assert_eq!(m.score("r", "o"), Some(42));
        assert_eq!(m.score("n", "o"), Some(0));
    }

    #[test]
    fn tags_run_in_order() {
        let mut m = machine_with_tag(
            &[
                (
                    "d:a",
                    "scoreboard objectives add o dummy\nscoreboard players set k o 1",
                ),
                (
                    "d:b",
                    "scoreboard players set m o 10\nscoreboard players operation k o *= m o",
                ),
            ],
            "minecraft:load",
            &["d:a", "d:b"],
        );
        let s = m.run_tag("minecraft:load").unwrap();
        assert_eq!(m.score("k", "o"), Some(10));
        assert_eq!(s.commands, 6);
    }

    #[test]
    fn raw_commands_logged() {
        let mut m = machine(&[("d:main", "say hi")]);
        let s = m.call("d:main").unwrap();
        assert_eq!(m.raw_log, vec!["say hi".to_string()]);
        assert_eq!(s.commands, 2);
    }

    #[test]
    fn unset_reads_as_zero() {
        let mut m = machine(&[(
            "d:main",
            "scoreboard objectives add o dummy\n\
             scoreboard players set x o 7\n\
             scoreboard players operation x o += u o\n\
             scoreboard players set y o 9\n\
             scoreboard players operation y o = u o",
        )]);
        m.call("d:main").unwrap();
        assert_eq!(m.score("x", "o"), Some(7));
        assert_eq!(m.score("y", "o"), Some(0));
    }

    #[test]
    fn unset_score_condition_reads_zero() {
        let mut m = machine(&[(
            "d:main",
            "scoreboard objectives add o dummy\n\
             execute if score $x o matches 0 run scoreboard players set $r o 1\n\
             execute if score $x o = $y o run scoreboard players set $s o 1",
        )]);
        m.call("d:main").unwrap();
        assert_eq!(m.score("$r", "o"), Some(1));
        assert_eq!(m.score("$s", "o"), Some(1));
    }

    #[test]
    fn tag_call_inside_function() {
        let mut m = machine_with_tag(
            &[
                ("t:a", "scoreboard players add $n o 1"),
                ("t:b", "scoreboard players add $n o 10"),
                (
                    "t:main",
                    "scoreboard objectives add o dummy\n\
                     function #t:all\n\
                     scoreboard players add $n o 100",
                ),
                (
                    "t:stored",
                    "scoreboard objectives add o dummy\n\
                     execute store result score $r o run function #t:all\n\
                     scoreboard players set $done o 1",
                ),
            ],
            "t:all",
            &["t:a", "t:b"],
        );
        let stats = m.call("t:main").unwrap();
        assert_eq!(m.score("$n", "o"), Some(111));
        assert_eq!(stats.max_depth, 2);
        m.call("t:stored").unwrap();
        assert_eq!(m.score("$done", "o"), Some(1));
    }

    #[test]
    fn store_result_of_scoreboard_ops() {
        let mut m = machine(&[
            (
                "d:set",
                "scoreboard objectives add o dummy\n\
                 execute store result score $r o run scoreboard players set $a o 7",
            ),
            (
                "d:add",
                "execute store result score $r o run scoreboard players add $a o 5",
            ),
            (
                "d:op",
                "scoreboard players set $b o 3\n\
                 execute store result score $r o run scoreboard players operation $a o *= $b o",
            ),
        ]);
        m.call("d:set").unwrap();
        assert_eq!(m.score("$r", "o"), Some(7));
        m.call("d:add").unwrap();
        assert_eq!(m.score("$r", "o"), Some(12));
        m.call("d:op").unwrap();
        assert_eq!(m.score("$r", "o"), Some(36));
    }

    #[test]
    fn missing_objective_is_an_error() {
        let mut m = machine(&[(
            "d:main",
            "scoreboard players operation x nope += y nope",
        )]);
        assert_eq!(
            m.call("d:main").unwrap_err(),
            SimError::MissingObjective("nope".into())
        );
    }

    #[test]
    fn stack_roundtrip() {
        let mut m = machine(&[(
            "t:main",
            "data modify storage t:__ s append value {}\n\
             execute store result storage t:__ s[-1].h0 int 1 run scoreboard players get $a t\n\
             scoreboard players set $a t 0\n\
             execute store result score $a t run data get storage t:__ s[-1].h0\n\
             data remove storage t:__ s[-1]",
        )]);
        m.set_score("$a", "t", 41);
        let stats = m.call("t:main").unwrap();
        assert_eq!(m.score("$a", "t"), Some(41));
        assert_eq!(
            m.storage.get("t:__"),
            Some(&Nbt::Compound(BTreeMap::from([(
                "s".to_string(),
                Nbt::List(Vec::new())
            )])))
        );
        assert_eq!(stats.commands, 8);
    }

    #[test]
    fn macro_min_int() {
        let mut m = machine(&[
            (
                "t:main",
                "execute store result storage t:__ m.v int 1 run scoreboard players get $x t\n\
                 function t:mac with storage t:__ m",
            ),
            ("t:mac", "$scoreboard players set $y t $(v)"),
        ]);
        m.set_score("$x", "t", i32::MIN);
        let stats = m.call("t:main").unwrap();
        assert_eq!(m.score("$y", "t"), Some(i32::MIN));
        assert_eq!(stats.commands - 1 - 2, 2);
        assert_eq!(stats.commands, 5);
    }

    #[test]
    fn macro_raw_log() {
        let mut m = machine(&[
            ("t:main", "function t:mac with storage t:__ m"),
            ("t:mac", "$tp @s $(x) 64 $(z)"),
        ]);
        m.storage.insert(
            "t:__".into(),
            Nbt::Compound(BTreeMap::from([(
                "m".to_string(),
                Nbt::Compound(BTreeMap::from([
                    ("x".to_string(), Nbt::Int(3)),
                    ("z".to_string(), Nbt::Int(-5)),
                ])),
            )])),
        );
        m.call("t:main").unwrap();
        assert_eq!(m.raw_log, vec!["tp @s 3 64 -5".to_string()]);
    }

    fn set_macro_v(m: &mut Machine, v: i32) {
        m.storage.insert(
            "t:__".into(),
            Nbt::Compound(BTreeMap::from([(
                "m".to_string(),
                Nbt::Compound(BTreeMap::from([("v".to_string(), Nbt::Int(v))])),
            )])),
        );
    }

    #[test]
    fn macro_test_true_false() {
        let mut m = machine(&[
            (
                "t:main",
                "execute store result score $r t run function t:mt with storage t:__ m",
            ),
            ("t:mt", "$return run execute if score $one t matches $(v)"),
        ]);
        m.set_score("$one", "t", 1);
        m.set_score("$r", "t", 99);
        set_macro_v(&mut m, 1);
        let stats = m.call("t:main").unwrap();
        assert_eq!(m.score("$r", "t"), Some(1));
        assert_eq!(stats.commands - 1, 3);

        m.set_score("$r", "t", 99);
        set_macro_v(&mut m, 5);
        let stats = m.call("t:main").unwrap();
        assert_eq!(m.score("$r", "t"), Some(0));
        assert_eq!(stats.commands - 1, 3);
    }

    #[test]
    fn macro_dollar_in_holder_name() {
        let mut m = machine(&[
            ("t:main", "function t:mac with storage t:__ m"),
            (
                "t:mac",
                "$scoreboard players operation $d t = $a.x.$(v0) t",
            ),
        ]);
        m.set_score("$a.x.3", "t", 42);
        m.storage.insert(
            "t:__".into(),
            Nbt::Compound(BTreeMap::from([(
                "m".to_string(),
                Nbt::Compound(BTreeMap::from([("v0".to_string(), Nbt::Int(3))])),
            )])),
        );
        m.call("t:main").unwrap();
        assert_eq!(m.score("$d", "t"), Some(42));
    }

    #[test]
    fn data_copy_between_paths() {
        let mut m = machine(&[(
            "d:main",
            "scoreboard objectives add o dummy\n\
             data modify storage d:s m set value {q:7}\n\
             data modify storage d:s m.p set from storage d:s m.q\n\
             execute store result score $p o run data get storage d:s m.p",
        )]);
        assert_eq!(m.call("d:main").unwrap().commands, 6);
        assert_eq!(m.score("$p", "o"), Some(7));
    }

    #[test]
    fn add_zero_creates_and_keeps() {
        let mut m = machine(&[(
            "d:main",
            "scoreboard objectives add o dummy\n\
             scoreboard players add $a o 0\n\
             scoreboard players set $b o 5\n\
             scoreboard players add $b o 0",
        )]);
        m.call("d:main").unwrap();
        assert_eq!(m.score("$a", "o"), Some(0));
        assert_eq!(m.score("$b", "o"), Some(5));
    }

    #[test]
    fn macro_missing_key() {
        let mut m = machine(&[
            ("t:main", "function t:mac with storage t:__ m"),
            ("t:mac", "$scoreboard players set $y t $(v)"),
        ]);
        m.storage.insert(
            "t:__".into(),
            Nbt::Compound(BTreeMap::from([(
                "m".to_string(),
                Nbt::Compound(BTreeMap::new()),
            )])),
        );
        assert!(matches!(
            m.call("t:main").unwrap_err(),
            SimError::Macro(_)
        ));
    }

    #[test]
    fn get_missing_path() {
        let mut m = machine(&[("t:main", "data get storage t:__ nope")]);
        m.storage
            .insert("t:__".into(), Nbt::Compound(BTreeMap::new()));
        assert!(matches!(
            m.call("t:main").unwrap_err(),
            SimError::Storage(_)
        ));
    }

    #[test]
    fn remove_missing_is_noop() {
        let mut m = machine(&[(
            "t:main",
            "data remove storage t:__ missing\n\
             data remove storage t:__ s[5]",
        )]);
        let original = Nbt::Compound(BTreeMap::from([(
            "s".to_string(),
            Nbt::List(vec![Nbt::Int(1)]),
        )]));
        m.storage.insert("t:__".into(), original.clone());
        let stats = m.call("t:main").unwrap();
        assert_eq!(stats.commands, 3);
        assert_eq!(m.storage.get("t:__"), Some(&original));
    }

    #[test]
    fn execute_no_run_cost() {
        assert_eq!(
            exec_cost("execute if score $a o matches 1", 1, 1),
            1
        );
        assert_eq!(
            exec_cost(
                "execute store success score $r o if score $a o matches 1",
                1,
                1
            ),
            2
        );
    }
}
