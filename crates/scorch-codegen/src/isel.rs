use std::collections::{BTreeMap, BTreeSet};

use scorch_ir::callgraph::is_recursive_call;
use scorch_ir::ir::{
    BinOp, BlockCall, BlockId, CmpOp, Function, Inst, InstKind, Terminator, Value,
};
use scorch_sema::{ArrayId, ArrayInfo, FuncId};
use scorch_syntax::span::{SourceMap, Span};

use crate::fuse::Fusion;
use crate::liveness::Liveness;
use crate::lower::{emit_parallel_copy, emit_restore, emit_save};
use crate::macroize::marked_element;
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
    pub fusion: &'a Fusion,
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

struct ElementText {
    holder: String,
    /// `execute if ... run ` before a command that writes the element, or empty.
    guard: String,
}

/// `None` for a constant index out of range.
fn element(
    cx: &Ctx,
    consts: &BTreeMap<Value, i32>,
    array: ArrayId,
    index: Value,
    in_bounds: bool,
) -> Option<ElementText> {
    let info = &cx.arrays[array.0 as usize];
    if let Some(&c) = consts.get(&index) {
        return (c >= 0 && (c as u32) < info.len).then(|| ElementText {
            holder: Names::element(&info.name, c),
            guard: String::new(),
        });
    }
    let index = reg(cx, index);
    let guard = if in_bounds {
        String::new()
    } else {
        format!(
            "execute if score {index} {} matches 0..{} run ",
            cx.obj,
            info.len - 1
        )
    };
    Some(ElementText {
        holder: marked_element(&info.name, &index),
        guard,
    })
}

/// The holder to read `v` from: its register, or the array element for a fused load.
fn operand(cx: &Ctx, consts: &BTreeMap<Value, i32>, v: Value) -> String {
    match cx.fusion.load(v) {
        Some(e) => {
            element(cx, consts, e.array, e.index, e.proven)
                .expect("fused loads are never out of range by a constant")
                .holder
        }
        None => reg(cx, v),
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

/// The command for `<dest> op= b`, or `None` when it changes nothing.
fn update_line(
    cx: &mut Ctx,
    consts: &BTreeMap<Value, i32>,
    op: BinOp,
    dest: &str,
    b: Value,
) -> Option<String> {
    let obj = cx.obj.clone();
    let source = match consts.get(&b) {
        Some(0) if matches!(op, BinOp::Add | BinOp::Sub) => return None,
        Some(&c) if matches!(op, BinOp::Add | BinOp::Sub) && c != i32::MIN => {
            let verb = if (op == BinOp::Add) == (c > 0) {
                "add"
            } else {
                "remove"
            };
            return Some(format!("scoreboard players {verb} {dest} {obj} {}", c.abs()));
        }
        Some(&c) => {
            cx.consts.insert(c);
            Names::const_holder(c)
        }
        None => operand(cx, consts, b),
    };
    Some(format!(
        "scoreboard players operation {dest} {obj} {} {source} {obj}",
        bin_op(op)
    ))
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
            if let Some(e) = cx.fusion.in_place(d) {
                let elem = element(cx, consts, e.array, e.index, e.proven)
                    .expect("in-place updates are never out of range by a constant");
                if let Some(line) = update_line(cx, consts, *op, &elem.holder, *bv) {
                    out.push(format!("{}{line}", elem.guard));
                }
                return;
            }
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
            out.extend(update_line(cx, consts, *op, &rd, b));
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
                let ra = operand(cx, consts, *a);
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
                let rv = operand(cx, consts, *value);
                out.push(format!(
                    "scoreboard players operation {holder} {target} = {rv} {obj}"
                ));
            }
        }
        InstKind::ArrayLoad {
            array,
            index,
            in_bounds,
        } => {
            let Some(d) = inst.result else {
                return;
            };
            if reg_opt(cx, d).is_none() {
                return;
            }
            let rd = reg(cx, d);
            match element(cx, consts, *array, *index, *in_bounds) {
                Some(elem) => out.push(copy_line(&rd, &obj, &elem.holder)),
                None => out.push(format!("scoreboard players set {rd} {obj} 0")),
            }
        }
        InstKind::ArrayStore {
            array,
            index,
            value,
            in_bounds,
        } => {
            if cx.fusion.in_place(*value).is_some() {
                return;
            }
            let Some(elem) = element(cx, consts, *array, *index, *in_bounds) else {
                return;
            };
            let line = if let Some(&c) = consts.get(value) {
                format!("scoreboard players set {} {obj} {c}", elem.holder)
            } else {
                copy_line(&elem.holder, &obj, &operand(cx, consts, *value))
            };
            out.push(format!("{}{line}", elem.guard));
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
            let ra = operand(cx, consts, a);
            let holder = Names::const_holder(c);
            cx.consts.insert(c);
            let sym = match op {
                CmpOp::Lt => "<",
                CmpOp::Gt => ">",
                _ => unreachable!(),
            };
            return format!("if score {ra} {obj} {sym} {holder} {obj}");
        }
        let ra = operand(cx, consts, a);
        return match op {
            CmpOp::Lt => format!("if score {ra} {obj} matches ..{}", c - 1),
            CmpOp::Le => format!("if score {ra} {obj} matches ..{c}"),
            CmpOp::Gt => format!("if score {ra} {obj} matches {}..", c + 1),
            CmpOp::Ge => format!("if score {ra} {obj} matches {c}.."),
            CmpOp::Eq => format!("if score {ra} {obj} matches {c}"),
            CmpOp::Ne => format!("unless score {ra} {obj} matches {c}"),
        };
    }
    let ra = operand(cx, consts, a);
    let rb = operand(cx, consts, b);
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
                let ra = operand(cx, consts, *a);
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
    let rv = operand(cx, consts, v);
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
