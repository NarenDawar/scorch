use scorch_sema::{ArrayId, ArrayInfo, FuncId, Ty};
use scorch_syntax::span::Span;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub funcs: Vec<Function>,
    pub arrays: Vec<ArrayInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub export: bool,
    pub tick: bool,
    pub load: bool,
    pub ret: Ty,
    pub blocks: Vec<Block>,
    pub value_types: Vec<Ty>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub params: Vec<Value>,
    pub insts: Vec<Inst>,
    pub term: Terminator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Value(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockId(pub u32);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inst {
    pub result: Option<Value>,
    pub kind: InstKind,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Min,
    Max,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstKind {
    Iconst(i32),
    Binary(BinOp, Value, Value),
    Cmp(CmpOp, Value, Value),
    Neg(Value),
    Not(Value),
    Copy(Value),
    Call(FuncId, Vec<Value>),
    ScoreLoad { holder: String, obj: String },
    ScoreStore { holder: String, obj: String, value: Value },
    ArrayLoad {
        array: ArrayId,
        index: Value,
        in_bounds: bool,
    },
    ArrayStore {
        array: ArrayId,
        index: Value,
        value: Value,
        in_bounds: bool,
    },
    RawCmd(Vec<RawPart>),
    RawTest(Vec<RawPart>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawPart {
    Lit(String),
    Val(Value),
}

impl RawPart {
    pub fn values(parts: &[RawPart]) -> impl Iterator<Item = Value> + '_ {
        parts.iter().filter_map(|part| match part {
            RawPart::Val(v) => Some(*v),
            RawPart::Lit(_) => None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Terminator {
    Jump(BlockCall),
    Branch { cond: Value, then: BlockCall, els: BlockCall },
    Return(Option<Value>),
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockCall {
    pub block: BlockId,
    pub args: Vec<Value>,
}
