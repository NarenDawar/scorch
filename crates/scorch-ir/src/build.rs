use std::collections::HashMap;

use scorch_sema::template::{self, Piece};
use scorch_sema::{Binding, Callee, FuncInfo, LocalId, Sema, Ty};
use scorch_syntax::ast::{self, BinOp as AstBinOp, Expr, ExprKind, Item, Place, Stmt, UnOp};
use scorch_syntax::span::Span;

use crate::ir::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct EdgeId(usize);

struct Edge {
    source: BlockId,
    target: BlockId,
    args: Vec<Option<Value>>,
}

#[derive(Debug, Clone, Copy)]
struct IncompletePhi {
    var: LocalId,
    index: usize,
}

struct BlockData {
    params: Vec<Value>,
    insts: Vec<Inst>,
    term: Option<PendingTerm>,
    preds: Vec<EdgeId>,
    sealed: bool,
    incomplete_phis: Vec<IncompletePhi>,
}

enum PendingTerm {
    Jump(EdgeId),
    Branch {
        cond: Value,
        then: EdgeId,
        els: EdgeId,
    },
    Return(Option<Value>),
    Unreachable,
}

#[derive(Clone, Copy)]
struct LoopCtx {
    continue_to: BlockId,
    break_to: BlockId,
}

struct Builder<'a> {
    sema: &'a Sema,
    ret: Ty,
    blocks: Vec<BlockData>,
    edges: Vec<Edge>,
    value_types: Vec<Ty>,
    current_def: HashMap<(LocalId, BlockId), Value>,
    local_ty: HashMap<LocalId, Ty>,
    current: BlockId,
    loops: Vec<LoopCtx>,
}

pub fn build_module(files: &[ast::File], sema: &Sema) -> Module {
    let funcs = sema
        .funcs
        .iter()
        .map(|info| {
            let Item::Fn(decl) = &files[info.decl.0].items[info.decl.1] else {
                panic!("function decl does not point at a fn");
            };
            build_function(info, decl, sema)
        })
        .collect();
    Module {
        funcs,
        arrays: sema.arrays.clone(),
    }
}

fn build_function(info: &FuncInfo, decl: &ast::FnDecl, sema: &Sema) -> Function {
    let mut builder = Builder::new(sema, info.ret);
    let entry = builder.new_block();
    builder.blocks[entry.0 as usize].sealed = true;
    builder.current = entry;
    for &(local, ty) in &info.params {
        let value = builder.new_value(ty);
        builder.blocks[entry.0 as usize].params.push(value);
        builder.local_ty.insert(local, ty);
        builder.write_var(local, entry, value);
    }
    builder.lower_block(&decl.body);
    builder.finish_fallthrough();
    builder.finalize(info)
}

impl<'a> Builder<'a> {
    fn new(sema: &'a Sema, ret: Ty) -> Self {
        Builder {
            sema,
            ret,
            blocks: Vec::new(),
            edges: Vec::new(),
            value_types: Vec::new(),
            current_def: HashMap::new(),
            local_ty: HashMap::new(),
            current: BlockId(0),
            loops: Vec::new(),
        }
    }

    fn new_value(&mut self, ty: Ty) -> Value {
        let value = Value(self.value_types.len() as u32);
        self.value_types.push(ty);
        value
    }

    fn new_block(&mut self) -> BlockId {
        let block = BlockId(self.blocks.len() as u32);
        self.blocks.push(BlockData {
            params: Vec::new(),
            insts: Vec::new(),
            term: None,
            preds: Vec::new(),
            sealed: false,
            incomplete_phis: Vec::new(),
        });
        block
    }

    fn new_block_with_param(&mut self, ty: Ty) -> (BlockId, Value) {
        let value = self.new_value(ty);
        let block = self.new_block();
        self.blocks[block.0 as usize].params.push(value);
        (block, value)
    }

    fn edge(&mut self, source: BlockId, target: BlockId, explicit: &[(usize, Value)]) -> EdgeId {
        let mut args = vec![None; self.blocks[target.0 as usize].params.len()];
        for &(index, value) in explicit {
            args[index] = Some(value);
        }
        let id = EdgeId(self.edges.len());
        self.edges.push(Edge {
            source,
            target,
            args,
        });
        self.blocks[target.0 as usize].preds.push(id);
        id
    }

    fn emit_term(&mut self, block: BlockId, term: PendingTerm) {
        let slot = &mut self.blocks[block.0 as usize].term;
        assert!(slot.is_none(), "block already has a terminator");
        *slot = Some(term);
    }

