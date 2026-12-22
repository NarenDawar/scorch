use std::collections::HashMap;

use scorch_syntax::ast::{
    self, ArrayDecl, BinOp, Block, ConstDecl, Expr, ExprKind, FnDecl, Ident, Place, Stmt,
    TypeName, UnOp,
};
use scorch_syntax::diag::Diagnostic;
use scorch_syntax::span::Span;

use crate::arith::{self, ArithOp};
use crate::template::{self, Piece};
use crate::{ArrayId, ArrayInfo, Binding, Callee, FuncId, FuncInfo, LocalId, Sema, Ty};

fn ty_from(t: TypeName) -> Ty {
    match t {
        TypeName::Int => Ty::Int,
        TypeName::Bool => Ty::Bool,
    }
}

fn ty_str(t: Ty) -> &'static str {
    match t {
        Ty::Int => "int",
        Ty::Bool => "bool",
        Ty::Unit => "unit",
    }
}

fn valid_export_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn reserved_export_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('f') else {
        return false;
    };
    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
}

fn valid_score_holder(holder: &str) -> bool {
    !holder.is_empty() && !holder.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn valid_score_objective(obj: &str) -> bool {
    !obj.is_empty()
        && obj
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'))
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn did_you_mean<'b>(name: &str, candidates: impl Iterator<Item = &'b str>) -> Option<String> {
    if name.chars().count() < 3 {
        return None;
    }
    let mut best: Option<(usize, &str)> = None;
    for cand in candidates {
        let dist = levenshtein(name, cand);
        if dist > 2 {
            continue;
        }
        let replace = match best {
            None => true,
            Some((best_dist, best_name)) => {
                dist < best_dist || (dist == best_dist && cand < best_name)
            }
        };
        if replace {
            best = Some((dist, cand));
        }
    }
    best.map(|(_, cand)| format!("did you mean `{cand}`?"))
}

fn block_has_break(block: &Block) -> bool {
    block.stmts.iter().any(stmt_has_break)
}

fn stmt_has_break(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Break { .. } => true,
        Stmt::If { then, els, .. } => {
            block_has_break(then) || els.as_ref().is_some_and(|e| stmt_has_break(e))
        }
        Stmt::Block { block, .. } => block_has_break(block),
        Stmt::While { .. } | Stmt::For { .. } => false,
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConstState {
    Unvisited,
    Visiting,
    Done,
    Failed,
}

struct ConstEntry<'a> {
    decl: &'a ConstDecl,
    ty: Ty,
    value: i32,
    state: ConstState,
    exposed: bool,
}

#[derive(Debug, Clone, Copy)]
enum TopKind {
    Func,
    Const,
    Array,
}

#[derive(Debug, Clone, Copy)]
struct TopEntry {
    kind: TopKind,
    span: Span,
}

#[derive(Debug, Clone, Copy)]
struct Local {
    id: LocalId,
    ty: Ty,
    mutable: bool,
}

#[derive(Debug, Clone, Copy)]
struct CVal {
    ty: Ty,
    val: i32,
}

struct Checker<'a> {
    sema: Sema,
    diags: Vec<Diagnostic>,
    top: HashMap<String, TopEntry>,
    fn_decls: Vec<&'a FnDecl>,
    consts: Vec<ConstEntry<'a>>,
    const_by_name: HashMap<String, usize>,
    array_decls: Vec<&'a ArrayDecl>,
    array_bad: Vec<bool>,
    array_by_name: HashMap<String, ArrayId>,
    scopes: Vec<Vec<(String, Local)>>,
    next_local: u32,
    loop_depth: u32,
    cur_ret: Ty,
}

impl<'a> Checker<'a> {
    fn new() -> Self {
        Self {
            sema: Sema::default(),
            diags: Vec::new(),
            top: HashMap::new(),
            fn_decls: Vec::new(),
            consts: Vec::new(),
            const_by_name: HashMap::new(),
            array_decls: Vec::new(),
            array_bad: Vec::new(),
            array_by_name: HashMap::new(),
            scopes: Vec::new(),
            next_local: 0,
            loop_depth: 0,
            cur_ret: Ty::Unit,
        }
    }

    fn err(&mut self, code: &'static str, message: impl Into<String>, primary: Span) {
        self.diags.push(Diagnostic::new(code, message, primary));
    }

    fn suggest_name(&self, name: &str) -> Option<String> {
        let locals = self.scopes.iter().flatten().map(|(n, _)| n.as_str());
        let consts = self.const_by_name.keys().map(|n| n.as_str());
        let arrays = self.array_by_name.keys().map(|n| n.as_str());
        did_you_mean(name, locals.chain(consts).chain(arrays))
    }

    fn suggest_function(&self, name: &str) -> Option<String> {
        let funcs = self.sema.func_by_name.keys().map(|n| n.as_str());
        did_you_mean(name, funcs.chain(["min", "max"]))
    }

    fn err_unknown_name(&mut self, name: &str, span: Span) {
        let mut diag = Diagnostic::new("E0201", format!("unknown name `{name}`"), span);
        if let Some(help) = self.suggest_name(name) {
            diag = diag.with_help(help);
        }
        self.diags.push(diag);
    }

    fn err_unknown_function(&mut self, name: &str, span: Span) {
        let mut diag = Diagnostic::new("E0221", format!("unknown function `{name}`"), span);
        if let Some(help) = self.suggest_function(name) {
            diag = diag.with_help(help);
        }
        self.diags.push(diag);
    }

