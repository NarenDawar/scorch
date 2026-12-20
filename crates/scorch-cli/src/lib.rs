use std::fs;
use std::path::{Path, PathBuf};

use scorch_codegen::emit::{Datapack, build_pack};
use scorch_ir::build::build_module;
use scorch_ir::print::print_function;
use scorch_ir::verify::verify;
use scorch_syntax::diag::{Diagnostic, render};
use scorch_syntax::lexer::lex;
use scorch_syntax::parser::parse_file;
use scorch_syntax::span::{SourceMap, Span};

pub use scorch_opt::OptLevel;

pub mod bench;
pub mod explain;

pub fn compile_dir(
    src: &Path,
    ns: &str,
    level: OptLevel,
) -> Result<(Datapack, SourceMap), String> {
    if !valid_namespace(ns) {
        return Err(namespace_error(ns));
    }

    let (mut module, map) = lower_and_check(src)?;
    if level != OptLevel::O0 {
        scorch_opt::optimize(&mut module, level);
        if let Err(err) = verify(&module) {
            panic_verify(&module, &err);
        }
    }

    let pack = build_pack(ns, &module, &map, level);
    Ok((pack, map))
}

pub fn lower_and_check(src: &Path) -> Result<(scorch_ir::Module, SourceMap), String> {
    let files = source_files(src)?;
    let mut map = SourceMap::default();
    for path in files {
        let text = fs::read_to_string(&path)
            .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
        map.add(file_name(&path), text);
    }

    let mut diags = Vec::new();
    let mut asts = Vec::new();
    let mut next_id = 0u32;
    for (file, _, text) in map.files() {
        match lex(file, text) {
            Ok(tokens) => match parse_file(file, &tokens, &mut next_id) {
                Ok(ast) => asts.push(ast),
                Err(mut errs) => diags.append(&mut errs),
            },
            Err(diag) => diags.push(diag),
        }
    }
    if !diags.is_empty() {
        return Err(render(&diags, &map));
    }

    let sema = match scorch_sema::analyze(&asts) {
        Ok(sema) => sema,
        Err(errs) => return Err(render(&errs, &map)),
    };
    let module = build_module(&asts, &sema);
    if let Err(err) = verify(&module) {
        panic_verify(&module, &err);
    }
    Ok((module, map))
}

fn panic_verify(module: &scorch_ir::Module, err: &str) -> ! {
    let mut text = String::new();
    for func in &module.funcs {
        text.push_str(&print_function(func));
    }
    panic!("IR verification failed: {err}\n{text}");
}

fn source_files(src: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = fs::read_dir(src)
        .map_err(|err| format!("cannot read source directory {}: {err}", src.display()))?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry
            .map_err(|err| format!("cannot read source directory {}: {err}", src.display()))?;
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("sco") {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

fn file_name(path: &Path) -> PathBuf {
    path.file_name()
        .map(PathBuf::from)
        .unwrap_or_else(|| path.to_path_buf())
}

fn valid_namespace(ns: &str) -> bool {
    !ns.is_empty()
        && ns
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn namespace_error(ns: &str) -> String {
    let mut map = SourceMap::default();
    let text = "namespace";
    let file = map.add(PathBuf::from("<namespace>"), text.to_string());
    let diag = Diagnostic {
        code: "E0301",
        message: format!("invalid namespace `{ns}`: must match [a-z0-9_]+"),
        primary: Span {
            file,
            start: 0,
            end: text.len() as u32,
        },
        labels: Vec::new(),
    };
    render(&[diag], &map)
}
