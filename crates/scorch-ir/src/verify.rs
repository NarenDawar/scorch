use std::collections::HashMap;

use crate::cfg_utils::{predecessors, reverse_postorder};
use crate::dom::{dominates, idoms};
use crate::ir::*;
use scorch_sema::Ty;

fn ty_name(ty: Ty) -> &'static str {
    match ty {
        Ty::Int => "int",
        Ty::Bool => "bool",
        Ty::Unit => "unit",
    }
}

fn build_cfg(f: &Function) -> Result<Vec<Vec<usize>>, String> {
    let n = f.blocks.len();
    let mut succs = vec![Vec::new(); n];
    for (b, block) in f.blocks.iter().enumerate() {
        let mut add = |call: &BlockCall| -> Result<(), String> {
            let t = call.block.0 as usize;
            if t >= n {
                return Err(format!(
                    "block b{b} in function {} calls unknown block b{}",
                    f.name, call.block.0
                ));
            }
            succs[b].push(t);
            Ok(())
        };
        match &block.term {
            Terminator::Jump(c) => add(c)?,
            Terminator::Branch { then, els, .. } => {
                add(then)?;
                add(els)?;
            }
            Terminator::Return(_) | Terminator::Unreachable => {}
        }
    }
    Ok(succs)
}

fn define_value(
    f: &Function,
    defs: &mut HashMap<u32, (usize, usize)>,
    v: Value,
    block: usize,
    order: usize,
) -> Result<(), String> {
    if v.0 as usize >= f.value_types.len() {
        return Err(format!(
            "value v{} is not in value_types of function {}",
            v.0, f.name
        ));
    }
    if defs.insert(v.0, (block, order)).is_some() {
        return Err(format!(
            "value v{} is defined more than once in function {}",
            v.0, f.name
        ));
    }
    Ok(())
}

fn use_value(
    f: &Function,
    defs: &HashMap<u32, (usize, usize)>,
    idom: &[Option<BlockId>],
    block: usize,
    order: usize,
    v: Value,
) -> Result<Ty, String> {
    let Some(&(dblock, dorder)) = defs.get(&v.0) else {
        return Err(format!(
            "use of undefined value v{} in function {}",
            v.0, f.name
        ));
    };
    let ok = if dblock == block {
        dorder < order
    } else {
        dominates(idom, BlockId(dblock as u32), BlockId(block as u32))
    };
    if !ok {
        return Err(format!(
            "use of v{} in block b{block} is not dominated by its definition in block b{dblock} (function {})",
            v.0, f.name
        ));
    }
    Ok(f.value_types[v.0 as usize])
}

fn expect_result(
    f: &Function,
    inst: &Inst,
    expected: Ty,
    kind: &str,
) -> Result<(), String> {
    match inst.result {
        Some(r) => {
            let got = f.value_types[r.0 as usize];
            if got != expected {
                return Err(format!(
                    "{kind} result v{} has type {}, expected {} (function {})",
                    r.0,
                    ty_name(got),
                    ty_name(expected),
                    f.name
                ));
            }
            Ok(())
        }
        None => Err(format!(
            "{kind} must produce a {} result (function {})",
            ty_name(expected),
            f.name
        )),
    }
}

fn expect_no_result(f: &Function, inst: &Inst, kind: &str) -> Result<(), String> {
    match inst.result {
        None => Ok(()),
        Some(r) => Err(format!(
            "{kind} must not produce a result, got v{} (function {})",
            r.0, f.name
        )),
    }
}