    fn err_duplicate(&mut self, new_span: Span, prev_span: Span, name: &str) {
        self.diags.push(
            Diagnostic::new(
                "E0202",
                format!("duplicate top-level name `{name}`"),
                new_span,
            )
            .with_label(prev_span, format!("`{name}` first defined here"))
            .with_label(new_span, format!("`{name}` defined again here")),
        );
    }

    fn err_reserved(&mut self, span: Span, name: &str) {
        self.diags.push(Diagnostic::new(
            "E0202",
            format!("`{name}` is a builtin name and cannot be declared"),
            span,
        ));
    }

    fn err_array_needs_index(&mut self, name: &str, span: Span) {
        self.diags.push(
            Diagnostic::new("E0225", format!("array `{name}` needs an index"), span)
                .with_help(format!("write `{name}[i]`")),
        );
    }

    fn check_score_literals(&mut self, holder: &ast::StrLit, obj: &ast::StrLit) {
        if !valid_score_holder(&holder.value) {
            self.err("E0216", "invalid score holder/objective", holder.span);
        }
        if !valid_score_objective(&obj.value) {
            self.err("E0216", "invalid score holder/objective", obj.span);
        }
    }

    fn check_template(&mut self, lit: &ast::StrLit) {
        let mut bindings = Vec::new();
        for piece in template::split(&lit.value) {
            if let Piece::Name(name) = piece {
                if let Some(local) = self.lookup_local(&name) {
                    if local.ty != Ty::Int {
                        self.diags.push(
                            Diagnostic::new(
                                "E0217",
                                format!("interpolated name `{name}` is not an int"),
                                lit.span,
                            )
                            .with_help("only int values can be interpolated"),
                        );
                    }
                    bindings.push(Binding::Local(local.id));
                } else if let Some(&idx) = self.const_by_name.get(&name) {
                    let cty = self.consts[idx].ty;
                    let cval = self.consts[idx].value;
                    if cty != Ty::Int {
                        self.diags.push(
                            Diagnostic::new(
                                "E0217",
                                format!("interpolated name `{name}` is not an int"),
                                lit.span,
                            )
                            .with_help("only int values can be interpolated"),
                        );
                    }
                    bindings.push(Binding::Const(cval));
                } else if self.array_by_name.contains_key(&name) {
                    self.err_array_needs_index(&name, lit.span);
                } else {
                    self.err_unknown_name(&name, lit.span);
                }
            }
        }
        self.sema.template_uses.insert(lit.span, bindings);
    }

    fn collect(&mut self, files: &'a [ast::File]) {
        for (file_idx, file) in files.iter().enumerate() {
            for (item_idx, item) in file.items.iter().enumerate() {
                match item {
                    ast::Item::Fn(f) => {
                        let fid = FuncId(self.fn_decls.len() as u32);
                        self.fn_decls.push(f);

                        let mut tick = false;
                        let mut load = false;
                        for attr in &f.attrs {
                            match attr.name.as_str() {
                                "tick" => tick = true,
                                "load" => load = true,
                                _ => self.err(
                                    "E0215",
                                    format!("unknown attribute `{}`", attr.name),
                                    attr.span,
                                ),
                            }
                        }

                        if f.export && !valid_export_name(&f.name.name) {
                            self.err(
                                "E0212",
                                format!("invalid export function name `{}`", f.name.name),
                                f.name.span,
                            );
                        }
                        if f.export && reserved_export_name(&f.name.name) {
                            self.err(
                                "E0212",
                                format!(
                                    "export function name `{}` is reserved (matches f<number>)",
                                    f.name.name
                                ),
                                f.name.span,
                            );
                        }
                        if (tick || load) && !f.params.is_empty() {
                            self.diags.push(
                                Diagnostic::new(
                                    "E0209",
                                    format!(
                                        "tick/load function `{}` cannot take parameters",
                                        f.name.name
                                    ),
                                    f.name.span,
                                )
                                .with_note(
                                    "tick/load functions are called by the game with no arguments",
                                ),
                            );
                        }
                        if (tick || load) && f.ret.is_some() {
                            self.err(
                                "E0210",
                                format!(
                                    "tick/load function `{}` cannot have a return type",
                                    f.name.name
                                ),
                                f.name.span,
                            );
                        }

                        if f.name.name == "min" || f.name.name == "max" {
                            self.err_reserved(f.name.span, &f.name.name);
                        } else if let Some(prev) = self.top.get(&f.name.name) {
                            let prev_span = prev.span;
                            self.err_duplicate(f.name.span, prev_span, &f.name.name);
                        } else {
                            self.top.insert(
                                f.name.name.clone(),
                                TopEntry {
                                    kind: TopKind::Func,
                                    span: f.name.span,
                                },
                            );
                            self.sema.func_by_name.insert(f.name.name.clone(), fid);
                        }

                        let mut params = Vec::new();
                        let mut seen_params: HashMap<String, Span> = HashMap::new();
                        for (pi, (ident, tyname)) in f.params.iter().enumerate() {
                            if let Some(prev_span) = seen_params.get(&ident.name).copied() {
                                self.diags.push(
                                    Diagnostic::new(
                                        "E0202",
                                        format!("duplicate parameter `{}`", ident.name),
                                        ident.span,
                                    )
                                    .with_label(
                                        prev_span,
                                        format!("`{}` first defined here", ident.name),
                                    )
                                    .with_label(
                                        ident.span,
                                        format!("`{}` defined again here", ident.name),
                                    ),
                                );
                            } else {
                                seen_params.insert(ident.name.clone(), ident.span);
                            }
                            let lid = LocalId(pi as u32);
                            let ty = ty_from(*tyname);
                            params.push((lid, ty));
                            self.sema.decls.insert(ident.span, lid);
                        }
                        let ret = f.ret.map(ty_from).unwrap_or(Ty::Unit);
                        self.sema.funcs.push(FuncInfo {
                            name: f.name.name.clone(),
                            export: f.export,
                            tick,
                            load,
                            params,
                            ret,
                            decl: (file_idx, item_idx),
                        });
                    }
                    ast::Item::Const(c) => {
                        let idx = self.consts.len();
                        self.consts.push(ConstEntry {
                            decl: c,
                            ty: ty_from(c.ty),
                            value: 0,
                            state: ConstState::Unvisited,
                            exposed: false,
                        });

                        if c.name.name == "min" || c.name.name == "max" {
                            self.err_reserved(c.name.span, &c.name.name);
                        } else if let Some(prev) = self.top.get(&c.name.name) {
                            let prev_span = prev.span;
                            self.err_duplicate(c.name.span, prev_span, &c.name.name);
                        } else {
                            self.top.insert(
                                c.name.name.clone(),
                                TopEntry {
                                    kind: TopKind::Const,
                                    span: c.name.span,
                                },
                            );
                            self.const_by_name.insert(c.name.name.clone(), idx);
                            self.consts[idx].exposed = true;
                        }
                    }
                    ast::Item::Array(a) => {
                        if a.name.name == "min" || a.name.name == "max" {
                            self.err_reserved(a.name.span, &a.name.name);
                        } else if let Some(prev) = self.top.get(&a.name.name) {
                            let prev_span = prev.span;
                            let name = a.name.name.clone();
                            self.err_duplicate(a.name.span, prev_span, &name);
                        } else {
                            let id = ArrayId(self.sema.arrays.len() as u32);
                            self.top.insert(
                                a.name.name.clone(),
                                TopEntry {
                                    kind: TopKind::Array,
                                    span: a.name.span,
                                },
                            );
                            self.array_by_name.insert(a.name.name.clone(), id);
                            self.array_decls.push(a);
                            self.array_bad.push(false);
                            self.sema.arrays.push(ArrayInfo {
                                name: a.name.name.clone(),
                                elem: ty_from(a.elem),
                                len: 1,
                            });
                        }
                    }
                }
            }
        }
    }

