use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::SimError;
use crate::cmd::{Cmd, normalize_resloc};
use crate::parse::parse_line;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Pack {
    pub functions: HashMap<String, Vec<Cmd>>,
    pub tags: HashMap<String, Vec<String>>,
}

pub fn load_pack(dir: &Path) -> Result<Pack, SimError> {
    let mut pack = Pack::default();
    let data = dir.join("data");
    let entries = fs::read_dir(&data).map_err(|e| io_error(&data, &e))?;
    let mut ns_dirs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| io_error(&data, &e))?;
        let path = entry.path();
        if path.is_dir() {
            ns_dirs.push(path);
        }
    }
    ns_dirs.sort();

    for ns_path in ns_dirs {
        let Some(ns) = ns_path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let ns = ns.to_string();

        let function_dir = ns_path.join("function");
        if function_dir.is_dir() {
            let mut files = Vec::new();
            collect_files(&function_dir, "mcfunction", &mut files)?;
            files.sort();
            for file in files {
                let key = format!("{ns}:{}", relative_key(&function_dir, &file, "mcfunction")?);
                let text = fs::read_to_string(&file).map_err(|e| io_error(&file, &e))?;
                pack.functions.insert(key, parse_function(&text, &file)?);
            }
        }

        let tag_dir = ns_path.join("tags").join("function");
        if tag_dir.is_dir() {
            let mut files = Vec::new();
            collect_files(&tag_dir, "json", &mut files)?;
            files.sort();
            for file in files {
                let key = format!("{ns}:{}", relative_key(&tag_dir, &file, "json")?);
                let text = fs::read_to_string(&file).map_err(|e| io_error(&file, &e))?;
                let values = parse_tag_values(&text, &file)?;
                pack.tags.insert(key, values);
            }
        }
    }

    Ok(pack)
}

/// Loads a pack from memory: paths relative to the pack root, as in
/// `data/<ns>/function/<path>.mcfunction`. Other files are ignored.
pub fn load_files<'a>(
    files: impl IntoIterator<Item = (&'a Path, &'a str)>,
) -> Result<Pack, SimError> {
    let mut pack = Pack::default();
    for (path, text) in files {
        let rel = path.to_string_lossy().replace('\\', "/");
        let Some((ns, rest)) = rel.strip_prefix("data/").and_then(|r| r.split_once('/')) else {
            continue;
        };
        if let Some(name) = rest
            .strip_prefix("function/")
            .and_then(|r| r.strip_suffix(".mcfunction"))
        {
            pack.functions
                .insert(format!("{ns}:{name}"), parse_function(text, path)?);
        } else if let Some(name) = rest
            .strip_prefix("tags/function/")
            .and_then(|r| r.strip_suffix(".json"))
        {
            pack.tags
                .insert(format!("{ns}:{name}"), parse_tag_values(text, path)?);
        }
    }
    Ok(pack)
}

fn parse_function(text: &str, file: &Path) -> Result<Vec<Cmd>, SimError> {
    let mut cmds = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        if let Some(rest) = line.trim().strip_prefix('$') {
            cmds.push(Cmd::Macro(rest.to_string()));
            continue;
        }
        match parse_line(line) {
            Ok(Some(cmd)) => cmds.push(cmd),
            Ok(None) => {}
            Err(err) => {
                return Err(SimError::Parse {
                    file: file.to_path_buf(),
                    line: idx + 1,
                    msg: err.msg,
                });
            }
        }
    }
    Ok(cmds)
}

fn collect_files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> Result<(), SimError> {
    let entries = fs::read_dir(dir).map_err(|e| io_error(dir, &e))?;
    for entry in entries {
        let entry = entry.map_err(|e| io_error(dir, &e))?;
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, ext, out)?;
        } else if path.extension().and_then(|s| s.to_str()) == Some(ext) {
            out.push(path);
        }
    }
    Ok(())
}

fn relative_key(base: &Path, file: &Path, ext: &str) -> Result<String, SimError> {
    let rel = file
        .strip_prefix(base)
        .map_err(|_| parse_error(file, "file is outside its pack directory"))?;
    let mut parts = Vec::new();
    for comp in rel.components() {
        if let std::path::Component::Normal(part) = comp {
            let part = part
                .to_str()
                .ok_or_else(|| parse_error(file, "non-UTF-8 path in pack"))?;
            parts.push(part.to_string());
        }
    }
    let last = parts
        .pop()
        .ok_or_else(|| parse_error(file, "empty relative path in pack"))?;
    let suffix = format!(".{ext}");
    let stem = last
        .strip_suffix(&suffix)
        .ok_or_else(|| parse_error(file, "file has wrong extension"))?;
    parts.push(stem.to_string());
    Ok(parts.join("/"))
}

fn io_error(path: &Path, err: &std::io::Error) -> SimError {
    SimError::Parse {
        file: path.to_path_buf(),
        line: 0,
        msg: format!("io error: {err}"),
    }
}

fn parse_error(path: &Path, msg: &str) -> SimError {
    SimError::Parse {
        file: path.to_path_buf(),
        line: 0,
        msg: msg.to_string(),
    }
}

fn parse_tag_values(text: &str, file: &Path) -> Result<Vec<String>, SimError> {
    let key = "\"values\"";
    let key_pos = text
        .find(key)
        .ok_or_else(|| parse_error(file, "missing `values` in tag JSON"))?;
    let after = &text[key_pos + key.len()..];
    let colon = after
        .find(':')
        .ok_or_else(|| parse_error(file, "missing `:` after `values`"))?;
    let after_colon = &after[colon + 1..];
    let bracket = after_colon
        .find('[')
        .ok_or_else(|| parse_error(file, "`values` is not an array"))?;

    let mut values = Vec::new();
    let bytes = after_colon.as_bytes();
    let mut i = bracket + 1;
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            return Err(parse_error(file, "unterminated `values` array"));
        }
        match bytes[i] {
            b']' => return Ok(values),
            b',' => i += 1,
            b'"' => {
                let (value, next) = parse_json_string(after_colon, i)
                    .map_err(|msg| parse_error(file, &msg))?;
                values.push(normalize_resloc(&value));
                i = next;
            }
            _ => return Err(parse_error(file, "unsupported value in tag `values`")),
        }
    }
}

fn parse_json_string(s: &str, start: usize) -> Result<(String, usize), String> {
    let bytes = s.as_bytes();
    let mut i = start + 1;
    let mut out = String::new();
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return Ok((out, i + 1)),
            b'\\' => {
                i += 1;
                if i >= bytes.len() {
                    return Err("unterminated escape in tag JSON".into());
                }
                match bytes[i] {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000c}'),
                    b'u' => {
                        let hex = s
                            .get(i + 1..i + 5)
                            .ok_or_else(|| "bad unicode escape in tag JSON".to_string())?;
                        let code = u32::from_str_radix(hex, 16)
                            .map_err(|_| "bad unicode escape in tag JSON".to_string())?;
                        let ch = char::from_u32(code)
                            .ok_or_else(|| "bad unicode escape in tag JSON".to_string())?;
                        out.push(ch);
                        i += 4;
                    }
                    _ => return Err("unknown escape in tag JSON".into()),
                }
                i += 1;
            }
            _ => {
                let ch = s[i..]
                    .chars()
                    .next()
                    .ok_or_else(|| "bad UTF-8 in tag JSON".to_string())?;
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    Err("unterminated string in tag JSON".into())
}