fn check_block_call(
    f: &Function,
    defs: &HashMap<u32, (usize, usize)>,
    idom: &[Option<BlockId>],
    source: usize,
    order: usize,
    call: &BlockCall,
) -> Result<(), String> {
    let target = call.block.0 as usize;
    let params = &f.blocks[target].params;
    if call.args.len() != params.len() {
        return Err(format!(
            "block call from b{source} to b{target} passes {} args but b{target} has {} params (arg count mismatch) in function {}",
            call.args.len(),
            params.len(),
            f.name
        ));
    }
    for (i, (arg, param)) in call.args.iter().zip(params).enumerate() {
        let got = use_value(f, defs, idom, source, order, *arg)?;
        let expected = f.value_types[param.0 as usize];
        if got != expected {
            return Err(format!(
                "block call from b{source} to b{target} arg {i} has type {}, expected {} (type mismatch) in function {}",
                ty_name(got),
                ty_name(expected),
                f.name
            ));
        }
    }
    Ok(())
}

fn verify_function(m: &Module, f: &Function) -> Result<(), String> {
    if f.blocks.is_empty() {
        return Err(format!("function {} has no entry block", f.name));
    }
    let n = f.blocks.len();
    build_cfg(f)?;
    let preds = predecessors(f);
    if !preds[0].is_empty() {
        return Err(format!(
            "entry block b0 in function {} has predecessors",
            f.name
        ));
    }
    let reachable = reverse_postorder(f);
    if reachable.len() != n {
        let mut seen = vec![false; n];
        for b in &reachable {
            seen[b.0 as usize] = true;
        }
        let missing = seen.iter().position(|&s| !s).unwrap_or(0);
        return Err(format!(
            "block b{missing} in function {} is unreachable",
            f.name
        ));
    }
    let idom = idoms(f);

    let mut defs: HashMap<u32, (usize, usize)> = HashMap::new();
    for (b, block) in f.blocks.iter().enumerate() {
        for &p in &block.params {
            define_value(f, &mut defs, p, b, 0)?;
        }
        for (i, inst) in block.insts.iter().enumerate() {
            if let Some(r) = inst.result {
                define_value(f, &mut defs, r, b, i + 1)?;
            }
        }
    }

    for (b, block) in f.blocks.iter().enumerate() {
        for (i, inst) in block.insts.iter().enumerate() {
            let order = i + 1;
            match &inst.kind {
                InstKind::Iconst(n) => {
                    let Some(r) = inst.result else {
                        return Err(format!(
                            "iconst must produce a result (function {})",
                            f.name
                        ));
                    };
                    let got = f.value_types[r.0 as usize];
                    let ok = match got {
                        Ty::Int => true,
                        Ty::Bool => matches!(*n, 0 | 1),
                        Ty::Unit => false,
                    };
                    if !ok {
                        return Err(format!(
                            "iconst result v{} has type {}, expected int or bool 0/1 (function {})",
                            r.0,
                            ty_name(got),
                            f.name
                        ));
                    }
                }
                InstKind::Binary(_, a, bv) => {
                    expect_result(f, inst, Ty::Int, "binary")?;
                    let ta = use_value(f, &defs, &idom, b, order, *a)?;
                    let tb = use_value(f, &defs, &idom, b, order, *bv)?;
                    if ta != Ty::Int || tb != Ty::Int {
                        return Err(format!(
                            "binary operands must be int (function {})",
                            f.name
                        ));
                    }
                }
                InstKind::Cmp(op, a, bv) => {
                    expect_result(f, inst, Ty::Bool, "cmp")?;
                    let ta = use_value(f, &defs, &idom, b, order, *a)?;
                    let tb = use_value(f, &defs, &idom, b, order, *bv)?;
                    let ok = match op {
                        CmpOp::Eq | CmpOp::Ne => {
                            ta == tb && matches!(ta, Ty::Int | Ty::Bool)
                        }
                        CmpOp::Lt | CmpOp::Le | CmpOp::Gt | CmpOp::Ge => {
                            ta == Ty::Int && tb == Ty::Int
                        }
                    };
                    if !ok {
                        return Err(format!(
                            "invalid cmp operand types (function {})",
                            f.name
                        ));
                    }
                }
                InstKind::Neg(v) => {
                    expect_result(f, inst, Ty::Int, "neg")?;
                    let t = use_value(f, &defs, &idom, b, order, *v)?;
                    if t != Ty::Int {
                        return Err(format!(
                            "neg operand must be int (function {})",
                            f.name
                        ));
                    }
                }
                InstKind::Not(v) => {
                    expect_result(f, inst, Ty::Bool, "not")?;
                    let t = use_value(f, &defs, &idom, b, order, *v)?;
                    if t != Ty::Bool {
                        return Err(format!(
                            "not operand must be bool (function {})",
                            f.name
                        ));
                    }
                }
                InstKind::Copy(v) => {
                    let Some(r) = inst.result else {
                        return Err(format!(
                            "copy must produce a result (function {})",
                            f.name
                        ));
                    };
                    let t = use_value(f, &defs, &idom, b, order, *v)?;
                    let got = f.value_types[r.0 as usize];
                    if got != t {
                        return Err(format!(
                            "copy result v{} has type {}, expected {} (function {})",
                            r.0,
                            ty_name(got),
                            ty_name(t),
                            f.name
                        ));
                    }
                }
                InstKind::Call(fid, args) => {
                    let Some(callee) = m.funcs.get(fid.0 as usize) else {
                        return Err(format!(
                            "call to unknown function f{} in function {}",
                            fid.0, f.name
                        ));
                    };
                    let kind = format!("call f{}", fid.0);
                    if callee.ret == Ty::Unit {
                        expect_no_result(f, inst, &kind)?;
                    } else {
                        expect_result(f, inst, callee.ret, &kind)?;
                    }
                    let cparams = callee
                        .blocks
                        .first()
                        .map(|blk| blk.params.as_slice())
                        .unwrap_or(&[]);
                    if args.len() != cparams.len() {
                        return Err(format!(
                            "{kind} passes {} args but expects {} (arg count mismatch) in function {}",
                            args.len(),
                            cparams.len(),
                            f.name
                        ));
                    }
                    for (arg, param) in args.iter().zip(cparams) {
                        let got = use_value(f, &defs, &idom, b, order, *arg)?;
                        let expected = callee
                            .value_types
                            .get(param.0 as usize)
                            .copied()
                            .ok_or_else(|| {
                                format!("callee f{} has invalid param value", fid.0)
                            })?;
                        if got != expected {
                            return Err(format!(
                                "{kind} argument has type {}, expected {} (type mismatch) in function {}",
                                ty_name(got),
                                ty_name(expected),
                                f.name
                            ));
                        }
                    }
                }
                InstKind::ScoreLoad { .. } => {
                    expect_result(f, inst, Ty::Int, "score_load")?;
                }
                InstKind::ScoreStore { value, .. } => {
                    expect_no_result(f, inst, "score_store")?;
                    let t = use_value(f, &defs, &idom, b, order, *value)?;
                    if t != Ty::Int {
                        return Err(format!(
                            "score_store value must be int (function {})",
                            f.name
                        ));
                    }
                }
                InstKind::ArrayLoad { array, index, .. } => {
                    let Some(info) = m.arrays.get(array.0 as usize) else {
                        return Err(format!(
                            "array_load uses unknown array a{} (function {})",
                            array.0, f.name
                        ));
                    };
                    expect_result(f, inst, info.elem, "array_load")?;
                    let t = use_value(f, &defs, &idom, b, order, *index)?;
                    if t != Ty::Int {
                        return Err(format!(
                            "array_load index must be int (function {})",
                            f.name
                        ));
                    }
                }
                InstKind::ArrayStore { array, index, value, .. } => {
                    let Some(info) = m.arrays.get(array.0 as usize) else {
                        return Err(format!(
                            "array_store uses unknown array a{} (function {})",
                            array.0, f.name
                        ));
                    };
                    expect_no_result(f, inst, "array_store")?;
                    let ti = use_value(f, &defs, &idom, b, order, *index)?;
                    if ti != Ty::Int {
                        return Err(format!(
                            "array_store index must be int (function {})",
                            f.name
                        ));
                    }
                    let tv = use_value(f, &defs, &idom, b, order, *value)?;
                    if tv != info.elem {
                        return Err(format!(
                            "array_store value has type {}, expected {} (function {})",
                            ty_name(tv),
                            ty_name(info.elem),
                            f.name
                        ));
                    }
                }
                InstKind::RawCmd(parts) => {
                    expect_no_result(f, inst, "raw_cmd")?;
                    for v in RawPart::values(parts) {
                        use_value(f, &defs, &idom, b, order, v)?;
                    }
                }
                InstKind::RawTest(parts) => {
                    expect_result(f, inst, Ty::Bool, "raw_test")?;
                    for v in RawPart::values(parts) {
                        use_value(f, &defs, &idom, b, order, v)?;
                    }
                }
            }
        }
        let order = block.insts.len() + 1;
        match &block.term {
            Terminator::Jump(call) => {
                check_block_call(f, &defs, &idom, b, order, call)?;
            }
            Terminator::Branch { cond, then, els } => {
                let t = use_value(f, &defs, &idom, b, order, *cond)?;
                if t != Ty::Bool {
                    return Err(format!(
                        "branch condition v{} has type {}, expected bool (function {})",
                        cond.0,
                        ty_name(t),
                        f.name
                    ));
                }
                check_block_call(f, &defs, &idom, b, order, then)?;
                check_block_call(f, &defs, &idom, b, order, els)?;
            }
            Terminator::Return(Some(v)) => {
                let t = use_value(f, &defs, &idom, b, order, *v)?;
                if t != f.ret {
                    return Err(format!(
                        "return value v{} has type {}, expected {} (function {})",
                        v.0,
                        ty_name(t),
                        ty_name(f.ret),
                        f.name
                    ));
                }
            }
            Terminator::Return(None) => {
                if f.ret != Ty::Unit {
                    return Err(format!(
                        "non-unit function {} returns without a value",
                        f.name
                    ));
                }
            }
            Terminator::Unreachable => {}
        }
    }
    Ok(())
}

