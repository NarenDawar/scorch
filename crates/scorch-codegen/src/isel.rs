use std::collections::{BTreeMap, BTreeSet};

use scorch_ir::callgraph::is_recursive_call;
use scorch_ir::ir::{
    BinOp, BlockCall, BlockId, CmpOp, Function, Inst, InstKind, Terminator, Value,
};
use scorch_sema::{ArrayInfo, FuncId};
use scorch_syntax::span::{SourceMap, Span};

use crate::liveness::Liveness;
use crate::lower::{emit_parallel_copy, emit_restore, emit_save};
use crate::macros::{self, MacroCall, RawText};
use crate::names::Names;
use crate::regalloc::{fuses_into_branch, Alloc};

pub struct Ctx<'a> {
    pub f: &'a Function,
    pub fid: FuncId,
    pub alloc: &'a Alloc,
    pub names: &'a Names,
    pub obj: String,
    pub consts: &'a mut BTreeSet<i32>,
    pub live: &'a Liveness,
    pub scc: &'a [Option<usize>],
    pub arrays: &'a [ArrayInfo],
    pub macros: &'a mut BTreeMap<String, Vec<String>>,
    pub macro_next: &'a mut u32,
}

pub enum SelTerm {
    Jump {
        target: BlockId,
        copies: Vec<(String, String)>,
    },
    Branch {
        cond: String,
        then: (BlockId, Vec<(String, String)>),
        els: (BlockId, Vec<(String, String)>),
    },
    Return(Vec<String>),
    Unreachable,
}

pub struct SelBlock {
    pub body: Vec<String>,
    pub term: SelTerm,
}

fn const_values(f: &Function) -> BTreeMap<Value, i32> {
    macros::const_values(f)
}

fn reg_opt(cx: &Ctx, v: Value) -> Option<u32> {
    cx.alloc.reg_of.get(v.0 as usize).copied().flatten()
}

fn reg(cx: &Ctx, v: Value) -> String {
    match reg_opt(cx, v) {
        Some(k) => cx.names.reg(cx.fid, k),
        None => panic!(
            "instruction selection: v{} in {} has no register (compiler bug)",
            v.0, cx.f.name
        ),
    }
}

fn emit_comment(
    map: &SourceMap,
    last: &mut Option<(String, u32)>,
    span: Span,
    out: &mut Vec<String>,
) {
    let loc = map.line_of(span);
    if last.as_ref() != Some(&loc) {
        out.push(format!("# {}:{}", loc.0, loc.1));
        *last = Some(loc);
    }
}

fn copy_line(dest: &str, obj: &str, src: &str) -> String {
    format!("scoreboard players operation {dest} {obj} = {src} {obj}")
}

fn bin_op(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+=",
        BinOp::Sub => "-=",
        BinOp::Mul => "*=",
        BinOp::Div => "/=",
        BinOp::Rem => "%=",
        BinOp::Min => "<",
        BinOp::Max => ">",
    }
}

pub fn select_block(cx: &mut Ctx, b: BlockId, map: &SourceMap) -> SelBlock {
    let f = cx.f;
    let consts = const_values(f);
    let block = &f.blocks[b.0 as usize];
    let mut body = Vec::new();
    let mut last = None;
    for (ii, inst) in block.insts.iter().enumerate() {
        emit_comment(map, &mut last, inst.span, &mut body);
        select_inst(cx, &consts, b, ii, inst, &mut body);
    }
    let term = select_term(cx, &consts, b, &block.term);
    SelBlock { body, term }
}

