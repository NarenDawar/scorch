use std::fmt::Write;

use crate::ir::{BinOp, BlockCall, CmpOp, Function, InstKind, RawPart, Terminator, Value};
use scorch_sema::Ty;

fn ty_name(ty: Ty) -> &'static str {
    match ty {
        Ty::Int => "int",
        Ty::Bool => "bool",
        Ty::Unit => "unit",
    }
}

fn value_name(v: Value) -> String {
    format!("v{}", v.0)
}

fn block_call_text(call: &BlockCall) -> String {
    let args: Vec<String> = call.args.iter().map(|a| value_name(*a)).collect();
    format!("b{}({})", call.block.0, args.join(", "))
}

fn bin_name(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "add",
        BinOp::Sub => "sub",
        BinOp::Mul => "mul",
        BinOp::Div => "div",
        BinOp::Rem => "rem",
        BinOp::Min => "min",
        BinOp::Max => "max",
    }
}

fn cmp_name(op: CmpOp) -> &'static str {
    match op {
        CmpOp::Eq => "eq",
        CmpOp::Ne => "ne",
        CmpOp::Lt => "lt",
        CmpOp::Le => "le",
        CmpOp::Gt => "gt",
        CmpOp::Ge => "ge",
    }
}

fn inst_kind_text(kind: &InstKind) -> String {
    match kind {
        InstKind::Iconst(n) => format!("iconst {n}"),
        InstKind::Binary(op, a, b) => {
            format!("{} {}, {}", bin_name(*op), value_name(*a), value_name(*b))
        }
        InstKind::Cmp(op, a, b) => {
            format!("{} {}, {}", cmp_name(*op), value_name(*a), value_name(*b))
        }
        InstKind::Neg(v) => format!("neg {}", value_name(*v)),
        InstKind::Not(v) => format!("not {}", value_name(*v)),
        InstKind::Copy(v) => format!("copy {}", value_name(*v)),
        InstKind::Call(f, args) => {
            let args: Vec<String> = args.iter().map(|a| value_name(*a)).collect();
            format!("call f{}({})", f.0, args.join(", "))
        }
        InstKind::ScoreLoad { holder, obj } => {
            format!("score_load {holder:?} {obj:?}")
        }
        InstKind::ScoreStore { holder, obj, value } => {
            format!("score_store {holder:?} {obj:?}, {}", value_name(*value))
        }
        InstKind::ArrayLoad {
            array,
            index,
            in_bounds,
        } => {
            let flag = if *in_bounds { " in_bounds" } else { "" };
            format!("array_load a{}[{}]{flag}", array.0, value_name(*index))
        }
        InstKind::ArrayStore {
            array,
            index,
            value,
            in_bounds,
        } => {
            let flag = if *in_bounds { " in_bounds" } else { "" };
            format!(
                "array_store a{}[{}], {}{flag}",
                array.0,
                value_name(*index),
                value_name(*value)
            )
        }
        InstKind::RawCmd(parts) => format!("raw {:?}", raw_text(parts)),
        InstKind::RawTest(parts) => format!("raw_test {:?}", raw_text(parts)),
    }
}

fn raw_text(parts: &[RawPart]) -> String {
    let mut out = String::new();
    for part in parts {
        match part {
            RawPart::Lit(s) => out.push_str(s),
            RawPart::Val(v) => {
                let _ = write!(out, "{{v{}}}", v.0);
            }
        }
    }
    out
}

fn term_text(term: &Terminator) -> String {
    match term {
        Terminator::Jump(call) => format!("jump {}", block_call_text(call)),
        Terminator::Branch { cond, then, els } => format!(
            "br {}, {}, {}",
            value_name(*cond),
            block_call_text(then),
            block_call_text(els)
        ),
        Terminator::Return(Some(v)) => format!("ret {}", value_name(*v)),
        Terminator::Return(None) => "ret".to_string(),
        Terminator::Unreachable => "unreachable".to_string(),
    }
}