pub fn verify(m: &Module) -> Result<(), String> {
    for f in &m.funcs {
        verify_function(m, f)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::print::print_function;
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

    fn func(name: &str, ret: Ty, value_types: Vec<Ty>, blocks: Vec<Block>) -> Function {
        Function {
            name: name.to_string(),
            export: false,
            tick: false,
            load: false,
            ret,
            blocks,
            value_types,
        }
    }

    fn jump(b: u32, args: Vec<u32>) -> Terminator {
        Terminator::Jump(BlockCall {
            block: BlockId(b),
            args: args.into_iter().map(Value).collect(),
        })
    }

    fn loop_func() -> Function {
        func(
            "sum_squares",
            Ty::Int,
            vec![
                Ty::Int,  // v0
                Ty::Int,  // v1
                Ty::Int,  // v2
                Ty::Int,  // v3
                Ty::Bool, // v4
                Ty::Int,  // v5
                Ty::Int,  // v6
                Ty::Int,  // v7
                Ty::Int,  // v8
                Ty::Int,  // v9
                Ty::Int,  // v10
                Ty::Int,  // v11
            ],
            vec![
                Block {
                    params: vec![Value(0)],
                    insts: vec![inst(Some(1), InstKind::Iconst(0))],
                    term: jump(1, vec![1, 0]),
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
                    term: jump(1, vec![8, 10]),
                },
                Block {
                    params: vec![Value(11)],
                    insts: vec![],
                    term: Terminator::Return(Some(Value(11))),
                },
            ],
        )
    }

    fn module(f: Function) -> Module {
        Module {
            funcs: vec![f],
            arrays: Vec::new(),
        }
    }

    fn module_with_arrays(f: Function, arrays: Vec<scorch_sema::ArrayInfo>) -> Module {
        Module {
            funcs: vec![f],
            arrays,
        }
    }

    #[test]
    fn verify_accepts_loop() {
        assert_eq!(verify(&module(loop_func())), Ok(()));
        assert!(!print_function(&loop_func()).is_empty());
    }

    #[test]
    fn verify_rejects_undefined_use() {
        let f = func(
            "f",
            Ty::Int,
            vec![Ty::Int],
            vec![Block {
                params: vec![],
                insts: vec![],
                term: Terminator::Return(Some(Value(0))),
            }],
        );
        let err = verify(&module(f)).unwrap_err();
        assert!(err.contains("undefined"), "{err}");
    }

    #[test]
    fn verify_rejects_duplicate_definition() {
        let f = func(
            "f",
            Ty::Int,
            vec![Ty::Int],
            vec![Block {
                params: vec![Value(0)],
                insts: vec![inst(Some(0), InstKind::Iconst(0))],
                term: Terminator::Return(Some(Value(0))),
            }],
        );
        let err = verify(&module(f)).unwrap_err();
        assert!(err.contains("defined"), "{err}");
    }

    #[test]
    fn verify_rejects_arg_count_mismatch() {
        let f = func(
            "f",
            Ty::Int,
            vec![Ty::Int, Ty::Int],
            vec![
                Block {
                    params: vec![],
                    insts: vec![],
                    term: jump(1, vec![0]),
                },
                Block {
                    params: vec![Value(0), Value(1)],
                    insts: vec![],
                    term: Terminator::Return(Some(Value(0))),
                },
            ],
        );
        let err = verify(&module(f)).unwrap_err();
        assert!(err.contains("arg"), "{err}");
    }

    #[test]
    fn verify_rejects_arg_type_mismatch() {
        let f = func(
            "f",
            Ty::Unit,
            vec![Ty::Int, Ty::Bool],
            vec![
                Block {
                    params: vec![],
                    insts: vec![inst(Some(0), InstKind::Iconst(0))],
                    term: jump(1, vec![0]),
                },
                Block {
                    params: vec![Value(1)],
                    insts: vec![],
                    term: Terminator::Return(None),
                },
            ],
        );
        let err = verify(&module(f)).unwrap_err();
        assert!(err.contains("type"), "{err}");
    }

    #[test]
    fn verify_rejects_entry_with_predecessor() {
        let f = func(
            "f",
            Ty::Unit,
            vec![],
            vec![
                Block {
                    params: vec![],
                    insts: vec![],
                    term: jump(1, vec![]),
                },
                Block {
                    params: vec![],
                    insts: vec![],
                    term: jump(0, vec![]),
                },
            ],
        );
        let err = verify(&module(f)).unwrap_err();
        assert!(err.contains("entry"), "{err}");
    }

    #[test]
    fn verify_rejects_unreachable_block() {
        let f = func(
            "f",
            Ty::Unit,
            vec![],
            vec![
                Block {
                    params: vec![],
                    insts: vec![],
                    term: Terminator::Return(None),
                },
                Block {
                    params: vec![],
                    insts: vec![],
                    term: Terminator::Return(None),
                },
            ],
        );
        let err = verify(&module(f)).unwrap_err();
        assert!(err.contains("unreachable"), "{err}");
    }

    #[test]
    fn verify_rejects_use_not_dominated() {
        let f = func(
            "f",
            Ty::Int,
            vec![Ty::Bool, Ty::Int, Ty::Int],
            vec![
                Block {
                    params: vec![Value(0)],
                    insts: vec![],
                    term: Terminator::Branch {
                        cond: Value(0),
                        then: BlockCall {
                            block: BlockId(1),
                            args: vec![],
                        },
                        els: BlockCall {
                            block: BlockId(2),
                            args: vec![],
                        },
                    },
                },
                Block {
                    params: vec![],
                    insts: vec![inst(Some(1), InstKind::Iconst(1))],
                    term: Terminator::Return(Some(Value(1))),
                },
                Block {
                    params: vec![],
                    insts: vec![inst(
                        Some(2),
                        InstKind::Binary(BinOp::Add, Value(1), Value(1)),
                    )],
                    term: Terminator::Return(Some(Value(2))),
                },
            ],
        );
        let err = verify(&module(f)).unwrap_err();
        assert!(err.contains("dominate"), "{err}");
    }

    #[test]
    fn verify_rejects_use_before_definition() {
        let f = func(
            "f",
            Ty::Int,
            vec![Ty::Int, Ty::Int],
            vec![Block {
                params: vec![],
                insts: vec![
                    inst(Some(0), InstKind::Binary(BinOp::Add, Value(1), Value(1))),
                    inst(Some(1), InstKind::Iconst(0)),
                ],
                term: Terminator::Return(Some(Value(0))),
            }],
        );
        let err = verify(&module(f)).unwrap_err();
        assert!(err.contains("dominate"), "{err}");
    }

    #[test]
    fn verify_accepts_bool_iconst() {
        let f = func(
            "f",
            Ty::Bool,
            vec![Ty::Bool, Ty::Bool],
            vec![
                Block {
                    params: vec![Value(0)],
                    insts: vec![inst(Some(1), InstKind::Iconst(1))],
                    term: Terminator::Branch {
                        cond: Value(1),
                        then: BlockCall {
                            block: BlockId(1),
                            args: vec![],
                        },
                        els: BlockCall {
                            block: BlockId(2),
                            args: vec![],
                        },
                    },
                },
                Block {
                    params: vec![],
                    insts: vec![],
                    term: Terminator::Return(Some(Value(1))),
                },
                Block {
                    params: vec![],
                    insts: vec![],
                    term: Terminator::Return(Some(Value(0))),
                },
            ],
        );
        assert_eq!(verify(&module(f)), Ok(()));
    }

    #[test]
    fn verify_rejects_bool_iconst_2() {
        let f = func(
            "f",
            Ty::Bool,
            vec![Ty::Bool],
            vec![Block {
                params: vec![],
                insts: vec![inst(Some(0), InstKind::Iconst(2))],
                term: Terminator::Return(Some(Value(0))),
            }],
        );
        let err = verify(&module(f)).unwrap_err();
        assert!(err.contains("iconst") && err.contains("bool"), "{err}");
    }

    #[test]
    fn verify_accepts_copy() {
        let f = func(
            "f",
            Ty::Int,
            vec![Ty::Int, Ty::Int],
            vec![Block {
                params: vec![Value(0)],
                insts: vec![inst(Some(1), InstKind::Copy(Value(0)))],
                term: Terminator::Return(Some(Value(1))),
            }],
        );
        assert_eq!(verify(&module(f)), Ok(()));
    }

    #[test]
    fn verify_rejects_copy_type_mismatch() {
        let f = func(
            "f",
            Ty::Unit,
            vec![Ty::Int, Ty::Bool],
            vec![Block {
                params: vec![Value(0)],
                insts: vec![inst(Some(1), InstKind::Copy(Value(0)))],
                term: Terminator::Return(None),
            }],
        );
        let err = verify(&module(f)).unwrap_err();
        assert!(err.contains("copy") && err.contains("type"), "{err}");
    }

    #[test]
    fn verify_rejects_bad_bool_results() {
        let cases = [
            (
                InstKind::Cmp(CmpOp::Eq, Value(0), Value(0)),
                Ty::Int,
                "cmp",
            ),
            (InstKind::Not(Value(0)), Ty::Int, "not"),
            (
            InstKind::RawTest(vec![crate::ir::RawPart::Lit("x".to_string())]),
            Ty::Int,
            "raw_test",
        ),
        ];
        for (kind, result_ty, name) in cases {
            let f = func(
                "f",
                Ty::Unit,
                vec![Ty::Int, result_ty],
                vec![Block {
                    params: vec![Value(0)],
                    insts: vec![inst(Some(1), kind)],
                    term: Terminator::Return(None),
                }],
            );
            let err = verify(&module(f)).unwrap_err();
            assert!(err.to_lowercase().contains(name), "{name}: {err}");
        }
    }

    fn array_info() -> scorch_sema::ArrayInfo {
        scorch_sema::ArrayInfo {
            name: "a".to_string(),
            elem: Ty::Int,
            len: 4,
        }
    }

    #[test]
    fn verify_accepts_array_load_and_store() {
        let f = func(
            "f",
            Ty::Int,
            vec![Ty::Int, Ty::Int],
            vec![Block {
                params: vec![Value(0)],
                insts: vec![
                    inst(
                        Some(1),
                        InstKind::ArrayLoad {
                            array: scorch_sema::ArrayId(0),
                            index: Value(0),
                            in_bounds: false,
                        },
                    ),
                    inst(
                        None,
                        InstKind::ArrayStore {
                            array: scorch_sema::ArrayId(0),
                            index: Value(0),
                            value: Value(1),
                            in_bounds: false,
                        },
                    ),
                ],
                term: Terminator::Return(Some(Value(1))),
            }],
        );
        assert_eq!(verify(&module_with_arrays(f, vec![array_info()])), Ok(()));
    }

    #[test]
    fn verify_rejects_bad_array_id() {
        let f = func(
            "f",
            Ty::Int,
            vec![Ty::Int, Ty::Int],
            vec![Block {
                params: vec![Value(0)],
                insts: vec![inst(
                    Some(1),
                    InstKind::ArrayLoad {
                        array: scorch_sema::ArrayId(1),
                        index: Value(0),
                        in_bounds: false,
                    },
                )],
                term: Terminator::Return(Some(Value(1))),
            }],
        );
        let err = verify(&module_with_arrays(f, vec![array_info()])).unwrap_err();
        assert!(err.contains("array"), "{err}");
    }

    #[test]
    fn verify_rejects_bool_array_index() {
        let f = func(
            "f",
            Ty::Int,
            vec![Ty::Bool, Ty::Int],
            vec![Block {
                params: vec![Value(0)],
                insts: vec![inst(
                    Some(1),
                    InstKind::ArrayLoad {
                        array: scorch_sema::ArrayId(0),
                        index: Value(0),
                        in_bounds: false,
                    },
                )],
                term: Terminator::Return(Some(Value(1))),
            }],
        );
        let err = verify(&module_with_arrays(f, vec![array_info()])).unwrap_err();
        assert!(err.contains("index"), "{err}");
    }

    #[test]
    fn verify_rejects_wrong_array_store_value_type() {
        let f = func(
            "f",
            Ty::Unit,
            vec![Ty::Int, Ty::Bool],
            vec![Block {
                params: vec![Value(0), Value(1)],
                insts: vec![inst(
                    None,
                    InstKind::ArrayStore {
                        array: scorch_sema::ArrayId(0),
                        index: Value(0),
                        value: Value(1),
                        in_bounds: false,
                    },
                )],
                term: Terminator::Return(None),
            }],
        );
        let err = verify(&module_with_arrays(f, vec![array_info()])).unwrap_err();
        assert!(err.contains("value"), "{err}");
    }

    #[test]
    fn verify_rejects_array_store_with_result() {
        let f = func(
            "f",
            Ty::Unit,
            vec![Ty::Int, Ty::Int, Ty::Int],
            vec![Block {
                params: vec![Value(0), Value(1)],
                insts: vec![inst(
                    Some(2),
                    InstKind::ArrayStore {
                        array: scorch_sema::ArrayId(0),
                        index: Value(0),
                        value: Value(1),
                        in_bounds: false,
                    },
                )],
                term: Terminator::Return(None),
            }],
        );
        let err = verify(&module_with_arrays(f, vec![array_info()])).unwrap_err();
        assert!(err.contains("array_store") && err.contains("result"), "{err}");
    }
}