    fn eval_all_consts(&mut self) {
        for idx in 0..self.consts.len() {
            if self.consts[idx].state == ConstState::Unvisited {
                let _ = self.eval_const_entry(idx);
            }
        }
    }

    fn eval_all_arrays(&mut self) {
        let mut total: u64 = 0;
        let mut limit_reported = false;
        for idx in 0..self.array_decls.len() {
            let decl = self.array_decls[idx];
            let name = decl.name.name.clone();
            let size = self.eval_const(&decl.size);
            let mut len: u32 = 1;
            let mut bad = false;
            match size {
                Some(cv) if cv.ty == Ty::Int => {
                    if cv.val < 1 {
                        self.diags.push(
                            Diagnostic::new(
                                "E0224",
                                format!("array `{name}` must have at least 1 element"),
                                decl.name.span,
                            ),
                        );
                        bad = true;
                    } else {
                        len = cv.val as u32;
                    }
                }
                Some(cv) => {
                    self.err(
                        "E0218",
                        format!(
                            "array `{name}` size must be int, found {}",
                            ty_str(cv.ty)
                        ),
                        decl.size.span,
                    );
                    bad = true;
                }
                None => {
                    bad = true;
                }
            }
            if !bad {
                total += u64::from(len);
                if !limit_reported && total > 16384 {
                    self.err(
                        "E0224",
                        format!("arrays hold {total} elements in total; the limit is 16384"),
                        decl.name.span,
                    );
                    limit_reported = true;
                    bad = true;
                }
            }
            self.sema.arrays[idx].len = if bad { 1 } else { len };
            self.array_bad[idx] = bad;
        }
    }

    fn eval_const_entry(&mut self, idx: usize) -> Option<(Ty, i32)> {
        match self.consts[idx].state {
            ConstState::Done => {
                let c = &self.consts[idx];
                return Some((c.ty, c.value));
            }
            ConstState::Failed => return None,
            ConstState::Visiting => return None,
            ConstState::Unvisited => {}
        }

        let decl = self.consts[idx].decl;
        let name = decl.name.name.clone();
        let declared = self.consts[idx].ty;
        let expr = &decl.value;
        self.consts[idx].state = ConstState::Visiting;
        let result = self.eval_const(expr);
        match result {
            Some(cv) if cv.ty == declared => {
                self.consts[idx].value = cv.val;
                self.consts[idx].state = ConstState::Done;
                if self.consts[idx].exposed {
                    self.sema.consts.insert(name, cv.val);
                }
                Some((cv.ty, cv.val))
            }
            Some(cv) => {
                self.err(
                    "E0218",
                    format!(
                        "constant `{name}` declared as {} but value has type {}",
                        ty_str(declared),
                        ty_str(cv.ty)
                    ),
                    expr.span,
                );
                self.consts[idx].state = ConstState::Failed;
                None
            }
            None => {
                self.consts[idx].state = ConstState::Failed;
                None
            }
        }
    }