    fn jump(&mut self, from: BlockId, to: BlockId) {
        let edge = self.edge(from, to, &[]);
        self.emit_term(from, PendingTerm::Jump(edge));
    }

    fn emit_val(&mut self, kind: InstKind, ty: Ty, span: Span) -> Value {
        let value = self.new_value(ty);
        self.blocks[self.current.0 as usize].insts.push(Inst {
            result: Some(value),
            kind,
            span,
        });
        value
    }

    fn emit_void(&mut self, kind: InstKind, span: Span) {
        self.blocks[self.current.0 as usize].insts.push(Inst {
            result: None,
            kind,
            span,
        });
    }

    fn emit_iconst(&mut self, n: i32, span: Span) -> Value {
        self.emit_val(InstKind::Iconst(n), Ty::Int, span)
    }

    fn emit_binary(&mut self, op: BinOp, a: Value, b: Value, span: Span) -> Value {
        self.emit_val(InstKind::Binary(op, a, b), Ty::Int, span)
    }

    fn emit_cmp(&mut self, op: CmpOp, a: Value, b: Value, span: Span) -> Value {
        self.emit_val(InstKind::Cmp(op, a, b), Ty::Bool, span)
    }

    fn lower_bool_const(&mut self, b: bool, span: Span) -> Value {
        self.emit_val(InstKind::Iconst(i32::from(b)), Ty::Bool, span)
    }

    fn lower_binop(&mut self, op: AstBinOp, lhs: Value, rhs: Value, span: Span) -> Value {
        match op {
            AstBinOp::Add => self.emit_binary(BinOp::Add, lhs, rhs, span),
            AstBinOp::Sub => self.emit_binary(BinOp::Sub, lhs, rhs, span),
            AstBinOp::Mul => self.emit_binary(BinOp::Mul, lhs, rhs, span),
            AstBinOp::Div => self.emit_binary(BinOp::Div, lhs, rhs, span),
            AstBinOp::Rem => self.emit_binary(BinOp::Rem, lhs, rhs, span),
            AstBinOp::Eq => self.emit_cmp(CmpOp::Eq, lhs, rhs, span),
            AstBinOp::Ne => self.emit_cmp(CmpOp::Ne, lhs, rhs, span),
            AstBinOp::Lt => self.emit_cmp(CmpOp::Lt, lhs, rhs, span),
            AstBinOp::Le => self.emit_cmp(CmpOp::Le, lhs, rhs, span),
            AstBinOp::Gt => self.emit_cmp(CmpOp::Gt, lhs, rhs, span),
            AstBinOp::Ge => self.emit_cmp(CmpOp::Ge, lhs, rhs, span),
            AstBinOp::And | AstBinOp::Or => panic!("short-circuit op must be lowered separately"),
        }
    }

    fn lower_value(&mut self, expr: &Expr) -> Value {
        self.lower_expr(expr)
            .unwrap_or_else(|| panic!("expression produced no value"))
    }

    fn lower_expr(&mut self, expr: &Expr) -> Option<Value> {
        match &expr.kind {
            ExprKind::Int(n) => Some(self.emit_iconst(*n as i32, expr.span)),
            ExprKind::Bool(b) => Some(self.lower_bool_const(*b, expr.span)),
            ExprKind::Var(_) => Some(self.lower_var(expr)),
            ExprKind::Unary(UnOp::Neg, inner) => {
                if matches!(inner.kind, ExprKind::Int(2147483648)) {
                    Some(self.emit_iconst(i32::MIN, expr.span))
                } else {
                    let value = self.lower_value(inner);
                    Some(self.emit_val(InstKind::Neg(value), Ty::Int, expr.span))
                }
            }
            ExprKind::Unary(UnOp::Not, inner) => {
                let value = self.lower_value(inner);
                Some(self.emit_val(InstKind::Not(value), Ty::Bool, expr.span))
            }
            ExprKind::Binary(AstBinOp::And, lhs, rhs) => Some(self.lower_and(lhs, rhs)),
            ExprKind::Binary(AstBinOp::Or, lhs, rhs) => Some(self.lower_or(lhs, rhs)),
            ExprKind::Binary(op, lhs, rhs) => {
                let left = self.lower_value(lhs);
                let right = self.lower_value(rhs);
                Some(self.lower_binop(*op, left, right, expr.span))
            }
            ExprKind::Call(_, args) => self.lower_call(expr, args),
            ExprKind::Score { holder, obj } => Some(self.emit_val(
                InstKind::ScoreLoad {
                    holder: holder.value.clone(),
                    obj: obj.value.clone(),
                },
                Ty::Int,
                expr.span,
            )),
            ExprKind::Test(lit) => {
                let parts = self.lower_raw_parts(lit, expr.span);
                Some(self.emit_val(InstKind::RawTest(parts), Ty::Bool, expr.span))
            }
            ExprKind::Index(name, index) => {
                let array = self.sema.array_uses[&name.span];
                let index = self.lower_value(index);
                let elem = self.sema.arrays[array.0 as usize].elem;
                Some(self.emit_val(
                    InstKind::ArrayLoad {
                        array,
                        index,
                        in_bounds: false,
                    },
                    elem,
                    expr.span,
                ))
            }
        }
    }

