use std::collections::BTreeMap;

use scorch_ir::ir::{Function, InstKind, RawPart, Value};
use scorch_sema::FuncId;

use crate::names::Names;

pub enum RawText {
    Plain(String),
    Macro { values: Vec<Value>, template: String },
}

#[derive(Clone, Copy)]
pub enum MacroCall<'a> {
    Cmd,
    Test { dest: &'a str },
}

pub struct EmittedMacro {
    pub loc: String,
    pub file_line: String,
}

pub fn const_values(f: &Function) -> BTreeMap<Value, i32> {
    let mut map = BTreeMap::new();
    for block in &f.blocks {
        for inst in &block.insts {
            if let (Some(result), InstKind::Iconst(n)) = (inst.result, &inst.kind) {
                map.insert(result, *n);
            }
        }
    }
    map
}

pub fn resolve_raw(parts: &[RawPart], consts: &BTreeMap<Value, i32>) -> RawText {
    let mut text = String::new();
    let mut values: Vec<Value> = Vec::new();
    for part in parts {
        match part {
            RawPart::Lit(s) => text.push_str(s),
            RawPart::Val(v) => {
                if let Some(&n) = consts.get(v) {
                    text.push_str(&n.to_string());
                } else {
                    let k = match values.iter().position(|x| x == v) {
                        Some(k) => k,
                        None => {
                            values.push(*v);
                            values.len() - 1
                        }
                    };
                    text.push_str(&format!("$(v{k})"));
                }
            }
        }
    }
    if values.is_empty() {
        RawText::Plain(text)
    } else {
        RawText::Macro { values, template: text }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn emit_macro_call(
    names: &Names,
    f: FuncId,
    obj: &str,
    next: &mut u32,
    holders: &[String],
    template: &str,
    call: MacroCall<'_>,
    out: &mut Vec<String>,
) -> EmittedMacro {
    let n = *next;
    *next += 1;
    let loc = names.macro_fn(f, n);
    let storage = crate::lower::storage_id(obj);
    for (k, holder) in holders.iter().enumerate() {
        out.push(format!(
            "execute store result storage {storage} m.v{k} int 1 run scoreboard players get {holder} {obj}"
        ));
    }
    match call {
        MacroCall::Cmd => {
            out.push(format!("function {loc} with storage {storage} m"));
        }
        MacroCall::Test { dest } => {
            out.push(format!(
                "execute store result score {dest} {obj} run function {loc} with storage {storage} m"
            ));
        }
    }
    let prefix = match call {
        MacroCall::Cmd => "",
        MacroCall::Test { .. } => "return run execute if ",
    };
    EmittedMacro {
        loc,
        file_line: format!("${prefix}{template}"),
    }
}