fn select_inst(
    cx: &mut Ctx,
    consts: &BTreeMap<Value, i32>,
    b: BlockId,
    ii: usize,
    inst: &Inst,
    out: &mut Vec<String>,
) {
    let obj = cx.obj.clone();
    match &inst.kind {
        InstKind::Iconst(n) => {
            if let Some(d) = inst.result
                && reg_opt(cx, d).is_some()
            {
                let rd = reg(cx, d);
                out.push(format!("scoreboard players set {rd} {obj} {n}"));
            }
        }
        InstKind::Binary(op, a, bv) => {
            let Some(d) = inst.result else {
                return;
            };
            let mut a = *a;
            let mut b = *bv;
            let commutative =
                matches!(op, BinOp::Add | BinOp::Mul | BinOp::Min | BinOp::Max);
            let a_const = consts.contains_key(&a);
            let b_const = consts.contains_key(&b);
            if commutative && a_const && !b_const {
                std::mem::swap(&mut a, &mut b);
            }
            let rd = reg(cx, d);
            if commutative {
                let rd_index = reg_opt(cx, d);
                let ra_index = reg_opt(cx, a);
                let rb_index = reg_opt(cx, b);
                if rb_index.is_some() && rb_index == rd_index && ra_index != rd_index {
                    std::mem::swap(&mut a, &mut b);
                }
            }
            let ra = reg(cx, a);
            if rd != ra {
                out.push(copy_line(&rd, &obj, &ra));
            }
            if let Some(&c) = consts.get(&b) {
                match op {
                    BinOp::Add => {
                        if c > 0 {
                            out.push(format!("scoreboard players add {rd} {obj} {c}"));
                        } else if c < 0 && c != i32::MIN {
                            out.push(format!("scoreboard players remove {rd} {obj} {}", -c));
                        } else if c == i32::MIN {
                            let holder = Names::const_holder(c);
                            cx.consts.insert(c);
                            out.push(format!(
                                "scoreboard players operation {rd} {obj} += {holder} {obj}"
                            ));
                        }
                    }
                    BinOp::Sub => {
                        if c > 0 {
                            out.push(format!("scoreboard players remove {rd} {obj} {c}"));
                        } else if c < 0 && c != i32::MIN {
                            out.push(format!("scoreboard players add {rd} {obj} {}", -c));
                        } else if c == i32::MIN {
                            let holder = Names::const_holder(c);
                            cx.consts.insert(c);
                            out.push(format!(
                                "scoreboard players operation {rd} {obj} -= {holder} {obj}"
                            ));
                        }
                    }
                    _ => {
                        let holder = Names::const_holder(c);
                        cx.consts.insert(c);
                        out.push(format!(
                            "scoreboard players operation {rd} {obj} {} {holder} {obj}",
                            bin_op(*op)
                        ));
                    }
                }
            } else {
                let rb = reg(cx, b);
                out.push(format!(
                    "scoreboard players operation {rd} {obj} {} {rb} {obj}",
                    bin_op(*op)
                ));
            }
        }
        InstKind::Neg(a) => {
            if let Some(d) = inst.result {
                let rd = reg(cx, d);
                let ra = reg(cx, *a);
                out.push(format!("scoreboard players set {rd} {obj} 0"));
                out.push(format!("scoreboard players operation {rd} {obj} -= {ra} {obj}"));
            }
        }
        InstKind::Cmp(op, a, bv) => {
            if fuses_into_branch(cx.f, b, ii) {
                return;
            }
            if let Some(d) = inst.result {
                let rd = reg(cx, d);
                let cond = cmp_cond(cx, consts, *op, *a, *bv);
                out.push(format!(
                    "execute store success score {rd} {obj} {cond}"
                ));
            }
        }
        InstKind::Not(a) => {
            if fuses_into_branch(cx.f, b, ii) {
                return;
            }
            if let Some(d) = inst.result {
                let rd = reg(cx, d);
                let ra = reg(cx, *a);
                out.push(format!(
                    "execute store success score {rd} {obj} if score {ra} {obj} matches 0"
                ));
            }
        }
        InstKind::RawTest(parts) => {
            if fuses_into_branch(cx.f, b, ii) {
                return;
            }
            if let Some(d) = inst.result {
                let rd = reg(cx, d);
                match macros::resolve_raw(parts, consts) {
                    RawText::Plain(text) => {
                        out.push(format!(
                            "execute store success score {rd} {obj} if {text}"
                        ));
                    }
                    RawText::Macro { values, template } => {
                        let holders: Vec<String> =
                            values.iter().map(|&v| reg(cx, v)).collect();
                        let emitted = macros::emit_macro_call(
                            cx.names,
                            cx.fid,
                            &obj,
                            cx.macro_next,
                            &holders,
                            &template,
                            MacroCall::Test { dest: &rd },
                            out,
                        );
                        cx.macros.insert(emitted.loc, vec![emitted.file_line]);
                    }
                }
            }
        }
        InstKind::Copy(a) => {
            let Some(d) = inst.result else {
                return;
            };
            let Some(rd_index) = reg_opt(cx, d) else {
                return;
            };
            let rd = cx.names.reg(cx.fid, rd_index);
            if let Some(&c) = consts.get(a) {
                out.push(format!("scoreboard players set {rd} {obj} {c}"));
            } else {
                let ra = reg(cx, *a);
                if rd != ra {
                    out.push(copy_line(&rd, &obj, &ra));
                }
            }
        }
        InstKind::Call(g, args) => {
            if is_recursive_call(cx.scc, cx.fid, *g) {
                let saved: Vec<String> = cx
                    .live
                    .live_after(b, ii)
                    .into_iter()
                    .filter(|v| Some(*v) != inst.result)
                    .filter_map(|v| reg_opt(cx, v))
                    .map(|k| cx.names.reg(cx.fid, k))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                emit_save(out, &obj, &saved);
                let pairs: Vec<(String, String)> = args
                    .iter()
                    .enumerate()
                    .map(|(i, arg)| (cx.names.param(*g, i), reg(cx, *arg)))
                    .collect();
                emit_parallel_copy(cx.fid, &obj, cx.names, &pairs, out);
                out.push(format!(
                    "function {}",
                    cx.names.block_fn(*g, BlockId(0))
                ));
                if let Some(d) = inst.result
                    && reg_opt(cx, d).is_some()
                {
                    let rd = reg(cx, d);
                    let ret = cx.names.ret(*g);
                    out.push(copy_line(&rd, &obj, &ret));
                }
                emit_restore(out, &obj, &saved);
            } else {
                for (i, arg) in args.iter().enumerate() {
                    let ra = reg(cx, *arg);
                    let p = cx.names.param(*g, i);
                    out.push(copy_line(&p, &obj, &ra));
                }
                out.push(format!(
                    "function {}",
                    cx.names.block_fn(*g, BlockId(0))
                ));
                if let Some(d) = inst.result
                    && reg_opt(cx, d).is_some()
                {
                    let rd = reg(cx, d);
                    let ret = cx.names.ret(*g);
                    out.push(copy_line(&rd, &obj, &ret));
                }
            }
        }
        InstKind::ScoreLoad { holder, obj: target } => {
            if let Some(d) = inst.result
                && reg_opt(cx, d).is_some()
            {
                let rd = reg(cx, d);
                out.push(format!(
                    "scoreboard players operation {rd} {obj} = {holder} {target}"
                ));
            }
        }
        InstKind::ScoreStore {
            holder,
            obj: target,
            value,
        } => {
            if let Some(&c) = consts.get(value) {
                out.push(format!("scoreboard players set {holder} {target} {c}"));
            } else {
                let rv = reg(cx, *value);
                out.push(format!(
                    "scoreboard players operation {holder} {target} = {rv} {obj}"
                ));
            }
        }
        InstKind::ArrayLoad {
            array,
            index,
            in_bounds: _,
        } => {
            let Some(d) = inst.result else {
                return;
            };
            if reg_opt(cx, d).is_none() {
                return;
            }
            let info = &cx.arrays[array.0 as usize];
            let rd = reg(cx, d);
            if let Some(&c) = consts.get(index) {
                if c >= 0 && (c as u32) < info.len {
                    let elem = Names::element(&info.name, c);
                    out.push(format!(
                        "scoreboard players operation {rd} {obj} = {elem} {obj}"
                    ));
                } else {
                    out.push(format!("scoreboard players set {rd} {obj} 0"));
                }
            } else {
                let index_holder = reg(cx, *index);
                let template = format!(
                    "scoreboard players operation {rd} {obj} = $a.{}.$(v0) {obj}",
                    info.name
                );
                let emitted = macros::emit_macro_call(
                    cx.names,
                    cx.fid,
                    &obj,
                    cx.macro_next,
                    &[index_holder],
                    &template,
                    MacroCall::Cmd,
                    out,
                );
                cx.macros.insert(emitted.loc, vec![emitted.file_line]);
            }
        }
        InstKind::ArrayStore {
            array,
            index,
            value,
            in_bounds,
        } => {
            let info = &cx.arrays[array.0 as usize];
            if let Some(&c) = consts.get(index) {
                if c >= 0 && (c as u32) < info.len {
                    let elem = Names::element(&info.name, c);
                    if let Some(&cv) = consts.get(value) {
                        out.push(format!("scoreboard players set {elem} {obj} {cv}"));
                    } else {
                        let rv = reg(cx, *value);
                        out.push(format!(
                            "scoreboard players operation {elem} {obj} = {rv} {obj}"
                        ));
                    }
                }
            } else {
                let index_holder = reg(cx, *index);
                let body = if let Some(&cv) = consts.get(value) {
                    format!(
                        "scoreboard players set $a.{}.$(v0) {obj} {cv}",
                        info.name
                    )
                } else {
                    let rv = reg(cx, *value);
                    format!(
                        "scoreboard players operation $a.{}.$(v0) {obj} = {rv} {obj}",
                        info.name
                    )
                };
                let template = if *in_bounds {
                    body
                } else {
                    format!(
                        "execute if score {index_holder} {obj} matches 0..{} run {body}",
                        info.len - 1
                    )
                };
                let emitted = macros::emit_macro_call(
                    cx.names,
                    cx.fid,
                    &obj,
                    cx.macro_next,
                    &[index_holder],
                    &template,
                    MacroCall::Cmd,
                    out,
                );
                cx.macros.insert(emitted.loc, vec![emitted.file_line]);
            }
        }
        InstKind::RawCmd(parts) => match macros::resolve_raw(parts, consts) {
            RawText::Plain(text) => out.push(text),
            RawText::Macro { values, template } => {
                let holders: Vec<String> = values.iter().map(|&v| reg(cx, v)).collect();
                let emitted = macros::emit_macro_call(
                    cx.names,
                    cx.fid,
                    &obj,
                    cx.macro_next,
                    &holders,
                    &template,
                    MacroCall::Cmd,
                    out,
                );
                cx.macros.insert(emitted.loc, vec![emitted.file_line]);
            }
        },
    }
}

