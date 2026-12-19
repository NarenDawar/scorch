use std::path::Path;

use scorch_codegen::cost::cost_of_line;
use scorch_codegen::emit::build_pack;
use scorch_ir::Function;
use scorch_ir::print::print_function;
use scorch_syntax::span::{SourceMap, Span};

use crate::{OptLevel, lower_and_check};

pub fn explain(
    src: &Path,
    func_name: &str,
    ns: &str,
    level: OptLevel,
) -> Result<String, String> {
    let (mut module, map) = lower_and_check(src)?;
    let index = module
        .funcs
        .iter()
        .position(|f| f.name == func_name)
        .ok_or_else(|| format!("unknown function `{func_name}`"))?;

    let mut out = String::new();
    out.push_str("== source ==\n");
    push_source(&mut out, &module.funcs[index], &map);
    out.push_str("== ir ==\n");
    out.push_str(&print_function(&module.funcs[index]));

    let mut trace = String::new();
    {
        let mut record = |pass: &str, m: &scorch_ir::Module| {
            trace.push_str(&format!("== after {pass} ==\n"));
            match m.funcs.iter().find(|f| f.name == func_name) {
                Some(func) => trace.push_str(&print_function(func)),
                None => trace.push_str(&format!("fn {func_name} was removed\n")),
            }
        };
        scorch_opt::optimize_traced(&mut module, level, &mut record);
    }
    out.push_str(&trace);

    let pack = build_pack(ns, &module, &map, level);
    out.push_str("== files ==\n");
    let fid = module
        .funcs
        .iter()
        .position(|f| f.name == func_name)
        .map(|i| i as u32);
    let export_loc = module
        .funcs
        .iter()
        .find(|f| f.name == func_name && f.export)
        .map(|f| format!("{ns}:{}", f.name));
    let prefix = fid.map(|id| format!("{ns}:__/f{id}/"));
    let file_prefix = format!("data/{ns}/function/");
    for (path, content) in &pack.files {
        let Some(path) = path.to_str() else {
            continue;
        };
        let normalized = path.replace('\\', "/");
        let Some(rest) = normalized.strip_prefix(&file_prefix) else {
            continue;
        };
        let Some(rest) = rest.strip_suffix(".mcfunction") else {
            continue;
        };
        let loc = format!("{ns}:{rest}");
        let selected = export_loc.as_deref() == Some(loc.as_str())
            || prefix
                .as_deref()
                .is_some_and(|prefix| loc.starts_with(prefix));
        if !selected {
            continue;
        }
        let lines: Vec<&str> = content.lines().collect();
        let cost: u32 = lines.iter().map(|line| cost_of_line(line)).sum();
        out.push_str(&format!("-- {loc} (static cost {cost}) --\n"));
        for line in lines {
            out.push_str(line);
            out.push('\n');
        }
    }
    Ok(out)
}

fn push_source(out: &mut String, func: &Function, map: &SourceMap) {
    let mut first: Option<Span> = None;
    let mut last: Option<Span> = None;
    for block in &func.blocks {
        for inst in &block.insts {
            if first.is_none() {
                first = Some(inst.span);
            }
            last = Some(inst.span);
        }
    }
    if let (Some(a), Some(b)) = (first, last)
        && a.file == b.file
        && a.start <= b.end
    {
        let text = map.text(a.file);
        let start = (a.start as usize).min(text.len());
        let end = (b.end as usize).min(text.len());
        let line_start = text[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let line_end = text[end..].find('\n').map(|i| end + i).unwrap_or(text.len());
        out.push_str(&text[line_start..line_end]);
        if !out.ends_with('\n') {
            out.push('\n');
        }
        return;
    }
    for (_, _, text) in map.files() {
        out.push_str(text);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
}