    fn eval_const(&mut self, expr: &'a Expr) -> Option<CVal> {
        let out = match &expr.kind {
            ExprKind::Int(v) => {
                if *v <= i32::MAX as u64 {
                    Some(CVal {
                        ty: Ty::Int,
                        val: *v as i32,
                    })
                } else {
                    self.err(
                        "E0208",
                        format!("integer literal `{v}` is out of range"),
                        expr.span,
                    );
                    None
                }
            }
            ExprKind::Bool(b) => Some(CVal {
                ty: Ty::Bool,
                val: if *b { 1 } else { 0 },
            }),
            ExprKind::Var(ident) => self.eval_const_var(expr, ident),
            ExprKind::Unary(op, operand) => match op {
                UnOp::Neg => {
                    if let ExprKind::Int(v) = &operand.kind {
                        self.sema.expr_types.insert(operand.id, Ty::Int);
                        if *v == 2147483648 {
                            Some(CVal {
                                ty: Ty::Int,
                                val: i32::MIN,
                            })
                        } else if *v <= i32::MAX as u64 {
                            Some(CVal {
                                ty: Ty::Int,
                                val: (*v as i32).wrapping_neg(),
                            })
                        } else {
                            self.err(
                                "E0208",
                                format!("integer literal `{v}` is out of range"),
                                operand.span,
                            );
                            None
                        }
                    } else {
                        let inner = self.eval_const(operand)?;
                        if inner.ty != Ty::Int {
                            self.err(
                                "E0220",
                                format!(
                                    "unary `-` requires int, found {}",
                                    ty_str(inner.ty)
                                ),
                                operand.span,
                            );
                            None
                        } else {
                            Some(CVal {
                                ty: Ty::Int,
                                val: inner.val.wrapping_neg(),
                            })
                        }
                    }
                }
                UnOp::Not => {
                    let inner = self.eval_const(operand)?;
                    if inner.ty != Ty::Bool {
                        self.err(
                            "E0220",
                            format!("unary `!` requires bool, found {}", ty_str(inner.ty)),
                            operand.span,
                        );
                        None
                    } else {
                        Some(CVal {
                            ty: Ty::Bool,
                            val: if inner.val == 0 { 1 } else { 0 },
                        })
                    }
                }
            },
            ExprKind::Binary(op, l, r) => {
                let lv = self.eval_const(l);
                let rv = self.eval_const(r);
                match (lv, rv) {
                    (Some(lv), Some(rv)) => self.eval_binary(*op, lv, rv, l.span, r.span),
                    _ => None,
                }
            }
            ExprKind::Call(_, _) => {
                self.err(
                    "E0213",
                    "function call is not a constant expression",
                    expr.span,
                );
                None
            }
            ExprKind::Score { .. } => {
                self.err(
                    "E0213",
                    "`score` read is not a constant expression",
                    expr.span,
                );
                None
            }
            ExprKind::Test(_) => {
                self.err(
                    "E0213",
                    "`test` is not a constant expression",
                    expr.span,
                );
                None
            }
            ExprKind::Index(_, _) => {
                self.err(
                    "E0213",
                    "array access is not a constant expression",
                    expr.span,
                );
                None
            }
        };
        if let Some(cv) = out {
            self.sema.expr_types.insert(expr.id, cv.ty);
        }
        out
    }

    fn eval_const_var(&mut self, expr: &'a Expr, ident: &'a Ident) -> Option<CVal> {
        let name = ident.name.clone();
        if let Some(&idx) = self.const_by_name.get(&name) {
            if self.consts[idx].state == ConstState::Visiting {
                self.err(
                    "E0213",
                    format!("cycle while evaluating constant `{name}`"),
                    ident.span,
                );
                return None;
            }
            match self.eval_const_entry(idx) {
                Some((ty, val)) => {
                    self.sema.uses.insert(expr.id, Binding::Const(val));
                    Some(CVal { ty, val })
                }
                None => None,
            }
        } else if let Some(top) = self.top.get(&name) {
            match top.kind {
                TopKind::Func => {
                    self.err(
                        "E0213",
                        format!("`{name}` is not a constant expression"),
                        ident.span,
                    );
                }
                TopKind::Const => self.err_unknown_name(&name, ident.span),
                TopKind::Array => self.err_array_needs_index(&name, ident.span),
            }
            None
        } else {
            self.err_unknown_name(&name, ident.span);
            None
        }
    }

