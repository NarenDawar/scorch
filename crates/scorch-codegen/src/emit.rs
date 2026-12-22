use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use scorch_ir::callgraph::scc_ids;
use scorch_ir::ir::{BlockId, Module};
use scorch_opt::OptLevel;
use scorch_sema::FuncId;
use scorch_syntax::span::SourceMap;

use crate::lower::{
    lower_module_with_scc, module_has_recursive_call, storage_id,
};
use crate::names::Names;
use crate::opt_lower::lower_module_opt_with_scc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Datapack {
    pub files: BTreeMap<PathBuf, String>,
}

pub fn build_pack(
    ns: &str,
    m: &Module,
    map: &SourceMap,
    level: OptLevel,
) -> Datapack {
    let names = Names::new(ns, m);
    let obj = names.objective();
    let mut files = BTreeMap::new();

    files.insert(
        PathBuf::from("pack.mcmeta"),
        "{\"pack\":{\"description\":\"Built by Scorch\",\"min_format\":129,\"max_format\":129}}"
            .to_string(),
    );

    let scc = scc_ids(m);
    let has_recursion = module_has_recursive_call(m, &scc);
    let mut load_text = format!("scoreboard objectives add {obj} dummy\n");
    for array in &m.arrays {
        for index in 0..array.len {
            load_text.push_str(&format!(
                "scoreboard players add {} {obj} 0\n",
                Names::element(&array.name, index as i32)
            ));
        }
    }
    let lowered = match level {
        OptLevel::O0 => lower_module_with_scc(m, &names, map, &scc),
        OptLevel::O1 | OptLevel::O2 => {
            let (lowered, consts) =
                lower_module_opt_with_scc(m, &names, map, &scc);
            for c in consts {
                load_text.push_str(&format!(
                    "scoreboard players set {} {obj} {c}\n",
                    Names::const_holder(c)
                ));
            }
            lowered
        }
    };
    if has_recursion {
        load_text.push_str(&format!(
            "data modify storage {} s set value []\n",
            storage_id(&obj)
        ));
    }

    let mut load_fn = PathBuf::from("data");
    load_fn.push(ns);
    load_fn.push("function");
    load_fn.push("__");
    load_fn.push("load.mcfunction");
    files.insert(load_fn, load_text);

    for (loc, lines) in &lowered {
        let path = function_path(loc.as_str());
        files.insert(path, format!("{}\n", lines.join("\n")));
    }

    let mut load_values = vec![format!("{ns}:__/load")];
    let mut tick_values = Vec::new();
    for (i, f) in m.funcs.iter().enumerate() {
        let entry = names.block_fn(FuncId(i as u32), BlockId(0));
        let emitted = level == OptLevel::O0 || lowered.contains_key(&entry);
        if f.load && emitted {
            load_values.push(entry.clone());
        }
        if f.tick && emitted {
            tick_values.push(entry);
        }
    }
    files.insert(
        PathBuf::from("data/minecraft/tags/function/load.json"),
        tag_json(&load_values),
    );
    if !tick_values.is_empty() {
        files.insert(
            PathBuf::from("data/minecraft/tags/function/tick.json"),
            tag_json(&tick_values),
        );
    }

    Datapack { files }
}

fn function_path(loc: &str) -> PathBuf {
    let (ns, rel) = loc.split_once(':').unwrap_or(("", loc));
    let mut path = PathBuf::from("data");
    if !ns.is_empty() {
        path.push(ns);
    }
    path.push("function");
    let parts: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
    if let Some((last, dirs)) = parts.split_last() {
        for dir in dirs {
            path.push(dir);
        }
        path.push(format!("{last}.mcfunction"));
    }
    path
}

fn tag_json(values: &[String]) -> String {
    let items: Vec<String> = values.iter().map(|v| format!("\"{v}\"")).collect();
    format!("{{\"values\":[{}]}}", items.join(","))
}

impl Datapack {
    pub fn write_to(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        if let Some(ns) = self.pack_ns() {
            let ns_dir = dir.join("data").join(ns);
            match fs::remove_dir_all(&ns_dir) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
        for (rel, content) in &self.files {
            let path = dir.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&path, content)?;
        }
        Ok(())
    }

    fn pack_ns(&self) -> Option<String> {
        let mut fallback = None;
        for rel in self.files.keys() {
            let comps: Vec<&str> = rel
                .components()
                .filter_map(|c| c.as_os_str().to_str())
                .collect();
            if comps.len() >= 4 && comps[0] == "data" && comps[2] == "function" {
                if comps[3] == "__" && comps.last() == Some(&"load.mcfunction") {
                    return Some(comps[1].to_string());
                }
                if comps[1] != "minecraft" && fallback.is_none() {
                    fallback = Some(comps[1].to_string());
                }
            }
        }
        fallback
    }
}
