use crate::nbt::{Nbt, Path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    ObjectiveAdd(String),
    Set(Holder, i32),
    Add(Holder, i32),
    Remove(Holder, i32),
    Get(Holder),
    Op(Holder, OpKind, Holder),
    Execute(Vec<ExecPart>, Option<Box<Cmd>>),
    Function(ResLoc),
    FunctionTag(ResLoc),
    FunctionWith {
        loc: ResLoc,
        storage: String,
        path: Option<Path>,
    },
    /// `data modify storage <to> <path> set from storage <from> <path>`
    DataCopy {
        storage: String,
        path: Path,
        from_storage: String,
        from_path: Path,
    },
    DataModify {
        storage: String,
        path: Path,
        op: DataOp,
        value: Nbt,
    },
    DataRemove {
        storage: String,
        path: Path,
    },
    DataGet {
        storage: String,
        path: Path,
    },
    Macro(String),
    Return(i32),
    ReturnFail,
    ReturnRun(Box<Cmd>),
    Raw(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataOp {
    Set,
    Append,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    pub name: String,
    pub obj: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpKind {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Min,
    Max,
    Swap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecPart {
    If(Cond),
    Unless(Cond),
    StoreResult(Holder),
    StoreSuccess(Holder),
    StoreResultStorage { storage: String, path: Path },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cond {
    ScoreCmp(Holder, CmpKind, Holder),
    ScoreMatches(Holder, Range),
    Raw(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpKind {
    Lt,
    Le,
    Eq,
    Ge,
    Gt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub min: Option<i32>,
    pub max: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResLoc(pub String);

pub fn normalize_resloc(s: &str) -> String {
    let s = s.strip_prefix('#').unwrap_or(s);
    if let Some(rest) = s.strip_prefix(':') {
        format!("minecraft:{rest}")
    } else if s.contains(':') {
        s.to_string()
    } else {
        format!("minecraft:{s}")
    }
}
