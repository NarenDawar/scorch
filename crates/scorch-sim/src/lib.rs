pub mod cmd;
pub mod cost;
pub mod machine;
pub mod nbt;
pub mod pack;
pub mod parse;

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SimError {
    ChainLimit { function: String },
    UnknownFunction(String),
    UnstubbedCondition(String),
    MissingObjective(String),
    Storage(String),
    Macro(String),
    Parse {
        file: PathBuf,
        line: usize,
        msg: String,
    },
}