fn mirror(op: CmpOp) -> CmpOp {
    match op {
        CmpOp::Lt => CmpOp::Gt,
        CmpOp::Le => CmpOp::Ge,
        CmpOp::Gt => CmpOp::Lt,
        CmpOp::Ge => CmpOp::Le,
        CmpOp::Eq => CmpOp::Eq,
        CmpOp::Ne => CmpOp::Ne,
    }
}

fn cmp_cond(
    cx: &mut Ctx,
    consts: &BTreeMap<Value, i32>,
    op: CmpOp,
    a: Value,
    b: Value,
) -> String {
    let mut op = op;
    let mut a = a;
    let mut b = b;
    let a_const = consts.contains_key(&a);
    let b_const = consts.contains_key(&b);
    if a_const && !b_const {
        std::mem::swap(&mut a, &mut b);
        op = mirror(op);
    }
    let obj = cx.obj.clone();
    if let Some(&c) = consts.get(&b) {
        let overflow = match op {
            CmpOp::Lt => c == i32::MIN,
            CmpOp::Gt => c == i32::MAX,
            _ => false,
        };
        if overflow {
            let ra = reg(cx, a);
            let holder = Names::const_holder(c);
            cx.consts.insert(c);
            let sym = match op {
                CmpOp::Lt => "<",
                CmpOp::Gt => ">",
                _ => unreachable!(),
            };
            return format!("if score {ra} {obj} {sym} {holder} {obj}");
        }
        let ra = reg(cx, a);
        return match op {
            CmpOp::Lt => format!("if score {ra} {obj} matches ..{}", c - 1),
            CmpOp::Le => format!("if score {ra} {obj} matches ..{c}"),
            CmpOp::Gt => format!("if score {ra} {obj} matches {}..", c + 1),
            CmpOp::Ge => format!("if score {ra} {obj} matches {c}.."),
            CmpOp::Eq => format!("if score {ra} {obj} matches {c}"),
            CmpOp::Ne => format!("unless score {ra} {obj} matches {c}"),
        };
    }
    let ra = reg(cx, a);
    let rb = reg(cx, b);
    match op {
        CmpOp::Ne => format!("unless score {ra} {obj} = {rb} {obj}"),
        CmpOp::Eq => format!("if score {ra} {obj} = {rb} {obj}"),
        CmpOp::Lt => format!("if score {ra} {obj} < {rb} {obj}"),
        CmpOp::Le => format!("if score {ra} {obj} <= {rb} {obj}"),
        CmpOp::Gt => format!("if score {ra} {obj} > {rb} {obj}"),
        CmpOp::Ge => format!("if score {ra} {obj} >= {rb} {obj}"),
    }
}