    fn lower_raw_parts(&mut self, lit: &ast::StrLit, span: Span) -> Vec<RawPart> {
        let bindings = self
            .sema
            .template_uses
            .get(&lit.span)
            .cloned()
            .unwrap_or_default();
        let mut next_binding = 0;
        let mut parts = Vec::new();
        for piece in template::split(&lit.value) {
            match piece {
                Piece::Lit(text) => parts.push(RawPart::Lit(text)),
                Piece::Name(_) => {
                    let value = match bindings[next_binding] {
                        Binding::Local(local) => self.read_var(local, self.current),
                        Binding::Const(n) => self.emit_iconst(n, span),
                    };
                    next_binding += 1;
                    parts.push(RawPart::Val(value));
                }
            }
        }
        parts
    }

    fn lower_var(&mut self, expr: &Expr) -> Value {
        match self.sema.uses[&expr.id] {
            Binding::Local(local) => self.read_var(local, self.current),
            Binding::Const(value) => {
                let ty = self
                    .sema
                    .expr_types
                    .get(&expr.id)
                    .copied()
                    .unwrap_or(Ty::Int);
                if ty == Ty::Bool {
                    self.lower_bool_const(value != 0, expr.span)
                } else {
                    self.emit_iconst(value, expr.span)
                }
            }
        }
    }