    fn eval_binary(
        &mut self,
        op: BinOp,
        lv: CVal,
        rv: CVal,
        l_span: Span,
        r_span: Span,
    ) -> Option<CVal> {
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                let mut ok = true;
                if lv.ty != Ty::Int {
                    self.err(
                        "E0220",
                        format!("arithmetic requires int operands, found {}", ty_str(lv.ty)),
                        l_span,
                    );
                    ok = false;
                }
                if rv.ty != Ty::Int {
                    self.err(
                        "E0220",
                        format!("arithmetic requires int operands, found {}", ty_str(rv.ty)),
                        r_span,
                    );
                    ok = false;
                }
                if !ok {
                    return None;
                }
                let val = match op {
                    BinOp::Add => arith::apply(ArithOp::Add, lv.val, rv.val),
                    BinOp::Sub => arith::apply(ArithOp::Sub, lv.val, rv.val),
                    BinOp::Mul => arith::apply(ArithOp::Mul, lv.val, rv.val),
                    BinOp::Div => arith::apply(ArithOp::Div, lv.val, rv.val),
                    BinOp::Rem => arith::apply(ArithOp::Rem, lv.val, rv.val),
                    _ => unreachable!(),
                };
                Some(CVal {
                    ty: Ty::Int,
                    val,
                })
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let mut ok = true;
                if lv.ty != Ty::Int {
                    self.err(
                        "E0220",
                        format!("comparison requires int operands, found {}", ty_str(lv.ty)),
                        l_span,
                    );
                    ok = false;
                }
                if rv.ty != Ty::Int {
                    self.err(
                        "E0220",
                        format!("comparison requires int operands, found {}", ty_str(rv.ty)),
                        r_span,
                    );
                    ok = false;
                }
                if !ok {
                    return None;
                }
                let b = match op {
                    BinOp::Lt => lv.val < rv.val,
                    BinOp::Le => lv.val <= rv.val,
                    BinOp::Gt => lv.val > rv.val,
                    BinOp::Ge => lv.val >= rv.val,
                    _ => unreachable!(),
                };
                Some(CVal {
                    ty: Ty::Bool,
                    val: if b { 1 } else { 0 },
                })
            }
            BinOp::Eq | BinOp::Ne => {
                if lv.ty != rv.ty || lv.ty == Ty::Unit {
                    self.err(
                        "E0220",
                        format!(
                            "cannot compare {} with {}",
                            ty_str(lv.ty),
                            ty_str(rv.ty)
                        ),
                        r_span,
                    );
                    return None;
                }
                let b = match op {
                    BinOp::Eq => lv.val == rv.val,
                    BinOp::Ne => lv.val != rv.val,
                    _ => unreachable!(),
                };
                Some(CVal {
                    ty: Ty::Bool,
                    val: if b { 1 } else { 0 },
                })
            }
            BinOp::And | BinOp::Or => {
                let mut ok = true;
                if lv.ty != Ty::Bool {
                    self.err(
                        "E0220",
                        format!("logical operator requires bool, found {}", ty_str(lv.ty)),
                        l_span,
                    );
                    ok = false;
                }
                if rv.ty != Ty::Bool {
                    self.err(
                        "E0220",
                        format!("logical operator requires bool, found {}", ty_str(rv.ty)),
                        r_span,
                    );
                    ok = false;
                }
                if !ok {
                    return None;
                }
                let b = match op {
                    BinOp::And => lv.val != 0 && rv.val != 0,
                    BinOp::Or => lv.val != 0 || rv.val != 0,
                    _ => unreachable!(),
                };
                Some(CVal {
                    ty: Ty::Bool,
                    val: if b { 1 } else { 0 },
                })
            }
        }
    }

    fn check_all_funcs(&mut self) {
        for fid in 0..self.fn_decls.len() {
            self.check_fn(fid);
        }
    }

    fn check_fn(&mut self, fid: usize) {
        let f: &'a FnDecl = self.fn_decls[fid];
        let params_info = self.sema.funcs[fid].params.clone();
        let ret = self.sema.funcs[fid].ret;
        self.cur_ret = ret;
        self.loop_depth = 0;
        self.next_local = params_info.len() as u32;
        self.scopes.clear();
        let mut scope = Vec::new();
        for ((ident, _), (lid, ty)) in f.params.iter().zip(params_info.iter()) {
            scope.push((
                ident.name.clone(),
                Local {
                    id: *lid,
                    ty: *ty,
                    mutable: false,
                },
            ));
        }
        self.scopes.push(scope);
        let diverges = self.check_block(&f.body);
        if ret != Ty::Unit && !diverges {
            self.err(
                "E0206",
                format!(
                    "function `{}` can fall off the end without returning a value",
                    f.name.name
                ),
                f.name.span,
            );
        }
        self.scopes.clear();
    }

    fn check_block(&mut self, block: &'a Block) -> bool {
        self.scopes.push(Vec::new());
        let mut diverges = false;
        for stmt in &block.stmts {
            if self.check_stmt(stmt) {
                diverges = true;
            }
        }
        self.scopes.pop();
        diverges
    }

    fn lookup_local(&self, name: &str) -> Option<Local> {
        for scope in self.scopes.iter().rev() {
            for (n, local) in scope.iter().rev() {
                if n == name {
                    return Some(*local);
                }
            }
        }
        None
    }

    fn resolve_index_base(&mut self, ident: &Ident) -> Option<ArrayId> {
        let name = ident.name.clone();
        if self.lookup_local(&name).is_some() {
            self.err("E0225", format!("`{name}` is not an array"), ident.span);
            return None;
        }
        if let Some(&id) = self.array_by_name.get(&name) {
            self.sema.array_uses.insert(ident.span, id);
            return Some(id);
        }
        if self.const_by_name.contains_key(&name)
            || self.sema.func_by_name.contains_key(&name)
            || name == "min"
            || name == "max"
        {
            self.err("E0225", format!("`{name}` is not an array"), ident.span);
            return None;
        }
        self.err_unknown_name(&name, ident.span);
        None
    }

    fn fold_index(&self, e: &Expr) -> Option<i32> {
        match &e.kind {
            ExprKind::Int(v) => (*v <= i32::MAX as u64).then_some(*v as i32),
            ExprKind::Unary(UnOp::Neg, inner) => {
                if matches!(&inner.kind, ExprKind::Int(2147483648)) {
                    Some(i32::MIN)
                } else {
                    Some(self.fold_index(inner)?.wrapping_neg())
                }
            }
            ExprKind::Binary(op, l, r) => {
                let a = self.fold_index(l)?;
                let b = self.fold_index(r)?;
                let op = match op {
                    BinOp::Add => ArithOp::Add,
                    BinOp::Sub => ArithOp::Sub,
                    BinOp::Mul => ArithOp::Mul,
                    BinOp::Div => ArithOp::Div,
                    BinOp::Rem => ArithOp::Rem,
                    _ => return None,
                };
                Some(arith::apply(op, a, b))
            }
            ExprKind::Var(_) => match self.sema.uses.get(&e.id) {
                Some(Binding::Const(v)) => Some(*v),
                _ => None,
            },
            _ => None,
        }
    }

    fn check_index(&mut self, ident: &Ident, index: &'a Expr) -> Option<Ty> {
        let base = self.resolve_index_base(ident);
        let idx_ty = self.check_expr(index);
        if idx_ty != Ty::Int {
            self.err(
                "E0220",
                format!("array index must be int, found {}", ty_str(idx_ty)),
                index.span,
            );
        }
        let id = base?;
        let (name, len, elem) = {
            let info = &self.sema.arrays[id.0 as usize];
            (info.name.clone(), info.len, info.elem)
        };
        if idx_ty == Ty::Int
            && !self.array_bad[id.0 as usize]
            && let Some(n) = self.fold_index(index)
            && (n < 0 || n as u32 >= len)
        {
            self.err(
                "E0223",
                format!("index {n} is out of range for `{name}`, which has {len} elements"),
                index.span,
            );
        }
        Some(elem)
    }

    fn expr_is_true(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Bool(true) => true,
            ExprKind::Var(ident) => {
                if self.lookup_local(&ident.name).is_some() {
                    return false;
                }
                if let Some(&idx) = self.const_by_name.get(&ident.name) {
                    let c = &self.consts[idx];
                    c.ty == Ty::Bool && c.value == 1 && c.state == ConstState::Done
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn check_stmt(&mut self, stmt: &'a Stmt) -> bool {
        match stmt {
            Stmt::Let {
                name,
                mutable,
                ty,
                init,
                ..
            } => {
                let init_ty = self.check_expr(init);
                let local_ty = match ty {
                    Some(tn) => {
                        let declared = ty_from(*tn);
                        if init_ty == Ty::Unit {
                            self.err(
                                "E0203",
                                "let initializer has no value",
                                init.span,
                            );
                        } else if init_ty != declared {
                            self.err(
                                "E0218",
                                format!(
                                    "let binding `{}` declared as {} but initializer has type {}",
                                    name.name,
                                    ty_str(declared),
                                    ty_str(init_ty)
                                ),
                                init.span,
                            );
                        }
                        declared
                    }
                    None => {
                        if init_ty == Ty::Unit {
                            self.err("E0203", "let initializer has no value", init.span);
                            Ty::Int
                        } else {
                            init_ty
                        }
                    }
                };
                let id = LocalId(self.next_local);
                self.next_local += 1;
                self.sema.decls.insert(name.span, id);
                self.scopes.last_mut().expect("scope").push((
                    name.name.clone(),
                    Local {
                        id,
                        ty: local_ty,
                        mutable: *mutable,
                    },
                ));
                false
            }
            Stmt::Assign {
                target,
                op,
                value,
                ..
            } => {
                let compound = op.is_some();
                let mut target_info: Option<(Ty, Span)> = None;
                match target {
                    Place::Var(ident) => {
                        if let Some(local) = self.lookup_local(&ident.name) {
                            self.sema.assign_targets.insert(ident.span, local.id);
                            if !local.mutable {
                                self.err(
                                    "E0204",
                                    format!("cannot assign to immutable binding `{}`", ident.name),
                                    ident.span,
                                );
                            }
                            target_info = Some((local.ty, ident.span));
                        } else if let Some(&cidx) = self.const_by_name.get(&ident.name) {
                            self.err(
                                "E0204",
                                format!("cannot assign to constant `{}`", ident.name),
                                ident.span,
                            );
                            target_info = Some((self.consts[cidx].ty, ident.span));
                        } else if self.array_by_name.contains_key(&ident.name) {
                            let name = ident.name.clone();
                            self.err_array_needs_index(&name, ident.span);
                        } else {
                            self.err_unknown_name(&ident.name, ident.span);
                        }
                    }
                    Place::Score { holder, obj } => {
                        self.check_score_literals(holder, obj);
                        target_info = Some((Ty::Int, value.span));
                    }
                    Place::Index { name, index } => {
                        if let Some(elem) = self.check_index(name, index) {
                            target_info = Some((elem, name.span));
                        }
                    }
                }
                let val_ty = self.check_expr(value);
                if let Some((tt, tspan)) = target_info {
                    if compound {
                        if tt != Ty::Int {
                            self.err(
                                "E0220",
                                "compound assignment requires an int target",
                                tspan,
                            );
                        }
                        if val_ty != Ty::Int {
                            self.err(
                                "E0220",
                                format!(
                                    "compound assignment requires an int value, found {}",
                                    ty_str(val_ty)
                                ),
                                value.span,
                            );
                        }
                    } else if val_ty != tt {
                        self.err(
                            "E0218",
                            format!(
                                "cannot assign {} to {}",
                                ty_str(val_ty),
                                ty_str(tt)
                            ),
                            value.span,
                        );
                    }
                } else if compound && val_ty != Ty::Int {
                    self.err(
                        "E0220",
                        format!(
                            "compound assignment requires an int value, found {}",
                            ty_str(val_ty)
                        ),
                        value.span,
                    );
                }
                false
            }
            Stmt::Expr { expr, .. } => {
                let _ = self.check_expr(expr);
                false
            }
            Stmt::If {
                cond, then, els, ..
            } => {
                let cond_ty = self.check_expr(cond);
                if cond_ty != Ty::Bool {
                    self.err(
                        "E0219",
                        format!("if condition must be bool, found {}", ty_str(cond_ty)),
                        cond.span,
                    );
                }
                let then_div = self.check_block(then);
                match els {
                    Some(els_stmt) => {
                        let else_div = self.check_stmt(els_stmt);
                        then_div && else_div
                    }
                    None => false,
                }
            }
            Stmt::While { cond, body, .. } => {
                let cond_ty = self.check_expr(cond);
                if cond_ty != Ty::Bool {
                    self.err(
                        "E0219",
                        format!("while condition must be bool, found {}", ty_str(cond_ty)),
                        cond.span,
                    );
                }
                self.loop_depth += 1;
                let _ = self.check_block(body);
                self.loop_depth -= 1;
                self.expr_is_true(cond) && !block_has_break(body)
            }
            Stmt::For {
                var,
                from,
                to,
                body,
                ..
            } => {
                let from_ty = self.check_expr(from);
                if from_ty != Ty::Int {
                    self.err(
                        "E0220",
                        format!("for lower bound must be int, found {}", ty_str(from_ty)),
                        from.span,
                    );
                }
                let to_ty = self.check_expr(to);
                if to_ty != Ty::Int {
                    self.err(
                        "E0220",
                        format!("for upper bound must be int, found {}", ty_str(to_ty)),
                        to.span,
                    );
                }
                let id = LocalId(self.next_local);
                self.next_local += 1;
                self.sema.decls.insert(var.span, id);
                self.scopes.push(vec![(
                    var.name.clone(),
                    Local {
                        id,
                        ty: Ty::Int,
                        mutable: false,
                    },
                )]);
                self.loop_depth += 1;
                let _ = self.check_block(body);
                self.loop_depth -= 1;
                self.scopes.pop();
                false
            }
            Stmt::Break { span } => {
                if self.loop_depth == 0 {
                    self.err("E0205", "`break` outside of a loop", *span);
                }
                false
            }
            Stmt::Continue { span } => {
                if self.loop_depth == 0 {
                    self.err("E0205", "`continue` outside of a loop", *span);
                }
                false
            }
            Stmt::Return { value, span } => {
                match value {
                    Some(e) => {
                        let ty = self.check_expr(e);
                        if self.cur_ret == Ty::Unit {
                            self.err(
                                "E0218",
                                "cannot return a value from a unit function",
                                e.span,
                            );
                        } else if ty != self.cur_ret {
                            self.err(
                                "E0218",
                                format!(
                                    "return type mismatch: expected {}, found {}",
                                    ty_str(self.cur_ret),
                                    ty_str(ty)
                                ),
                                e.span,
                            );
                        }
                    }
                    None => {
                        if self.cur_ret != Ty::Unit {
                            self.err(
                                "E0218",
                                format!(
                                    "return requires a value of type {}",
                                    ty_str(self.cur_ret)
                                ),
                                *span,
                            );
                        }
                    }
                }
                true
            }
            Stmt::Run { lit, .. } => {
                if lit.value.contains('\n') || lit.value.contains('\r') {
                    self.diags.push(
                        Diagnostic::new("E0214", "newline in run string", lit.span)
                            .with_help("split the command into several `run` statements"),
                    );
                }
                self.check_template(lit);
                false
            }
            Stmt::Block { block, .. } => self.check_block(block),
        }
    }

    fn check_expr(&mut self, expr: &'a Expr) -> Ty {
        let ty = match &expr.kind {
            ExprKind::Int(v) => {
                if *v <= i32::MAX as u64 {
                    Ty::Int
                } else {
                    self.err(
                        "E0208",
                        format!("integer literal `{v}` is out of range"),
                        expr.span,
                    );
                    Ty::Int
                }
            }
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Var(ident) => {
                if let Some(local) = self.lookup_local(&ident.name) {
                    self.sema.uses.insert(expr.id, Binding::Local(local.id));
                    local.ty
                } else if let Some(&idx) = self.const_by_name.get(&ident.name) {
                    let cty = self.consts[idx].ty;
                    let cval = self.consts[idx].value;
                    self.sema.uses.insert(expr.id, Binding::Const(cval));
                    cty
                } else if let Some(&aid) = self.array_by_name.get(&ident.name) {
                    let name = ident.name.clone();
                    self.err_array_needs_index(&name, ident.span);
                    self.sema.arrays[aid.0 as usize].elem
                } else {
                    self.err_unknown_name(&ident.name, ident.span);
                    Ty::Int
                }
            }
            ExprKind::Unary(op, operand) => match op {
                UnOp::Neg => {
                    if let ExprKind::Int(v) = &operand.kind {
                        self.sema.expr_types.insert(operand.id, Ty::Int);
                        if *v <= 2147483648 {
                            Ty::Int
                        } else {
                            self.err(
                                "E0208",
                                format!("integer literal `{v}` is out of range"),
                                operand.span,
                            );
                            Ty::Int
                        }
                    } else {
                        let t = self.check_expr(operand);
                        if t != Ty::Int {
                            self.err(
                                "E0220",
                                format!("unary `-` requires int, found {}", ty_str(t)),
                                operand.span,
                            );
                        }
                        Ty::Int
                    }
                }
                UnOp::Not => {
                    let t = self.check_expr(operand);
                    if t != Ty::Bool {
                        self.err(
                            "E0220",
                            format!("unary `!` requires bool, found {}", ty_str(t)),
                            operand.span,
                        );
                    }
                    Ty::Bool
                }
            },
            ExprKind::Binary(op, l, r) => {
                let lt = self.check_expr(l);
                let rt = self.check_expr(r);
                self.check_binary_types(*op, lt, rt, l.span, r.span)
            }
            ExprKind::Call(ident, args) => self.check_call(expr, ident, args),
            ExprKind::Score { holder, obj } => {
                self.check_score_literals(holder, obj);
                Ty::Int
            }
            ExprKind::Test(lit) => {
                if lit.value.contains('\n') || lit.value.contains('\r') {
                    self.diags.push(
                        Diagnostic::new("E0214", "newline in test string", lit.span)
                            .with_help("split the command into several `run` statements"),
                    );
                }
                if lit.value.trim().is_empty() {
                    self.err("E0222", "empty test condition", lit.span);
                }
                self.check_template(lit);
                Ty::Bool
            }
            ExprKind::Index(ident, index) => self.check_index(ident, index).unwrap_or(Ty::Int),
        };
        self.sema.expr_types.insert(expr.id, ty);
        ty
    }

    fn check_binary_types(
        &mut self,
        op: BinOp,
        lt: Ty,
        rt: Ty,
        l_span: Span,
        r_span: Span,
    ) -> Ty {
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                if lt != Ty::Int {
                    self.err(
                        "E0220",
                        format!("arithmetic requires int operands, found {}", ty_str(lt)),
                        l_span,
                    );
                }
                if rt != Ty::Int {
                    self.err(
                        "E0220",
                        format!("arithmetic requires int operands, found {}", ty_str(rt)),
                        r_span,
                    );
                }
                Ty::Int
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                if lt != Ty::Int {
                    self.err(
                        "E0220",
                        format!("comparison requires int operands, found {}", ty_str(lt)),
                        l_span,
                    );
                }
                if rt != Ty::Int {
                    self.err(
                        "E0220",
                        format!("comparison requires int operands, found {}", ty_str(rt)),
                        r_span,
                    );
                }
                Ty::Bool
            }
            BinOp::Eq | BinOp::Ne => {
                if lt != rt || lt == Ty::Unit {
                    self.err(
                        "E0220",
                        format!("cannot compare {} with {}", ty_str(lt), ty_str(rt)),
                        r_span,
                    );
                }
                Ty::Bool
            }
            BinOp::And | BinOp::Or => {
                if lt != Ty::Bool {
                    self.err(
                        "E0220",
                        format!("logical operator requires bool, found {}", ty_str(lt)),
                        l_span,
                    );
                }
                if rt != Ty::Bool {
                    self.err(
                        "E0220",
                        format!("logical operator requires bool, found {}", ty_str(rt)),
                        r_span,
                    );
                }
                Ty::Bool
            }
        }
    }

    fn check_call(&mut self, expr: &'a Expr, ident: &'a Ident, args: &'a [Expr]) -> Ty {
        if ident.name == "min" || ident.name == "max" {
            let callee = if ident.name == "min" {
                Callee::Min
            } else {
                Callee::Max
            };
            self.sema.callees.insert(expr.id, callee);
            if args.len() != 2 {
                self.err(
                    "E0207",
                    format!("`{}` expects 2 arguments, got {}", ident.name, args.len()),
                    expr.span,
                );
            }
            for arg in args {
                let t = self.check_expr(arg);
                if t != Ty::Int {
                    self.err(
                        "E0218",
                        format!(
                            "`{}` argument must be int, found {}",
                            ident.name,
                            ty_str(t)
                        ),
                        arg.span,
                    );
                }
            }
            return Ty::Int;
        }

        if let Some(&fid) = self.sema.func_by_name.get(&ident.name) {
            let info = &self.sema.funcs[fid.0 as usize];
            let arity = info.params.len();
            let ret = info.ret;
            let params: Vec<Ty> = info.params.iter().map(|(_, t)| *t).collect();
            self.sema.callees.insert(expr.id, Callee::Func(fid));
            if args.len() != arity {
                self.err(
                    "E0207",
                    format!(
                        "function `{}` expects {} arguments, got {}",
                        ident.name,
                        arity,
                        args.len()
                    ),
                    expr.span,
                );
            }
            for (i, arg) in args.iter().enumerate() {
                let t = self.check_expr(arg);
                if let Some(&expected) = params.get(i)
                    && t != expected
                {
                    self.err(
                        "E0218",
                        format!(
                            "argument {} has type {}, expected {}",
                            i + 1,
                            ty_str(t),
                            ty_str(expected)
                        ),
                        arg.span,
                    );
                }
            }
            return ret;
        }

        self.err_unknown_function(&ident.name, ident.span);
        for arg in args {
            let _ = self.check_expr(arg);
        }
        Ty::Int
    }
}

pub(crate) fn run(files: &[ast::File]) -> Result<Sema, Vec<Diagnostic>> {
    let mut checker = Checker::new();
    checker.collect(files);
    checker.eval_all_consts();
    checker.eval_all_arrays();
    checker.check_all_funcs();

    if checker.diags.is_empty() {
        Ok(checker.sema)
    } else {
        Err(checker.diags)
    }
}
