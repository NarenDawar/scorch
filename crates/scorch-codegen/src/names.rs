use scorch_ir::ir::{BlockId, Module, Value};
use scorch_sema::FuncId;

pub struct Names {
    ns: String,
    funcs: Vec<FuncName>,
}

struct FuncName {
    name: String,
    export: bool,
}

impl Names {
    pub fn new(ns: &str, m: &Module) -> Self {
        let funcs = m
            .funcs
            .iter()
            .map(|f| FuncName {
                name: f.name.clone(),
                export: f.export,
            })
            .collect();
        Self {
            ns: ns.to_string(),
            funcs,
        }
    }

    pub fn objective(&self) -> String {
        format!("__{}", self.ns)
    }

    pub fn block_fn(&self, f: FuncId, b: BlockId) -> String {
        let func = &self.funcs[f.0 as usize];
        if b.0 == 0 && func.export {
            format!("{}:{}", self.ns, func.name)
        } else {
            format!("{}:__/f{}/b{}", self.ns, f.0, b.0)
        }
    }

    pub(crate) fn edge_fn(&self, f: FuncId, n: u32) -> String {
        format!("{}:__/f{}/e{}", self.ns, f.0, n)
    }

    pub fn macro_fn(&self, f: FuncId, n: u32) -> String {
        format!("{}:__/f{}/m{}", self.ns, f.0, n)
    }

    pub fn value(&self, f: FuncId, v: Value) -> String {
        format!("$f{}.v{}", f.0, v.0)
    }

    pub fn param(&self, f: FuncId, i: usize) -> String {
        let func = &self.funcs[f.0 as usize];
        if func.export {
            format!("${}.arg{}", func.name, i)
        } else {
            format!("$f{}.p{}", f.0, i)
        }
    }

    pub fn ret(&self, f: FuncId) -> String {
        let func = &self.funcs[f.0 as usize];
        if func.export {
            format!("${}.ret", func.name)
        } else {
            format!("$f{}.ret", f.0)
        }
    }

    pub(crate) fn temp(&self, f: FuncId, k: u32) -> String {
        format!("$f{}.t{}", f.0, k)
    }

    pub fn reg(&self, f: FuncId, k: u32) -> String {
        format!("$f{}.r{}", f.0, k)
    }

    pub fn const_holder(n: i32) -> String {
        if n >= 0 {
            format!("$c.{n}")
        } else {
            format!("$c.m{}", -(n as i64))
        }
    }

    pub fn element(array_name: &str, index: i32) -> String {
        format!("$a.{array_name}.{index}")
    }
}