    fn lower_call(&mut self, expr: &Expr, args: &[Expr]) -> Option<Value> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.lower_value(arg));
        }
        match self.sema.callees[&expr.id] {
            Callee::Min => Some(self.emit_binary(BinOp::Min, values[0], values[1], expr.span)),
            Callee::Max => Some(self.emit_binary(BinOp::Max, values[0], values[1], expr.span)),
            Callee::Func(func) => {
                let ret = self.sema.funcs[func.0 as usize].ret;
                if ret == Ty::Unit {
                    self.emit_void(InstKind::Call(func, values), expr.span);
                    None
                } else {
                    Some(self.emit_val(InstKind::Call(func, values), ret, expr.span))
                }
            }
        }
    }

    fn lower_and(&mut self, lhs: &Expr, rhs: &Expr) -> Value {
        let left = self.lower_value(lhs);
        let source = self.current;
        let rhs_block = self.new_block();
        let (join, param) = self.new_block_with_param(Ty::Bool);
        let to_rhs = self.edge(source, rhs_block, &[]);
        let to_join = self.edge(source, join, &[(0, left)]);
        self.emit_term(
            source,
            PendingTerm::Branch {
                cond: left,
                then: to_rhs,
                els: to_join,
            },
        );
        self.current = rhs_block;
        let right = self.lower_value(rhs);
        let to_join = self.edge(self.current, join, &[(0, right)]);
        self.emit_term(self.current, PendingTerm::Jump(to_join));
        self.current = join;
        param
    }

    fn lower_or(&mut self, lhs: &Expr, rhs: &Expr) -> Value {
        let left = self.lower_value(lhs);
        let source = self.current;
        let rhs_block = self.new_block();
        let (join, param) = self.new_block_with_param(Ty::Bool);
        let to_join = self.edge(source, join, &[(0, left)]);
        let to_rhs = self.edge(source, rhs_block, &[]);
        self.emit_term(
            source,
            PendingTerm::Branch {
                cond: left,
                then: to_join,
                els: to_rhs,
            },
        );
        self.current = rhs_block;
        let right = self.lower_value(rhs);
        let to_join = self.edge(self.current, join, &[(0, right)]);
        self.emit_term(self.current, PendingTerm::Jump(to_join));
        self.current = join;
        param
    }

    fn lower_block(&mut self, block: &ast::Block) {
        for stmt in &block.stmts {
            self.lower_stmt(stmt);
        }
    }

    fn jump_if_open(&mut self, to: BlockId) {
        if self.blocks[self.current.0 as usize].term.is_none() {
            self.jump(self.current, to);
        }
    }

    fn lower_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Let { name, init, .. } => {
                let value = self.lower_value(init);
                let local = self.sema.decls[&name.span];
                let ty = self.value_types[value.0 as usize];
                self.local_ty.insert(local, ty);
                self.write_var(local, self.current, value);
            }
            Stmt::Assign {
                target,
                op,
                value,
                span,
            } => self.lower_assign(target, *op, value, *span),
            Stmt::Expr { expr, .. } => {
                let _ = self.lower_expr(expr);
            }
            Stmt::If {
                cond, then, els, ..
            } => {
                let condition = self.lower_value(cond);
                let source = self.current;
                let then_block = self.new_block();
                let else_block = self.new_block();
                let join = self.new_block();
                let to_then = self.edge(source, then_block, &[]);
                let to_else = self.edge(source, else_block, &[]);
                self.emit_term(
                    source,
                    PendingTerm::Branch {
                        cond: condition,
                        then: to_then,
                        els: to_else,
                    },
                );
                self.current = then_block;
                self.lower_block(then);
                self.jump_if_open(join);
                self.current = else_block;
                if let Some(else_stmt) = els.as_deref() {
                    self.lower_stmt(else_stmt);
                }
                self.jump_if_open(join);
                self.current = join;
            }
            Stmt::While { cond, body, .. } => {
                let header = self.new_block();
                self.jump(self.current, header);
                self.current = header;
                let condition = self.lower_value(cond);
                let cond_block = self.current;
                let body_block = self.new_block();
                let exit = self.new_block();
                let to_body = self.edge(cond_block, body_block, &[]);
                let to_exit = self.edge(cond_block, exit, &[]);
                self.emit_term(
                    cond_block,
                    PendingTerm::Branch {
                        cond: condition,
                        then: to_body,
                        els: to_exit,
                    },
                );
                self.loops.push(LoopCtx {
                    continue_to: header,
                    break_to: exit,
                });
                self.current = body_block;
                self.lower_block(body);
                self.jump_if_open(header);
                self.loops.pop();
                self.current = exit;
            }
            Stmt::For {
                var,
                from,
                to,
                inclusive,
                body,
                span,
            } => {
                let start = self.lower_value(from);
                let end = self.lower_value(to);
                let local = self.sema.decls[&var.span];
                let source = self.current;
                self.local_ty.insert(local, Ty::Int);
                self.write_var(local, source, start);
                let header = self.new_block();
                self.jump(source, header);
                self.current = header;
                let i_val = self.read_var(local, header);
                let cmp = if *inclusive { CmpOp::Le } else { CmpOp::Lt };
                let condition = self.emit_cmp(cmp, i_val, end, *span);
                let body_block = self.new_block();
                let exit = self.new_block();
                let step = self.new_block();
                let to_body = self.edge(header, body_block, &[]);
                let to_exit = self.edge(header, exit, &[]);
                self.emit_term(
                    header,
                    PendingTerm::Branch {
                        cond: condition,
                        then: to_body,
                        els: to_exit,
                    },
                );
                self.loops.push(LoopCtx {
                    continue_to: step,
                    break_to: exit,
                });
                self.current = body_block;
                self.lower_block(body);
                self.jump_if_open(step);
                self.loops.pop();
                self.current = step;
                let current_i = self.read_var(local, step);
                let one = self.emit_iconst(1, *span);
                let next_i = self.emit_binary(BinOp::Add, current_i, one, *span);
                self.write_var(local, step, next_i);
                self.jump(step, header);
                self.current = exit;
            }
            Stmt::Break { .. } => {
                let ctx = *self.loops.last().expect("break outside loop");
                self.jump(self.current, ctx.break_to);
                self.current = self.new_block();
            }
            Stmt::Continue { .. } => {
                let ctx = *self.loops.last().expect("continue outside loop");
                self.jump(self.current, ctx.continue_to);
                self.current = self.new_block();
            }
            Stmt::Return { value, .. } => {
                let result = value.as_ref().map(|expr| self.lower_value(expr));
                self.emit_term(self.current, PendingTerm::Return(result));
                self.current = self.new_block();
            }
            Stmt::Run { lit, span } => {
                let parts = self.lower_raw_parts(lit, *span);
                self.emit_void(InstKind::RawCmd(parts), *span);
            }
            Stmt::Block { block, .. } => self.lower_block(block),
        }
    }

    fn lower_assign(&mut self, target: &Place, op: Option<AstBinOp>, value: &Expr, span: Span) {
        match target {
            Place::Var(ident) => {
                let local = self.sema.assign_targets[&ident.span];
                let result = match op {
                    None => self.lower_value(value),
                    Some(op) => {
                        let lhs = self.read_var(local, self.current);
                        let rhs = self.lower_value(value);
                        self.lower_binop(op, lhs, rhs, span)
                    }
                };
                self.write_var(local, self.current, result);
            }
            Place::Score { holder, obj } => {
                let holder = holder.value.clone();
                let obj = obj.value.clone();
                match op {
                    None => {
                        let value = self.lower_value(value);
                        self.emit_void(
                            InstKind::ScoreStore {
                                holder,
                                obj,
                                value,
                            },
                            span,
                        );
                    }
                    Some(op) => {
                        let load = self.emit_val(
                            InstKind::ScoreLoad {
                                holder: holder.clone(),
                                obj: obj.clone(),
                            },
                            Ty::Int,
                            span,
                        );
                        let rhs = self.lower_value(value);
                        let result = self.lower_binop(op, load, rhs, span);
                        self.emit_void(InstKind::ScoreStore { holder, obj, value: result }, span);
                    }
                }
            }
            Place::Index { name, index } => {
                let array = self.sema.array_uses[&name.span];
                let elem = self.sema.arrays[array.0 as usize].elem;
                let index = self.lower_value(index);
                match op {
                    None => {
                        let value = self.lower_value(value);
                        self.emit_void(
                            InstKind::ArrayStore {
                                array,
                                index,
                                value,
                                in_bounds: false,
                            },
                            span,
                        );
                    }
                    Some(op) => {
                        let load = self.emit_val(
                            InstKind::ArrayLoad {
                                array,
                                index,
                                in_bounds: false,
                            },
                            elem,
                            span,
                        );
                        let rhs = self.lower_value(value);
                        let result = self.lower_binop(op, load, rhs, span);
                        self.emit_void(
                            InstKind::ArrayStore {
                                array,
                                index,
                                value: result,
                                in_bounds: false,
                            },
                            span,
                        );
                    }
                }
            }
        }
    }

    fn finish_fallthrough(&mut self) {
        if self.blocks[self.current.0 as usize].term.is_some() {
            return;
        }
        let term = if self.ret == Ty::Unit {
            PendingTerm::Return(None)
        } else {
            PendingTerm::Unreachable
        };
        self.emit_term(self.current, term);
    }

    fn write_var(&mut self, var: LocalId, block: BlockId, value: Value) {
        self.current_def.insert((var, block), value);
    }

    fn new_phi(&mut self, block: BlockId, var: LocalId) -> (Value, usize) {
        let index = self.blocks[block.0 as usize].params.len();
        let ty = self.local_ty[&var];
        let value = self.new_value(ty);
        self.blocks[block.0 as usize].params.push(value);
        let preds = self.blocks[block.0 as usize].preds.clone();
        for edge in preds {
            while self.edges[edge.0].args.len() <= index {
                self.edges[edge.0].args.push(None);
            }
        }
        (value, index)
    }

    fn read_var(&mut self, var: LocalId, block: BlockId) -> Value {
        if let Some(&value) = self.current_def.get(&(var, block)) {
            return value;
        }
        self.read_var_recursive(var, block)
    }

    fn read_var_recursive(&mut self, var: LocalId, block: BlockId) -> Value {
        if !self.blocks[block.0 as usize].sealed {
            let (value, index) = self.new_phi(block, var);
            self.current_def.insert((var, block), value);
            self.blocks[block.0 as usize]
                .incomplete_phis
                .push(IncompletePhi { var, index });
            return value;
        }
        let preds = self.blocks[block.0 as usize].preds.clone();
        if preds.is_empty() {
            panic!("use of uninitialized local {var:?} in b{}", block.0);
        }
        if preds.len() == 1 {
            let source = self.edges[preds[0].0].source;
            let value = self.read_var(var, source);
            self.current_def.insert((var, block), value);
            return value;
        }
        let (value, index) = self.new_phi(block, var);
        self.current_def.insert((var, block), value);
        self.add_phi_operands(var, block, index);
        value
    }

    fn add_phi_operands(&mut self, var: LocalId, block: BlockId, index: usize) {
        let preds = self.blocks[block.0 as usize].preds.clone();
        for edge in preds {
            let source = self.edges[edge.0].source;
            let arg = self.read_var(var, source);
            let args = &mut self.edges[edge.0].args;
            if args.len() <= index {
                args.resize(index + 1, None);
            }
            args[index] = Some(arg);
        }
    }

    fn resolve_phis(&mut self) {
        for block in &mut self.blocks {
            block.sealed = true;
        }
        let mut pending = Vec::new();
        for index in 0..self.blocks.len() {
            let phis = std::mem::take(&mut self.blocks[index].incomplete_phis);
            for phi in phis {
                pending.push((BlockId(index as u32), phi));
            }
        }
        for (block, phi) in pending {
            self.add_phi_operands(phi.var, block, phi.index);
        }
    }

    fn remove_unreachable(&mut self) {
        let count = self.blocks.len();
        let mut reachable = vec![false; count];
        let mut stack = vec![0usize];
        reachable[0] = true;
        while let Some(block) = stack.pop() {
            let succs: Vec<usize> = match self.blocks[block].term.as_ref().expect("terminator") {
                PendingTerm::Jump(edge) => vec![self.edges[edge.0].target.0 as usize],
                PendingTerm::Branch { then, els, .. } => vec![
                    self.edges[then.0].target.0 as usize,
                    self.edges[els.0].target.0 as usize,
                ],
                PendingTerm::Return(_) | PendingTerm::Unreachable => Vec::new(),
            };
            for succ in succs {
                if !reachable[succ] {
                    reachable[succ] = true;
                    stack.push(succ);
                }
            }
        }
        if reachable.iter().all(|&r| r) {
            return;
        }
        let map = crate::cfg_utils::dense_map(&reachable);
        let old_blocks = std::mem::take(&mut self.blocks);
        self.blocks = old_blocks
            .into_iter()
            .enumerate()
            .filter_map(|(old, mut block)| {
                if reachable[old] {
                    block.preds.clear();
                    Some(block)
                } else {
                    None
                }
            })
            .collect();
        for edge in &mut self.edges {
            if let Some(new_source) = map[edge.source.0 as usize] {
                edge.source = BlockId(new_source);
            }
            if let Some(new_target) = map[edge.target.0 as usize] {
                edge.target = BlockId(new_target);
            }
        }
        let mut preds = vec![Vec::new(); self.blocks.len()];
        for block in &self.blocks {
            let edges: Vec<EdgeId> = match block.term.as_ref().expect("terminator") {
                PendingTerm::Jump(edge) => vec![*edge],
                PendingTerm::Branch { then, els, .. } => vec![*then, *els],
                PendingTerm::Return(_) | PendingTerm::Unreachable => Vec::new(),
            };
            for edge in edges {
                let target = self.edges[edge.0].target.0 as usize;
                preds[target].push(edge);
            }
        }
        for (index, block) in self.blocks.iter_mut().enumerate() {
            block.preds = std::mem::take(&mut preds[index]);
        }
        let old_defs = std::mem::take(&mut self.current_def);
        for ((var, block), value) in old_defs {
            if let Some(new_block) = map[block.0 as usize] {
                self.current_def.insert((var, BlockId(new_block)), value);
            }
        }
        self.current = BlockId(map[self.current.0 as usize].unwrap_or(0));
    }

    fn replace_value(&mut self, old: Value, new: Value) {
        for block in &mut self.blocks {
            for inst in &mut block.insts {
                match &mut inst.kind {
                    InstKind::Iconst(_) | InstKind::ScoreLoad { .. } => {}
                    InstKind::RawCmd(parts) | InstKind::RawTest(parts) => {
                        for part in parts {
                            if let RawPart::Val(value) = part
                                && *value == old
                            {
                                *value = new;
                            }
                        }
                    }
                    InstKind::Binary(_, a, b) | InstKind::Cmp(_, a, b) => {
                        if *a == old {
                            *a = new;
                        }
                        if *b == old {
                            *b = new;
                        }
                    }
                    InstKind::Neg(value) | InstKind::Not(value) | InstKind::Copy(value) => {
                        if *value == old {
                            *value = new;
                        }
                    }
                    InstKind::Call(_, args) => {
                        for arg in args {
                            if *arg == old {
                                *arg = new;
                            }
                        }
                    }
                    InstKind::ScoreStore { value, .. } => {
                        if *value == old {
                            *value = new;
                        }
                    }
                    InstKind::ArrayLoad { index, .. } => {
                        if *index == old {
                            *index = new;
                        }
                    }
                    InstKind::ArrayStore { index, value, .. } => {
                        if *index == old {
                            *index = new;
                        }
                        if *value == old {
                            *value = new;
                        }
                    }
                }
            }
            if let Some(term) = &mut block.term {
                match term {
                    PendingTerm::Jump(_) | PendingTerm::Return(None) => {}
                    PendingTerm::Branch { cond, .. } => {
                        if *cond == old {
                            *cond = new;
                        }
                    }
                    PendingTerm::Return(Some(value)) => {
                        if *value == old {
                            *value = new;
                        }
                    }
                    PendingTerm::Unreachable => {}
                }
            }
        }
        for edge in &mut self.edges {
            for arg in &mut edge.args {
                if *arg == Some(old) {
                    *arg = Some(new);
                }
            }
        }
    }

    fn remove_trivial_params(&mut self) {
        loop {
            let mut changed = false;
            for block_index in 1..self.blocks.len() {
                let mut index = 0;
                while index < self.blocks[block_index].params.len() {
                    let param = self.blocks[block_index].params[index];
                    let preds = self.blocks[block_index].preds.clone();
                    let mut unique: Option<Value> = None;
                    let mut trivial = true;
                    let mut has_other = false;
                    for edge in &preds {
                        let arg = self.edges[edge.0].args.get(index).copied().flatten();
                        let Some(arg) = arg else {
                            trivial = false;
                            break;
                        };
                        if arg == param {
                            continue;
                        }
                        has_other = true;
                        match unique {
                            None => unique = Some(arg),
                            Some(existing) if existing == arg => {}
                            Some(_) => {
                                trivial = false;
                                break;
                            }
                        }
                    }
                    if trivial && has_other {
                        let replacement = unique.expect("trivial param has a replacement");
                        self.replace_value(param, replacement);
                        self.blocks[block_index].params.remove(index);
                        for edge in &preds {
                            if index < self.edges[edge.0].args.len() {
                                self.edges[edge.0].args.remove(index);
                            }
                        }
                        changed = true;
                    } else {
                        index += 1;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    fn finalize(mut self, info: &FuncInfo) -> Function {
        for index in 0..self.blocks.len() {
            if self.blocks[index].term.is_none() {
                let term = if self.ret == Ty::Unit {
                    PendingTerm::Return(None)
                } else {
                    PendingTerm::Unreachable
                };
                self.blocks[index].term = Some(term);
            }
        }
        self.remove_unreachable();
        self.resolve_phis();
        self.remove_trivial_params();
        let old_blocks = std::mem::take(&mut self.blocks);
        let blocks = old_blocks
            .into_iter()
            .map(|block| {
                let term = self.finish_term(block.term.as_ref().expect("terminator"));
                Block {
                    params: block.params,
                    insts: block.insts,
                    term,
                }
            })
            .collect();
        Function {
            name: info.name.clone(),
            export: info.export,
            tick: info.tick,
            load: info.load,
            ret: info.ret,
            blocks,
            value_types: self.value_types,
        }
    }

    fn finish_term(&self, term: &PendingTerm) -> Terminator {
        match term {
            PendingTerm::Jump(edge) => Terminator::Jump(self.block_call(*edge)),
            PendingTerm::Branch { cond, then, els } => Terminator::Branch {
                cond: *cond,
                then: self.block_call(*then),
                els: self.block_call(*els),
            },
            PendingTerm::Return(value) => Terminator::Return(*value),
            PendingTerm::Unreachable => Terminator::Unreachable,
        }
    }

    fn block_call(&self, edge: EdgeId) -> BlockCall {
        let edge = &self.edges[edge.0];
        let args = edge
            .args
            .iter()
            .map(|arg| arg.expect("unresolved block call argument"))
            .collect();
        BlockCall {
            block: edge.target,
            args,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::print::print_function;
    use crate::verify;
    use scorch_sema::analyze;
    use scorch_syntax::lexer;
    use scorch_syntax::parser;
    use scorch_syntax::span::FileId;

    fn build_src(src: &str) -> Module {
        let id = FileId(0);
        let tokens = lexer::lex(id, src).expect("lex");
        let mut next_id = 0u32;
        let file = parser::parse_file(id, &tokens, &mut next_id).expect("parse");
        let files = vec![file];
        let sema = analyze(&files).expect("sema");
        let module = build_module(&files, &sema);
        assert_eq!(verify::verify(&module), Ok(()));
        module
    }

    fn print_named(src: &str, name: &str) -> String {
        let module = build_src(src);
        let func = module
            .funcs
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no function {name}"));
        print_function(func)
    }

    #[test]
    fn straight_line_arithmetic() {
        let src = r#"
fn f(a: int, b: int) -> int {
    let c = a + b * 2;
    return c - 1;
}
"#;
        insta::assert_snapshot!(print_named(src, "f"));
    }

    #[test]
    fn if_else_join_param() {
        let src = r#"
fn choose(x: int) -> int {
    var y = 0;
    if x > 0 {
        y = x + 1;
    } else {
        y = x - 1;
    }
    return y;
}
"#;
        insta::assert_snapshot!(print_named(src, "choose"));
    }

    #[test]
    fn while_loop() {
        let src = r#"
fn countdown(n: int) -> int {
    var total = 0;
    var i = 0;
    while i < n {
        total += i;
        i += 1;
    }
    return total;
}
"#;
        insta::assert_snapshot!(print_named(src, "countdown"));
    }

    #[test]
    fn while_compound_conditions() {
        let src = r#"
fn both(limit: int, ok: bool) -> int {
    var total = 0;
    var i = 0;
    while i < limit && ok {
        total += i;
        i += 1;
    }
    return total;
}
fn either(a: bool, b: bool) -> int {
    var n = 0;
    while a || b {
        n += 1;
        break;
    }
    return n;
}
"#;
        let module = build_src(src);
        assert!(module.funcs.iter().any(|f| f.name == "both"));
        assert!(module.funcs.iter().any(|f| f.name == "either"));
    }

    #[test]
    fn for_loop_exclusive() {
        let src = r#"
fn sum_to(n: int) -> int {
    var total = 0;
    for i in 0..n {
        total += i;
    }
    return total;
}
"#;
        insta::assert_snapshot!(print_named(src, "sum_to"));
    }

    #[test]
    fn for_loop_inclusive() {
        let src = r#"
fn sum_to_inclusive(n: int) -> int {
    var total = 0;
    for i in 0..=n {
        total += i;
    }
    return total;
}
"#;
        insta::assert_snapshot!(print_named(src, "sum_to_inclusive"));
    }

    #[test]
    fn break_and_continue() {
        let src = r#"
fn break_continue(n: int) -> int {
    var i = 0;
    while i < n {
        i += 1;
        if i == 2 {
            continue;
        }
        if i == 5 {
            break;
        }
    }
    return i;
}
"#;
        insta::assert_snapshot!(print_named(src, "break_continue"));
    }

    #[test]
    fn short_circuit_and() {
        let src = r#"
fn both(a: bool, b: bool) -> bool {
    return a && b;
}
"#;
        insta::assert_snapshot!(print_named(src, "both"));
    }

    #[test]
    fn short_circuit_or() {
        let src = r#"
fn either(a: bool, b: bool) -> bool {
    return a || b;
}
"#;
        insta::assert_snapshot!(print_named(src, "either"));
    }

    #[test]
    fn score_compound_assignment() {
        let src = r##"
fn bump() {
    score("#r", "obj") += 3;
    score("#r", "obj") *= 2;
}
"##;
        insta::assert_snapshot!(print_named(src, "bump"));
    }

    #[test]
    fn call_with_args() {
        let src = r#"
fn add(a: int, b: int) -> int {
    return a + b;
}
fn caller(x: int) -> int {
    return add(x, 3) + add(4, x);
}
"#;
        insta::assert_snapshot!(print_named(src, "caller"));
    }

    #[test]
    fn bool_literals() {
        let src = r#"
fn f(a: bool) -> bool {
    let t = true;
    if a {
        return t;
    }
    return false;
}
"#;
        let printed = print_named(src, "f");
        assert!(printed.contains("iconst 1"), "{printed}");
        assert!(printed.contains("iconst 0"), "{printed}");
        assert!(!printed.contains("eq "), "{printed}");
        assert!(!printed.contains("ne "), "{printed}");
        insta::assert_snapshot!(printed);
    }

    #[test]
    fn statements_after_return() {
        let src = r#"
fn dead_after_return() -> int {
    return 1;
    let x = 2;
    return x;
}
"#;
        insta::assert_snapshot!(print_named(src, "dead_after_return"));
    }

    #[test]
    fn for_inclusive_max_compiles() {
        let src = r#"
fn max_loop() -> int {
    var n = 0;
    for i in 0..=2147483647 {
        n += 1;
    }
    return n;
}
"#;
        let module = build_src(src);
        assert!(module.funcs.iter().any(|f| f.name == "max_loop"));
    }

    #[test]
    fn misc_lowering_compiles() {
        let src = r##"
const YES: bool = true;
const LIMIT: int = 7;

fn g() {}

fn misc(a: int, b: bool) -> int {
    run "say hi";
    g();
    let t = test("entity @a");
    let n = min(a, LIMIT);
    let m = max(n, 3);
    let x = -2147483648;
    let ok = YES && b && t;
    if ok {
        return x + m;
    } else {
        return -m;
    }
}
"##;
        let module = build_src(src);
        assert!(module.funcs.iter().any(|f| f.name == "misc"));
    }
}