fn condition_for_value(
    cx: &mut Ctx,
    consts: &BTreeMap<Value, i32>,
    b: BlockId,
    v: Value,
) -> String {
    let f = cx.f;
    let block = &f.blocks[b.0 as usize];
    if let Some(ii) = block.insts.len().checked_sub(1)
        && let inst = &block.insts[ii]
        && inst.result == Some(v)
        && fuses_into_branch(f, b, ii)
    {
        match &inst.kind {
            InstKind::Cmp(op, a, bv) => return cmp_cond(cx, consts, *op, *a, *bv),
            InstKind::Not(a) => {
                let ra = reg(cx, *a);
                let obj = cx.obj.clone();
                return format!("if score {ra} {obj} matches 0");
            }
            InstKind::RawTest(parts) => {
                if let RawText::Plain(text) = macros::resolve_raw(parts, consts) {
                    return format!("if {text}");
                }
            }
            _ => {}
        }
    }
    let rv = reg(cx, v);
    let obj = cx.obj.clone();
    format!("if score {rv} {obj} matches 1")
}

fn block_call_copies(cx: &Ctx, call: &BlockCall) -> Vec<(String, String)> {
    let target = &cx.f.blocks[call.block.0 as usize];
    let mut pairs = Vec::new();
    for (i, &param) in target.params.iter().enumerate().rev() {
        if reg_opt(cx, param).is_none() {
            continue;
        }
        let Some(&arg) = call.args.get(i) else {
            continue;
        };
        let dest = reg(cx, param);
        let src = reg(cx, arg);
        pairs.push((dest, src));
    }
    pairs
}

fn select_term(
    cx: &mut Ctx,
    consts: &BTreeMap<Value, i32>,
    b: BlockId,
    term: &Terminator,
) -> SelTerm {
    match term {
        Terminator::Jump(call) => SelTerm::Jump {
            target: call.block,
            copies: block_call_copies(cx, call),
        },
        Terminator::Branch { cond, then, els } => {
            let cond_text = condition_for_value(cx, consts, b, *cond);
            SelTerm::Branch {
                cond: cond_text,
                then: (then.block, block_call_copies(cx, then)),
                els: (els.block, block_call_copies(cx, els)),
            }
        }
        Terminator::Return(Some(v)) => {
            let obj = cx.obj.clone();
            let ret = cx.names.ret(cx.fid);
            if let Some(&c) = consts.get(v) {
                SelTerm::Return(vec![format!("scoreboard players set {ret} {obj} {c}")])
            } else {
                let rv = reg(cx, *v);
                SelTerm::Return(vec![copy_line(&ret, &obj, &rv)])
            }
        }
        Terminator::Return(None) => SelTerm::Return(Vec::new()),
        Terminator::Unreachable => SelTerm::Unreachable,
    }
}