fn params_text(params: &[Value], value_types: &[Ty]) -> String {
    let parts: Vec<String> = params
        .iter()
        .map(|p| {
            let ty = value_types[p.0 as usize];
            format!("v{}: {}", p.0, ty_name(ty))
        })
        .collect();
    parts.join(", ")
}

pub fn print_function(f: &Function) -> String {
    let mut out = String::new();
    let entry_params = f
        .blocks
        .first()
        .map(|b| params_text(&b.params, &f.value_types))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "fn {}({}) -> {}",
        f.name,
        entry_params,
        ty_name(f.ret)
    );
    for (idx, block) in f.blocks.iter().enumerate() {
        let _ = writeln!(
            out,
            "b{idx}({}):",
            params_text(&block.params, &f.value_types)
        );
        for inst in &block.insts {
            let text = inst_kind_text(&inst.kind);
            match inst.result {
                Some(r) => {
                    let _ = writeln!(out, "  {} = {}", value_name(r), text);
                }
                None => {
                    let _ = writeln!(out, "  {text}");
                }
            }
        }
        let _ = writeln!(out, "  {}", term_text(&block.term));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::*;
    use scorch_sema::Ty;
    use scorch_syntax::span::{FileId, Span};

    fn span() -> Span {
        Span {
            file: FileId(0),
            start: 0,
            end: 0,
        }
    }

    fn inst(result: Option<u32>, kind: InstKind) -> Inst {
        Inst {
            result: result.map(Value),
            kind,
            span: span(),
        }
    }

    fn loop_func() -> Function {
        Function {
            name: "sum_squares".to_string(),
            export: false,
            tick: false,
            load: false,
            ret: Ty::Int,
            value_types: vec![
                Ty::Int,  // v0 n
                Ty::Int,  // v1 total = 0
                Ty::Int,  // v2 header total
                Ty::Int,  // v3 header i
                Ty::Bool, // v4 cmp
                Ty::Int,  // v5 body total
                Ty::Int,  // v6 body i
                Ty::Int,  // v7 i*i
                Ty::Int,  // v8 total + i*i
                Ty::Int,  // v9 1
                Ty::Int,  // v10 i+1
                Ty::Int,  // v11 result
            ],
            blocks: vec![
                Block {
                    params: vec![Value(0)],
                    insts: vec![inst(Some(1), InstKind::Iconst(0))],
                    term: Terminator::Jump(BlockCall {
                        block: BlockId(1),
                        args: vec![Value(1), Value(0)],
                    }),
                },
                Block {
                    params: vec![Value(2), Value(3)],
                    insts: vec![inst(
                        Some(4),
                        InstKind::Cmp(CmpOp::Lt, Value(3), Value(0)),
                    )],
                    term: Terminator::Branch {
                        cond: Value(4),
                        then: BlockCall {
                            block: BlockId(2),
                            args: vec![Value(2), Value(3)],
                        },
                        els: BlockCall {
                            block: BlockId(3),
                            args: vec![Value(2)],
                        },
                    },
                },
                Block {
                    params: vec![Value(5), Value(6)],
                    insts: vec![
                        inst(Some(7), InstKind::Binary(BinOp::Mul, Value(6), Value(6))),
                        inst(Some(8), InstKind::Binary(BinOp::Add, Value(5), Value(7))),
                        inst(Some(9), InstKind::Iconst(1)),
                        inst(Some(10), InstKind::Binary(BinOp::Add, Value(6), Value(9))),
                    ],
                    term: Terminator::Jump(BlockCall {
                        block: BlockId(1),
                        args: vec![Value(8), Value(10)],
                    }),
                },
                Block {
                    params: vec![Value(11)],
                    insts: vec![],
                    term: Terminator::Return(Some(Value(11))),
                },
            ],
        }
    }

    #[test]
    fn prints_loop() {
        insta::assert_snapshot!(print_function(&loop_func()));
    }

    #[test]
    fn prints_copy() {
        let f = Function {
            name: "copy".to_string(),
            export: false,
            tick: false,
            load: false,
            ret: Ty::Int,
            value_types: vec![Ty::Int, Ty::Int, Ty::Int],
            blocks: vec![Block {
                params: vec![Value(0)],
                insts: vec![
                    inst(Some(1), InstKind::Iconst(5)),
                    inst(Some(2), InstKind::Copy(Value(1))),
                ],
                term: Terminator::Return(Some(Value(2))),
            }],
        };
        assert_eq!(
            print_function(&f),
            "fn copy(v0: int) -> int\nb0(v0: int):\n  v1 = iconst 5\n  v2 = copy v1\n  ret v2\n"
        );
    }

    #[test]
    fn prints_all_inst_kinds() {
        let f = Function {
            name: "kinds".to_string(),
            export: false,
            tick: false,
            load: false,
            ret: Ty::Int,
            value_types: vec![
                Ty::Int,  // v0
                Ty::Int,  // v1
                Ty::Bool, // v2
                Ty::Bool, // v3
                Ty::Int,  // v4
                Ty::Int,  // v5
                Ty::Int,  // v6
                Ty::Int,  // v7
                Ty::Int,  // v8
                Ty::Bool, // v9
            ],
            blocks: vec![Block {
                params: vec![],
                insts: vec![
                    inst(Some(0), InstKind::Iconst(-5)),
                    inst(Some(1), InstKind::Binary(BinOp::Rem, Value(0), Value(0))),
                    inst(Some(2), InstKind::Cmp(CmpOp::Ge, Value(1), Value(0))),
                    inst(Some(3), InstKind::Not(Value(2))),
                    inst(Some(4), InstKind::Neg(Value(1))),
                    inst(None, InstKind::ScoreStore {
                        holder: "#r".to_string(),
                        obj: "test".to_string(),
                        value: Value(4),
                    }),
                    inst(Some(5), InstKind::ScoreLoad {
                        holder: "#r".to_string(),
                        obj: "test".to_string(),
                    }),
                    inst(
                        None,
                        InstKind::RawCmd(vec![RawPart::Lit("say hi".to_string())]),
                    ),
                    inst(
                        Some(9),
                        InstKind::RawTest(vec![RawPart::Lit("entity @p".to_string())]),
                    ),
                ],
                term: Terminator::Return(Some(Value(5))),
            }],
        };
        insta::assert_snapshot!(print_function(&f));
    }

    #[test]
    fn prints_array_instructions() {
        use scorch_sema::ArrayId;

        let f = Function {
            name: "arrays".to_string(),
            export: false,
            tick: false,
            load: false,
            ret: Ty::Int,
            value_types: vec![Ty::Int, Ty::Int, Ty::Int, Ty::Int],
            blocks: vec![Block {
                params: vec![Value(0)],
                insts: vec![
                    inst(
                        Some(1),
                        InstKind::ArrayLoad {
                            array: ArrayId(0),
                            index: Value(0),
                            in_bounds: false,
                        },
                    ),
                    inst(
                        Some(2),
                        InstKind::ArrayLoad {
                            array: ArrayId(0),
                            index: Value(0),
                            in_bounds: true,
                        },
                    ),
                    inst(
                        None,
                        InstKind::ArrayStore {
                            array: ArrayId(0),
                            index: Value(0),
                            value: Value(1),
                            in_bounds: false,
                        },
                    ),
                    inst(
                        None,
                        InstKind::ArrayStore {
                            array: ArrayId(1),
                            index: Value(0),
                            value: Value(2),
                            in_bounds: true,
                        },
                    ),
                ],
                term: Terminator::Return(Some(Value(1))),
            }],
        };
        insta::assert_snapshot!(print_function(&f));
    }
}
