use std::collections::HashSet;

use crate::ast::{
    ArrayDecl, BinOp, Block, ConstDecl, Expr, ExprId, ExprKind, File, FnDecl, Ident, Item, Place,
    Stmt, StrLit, TypeName, UnOp,
};
use crate::diag::Diagnostic;
use crate::span::{FileId, Span};
use crate::token::{Token, TokenKind};

const MAX_NESTING: usize = 256;

pub fn parse_file(
    file: FileId,
    tokens: &[Token],
    next_id: &mut u32,
) -> Result<File, Vec<Diagnostic>> {
    let mut parser = Parser::new(file, tokens, next_id);
    let mut items = Vec::new();
    while !parser.at_eof() && !parser.aborted {
        let before = parser.pos;
        if let Some(item) = parser.parse_item() {
            items.push(item);
        }
        if parser.pos == before {
            parser.advance();
        }
    }
    if parser.diags.is_empty() {
        Ok(File { items })
    } else {
        Err(parser.diags)
    }
}

struct Parser<'a> {
    file: FileId,
    tokens: &'a [Token],
    pos: usize,
    next_id: &'a mut u32,
    diags: Vec<Diagnostic>,
    parenthesized: HashSet<ExprId>,
    nesting: usize,
    aborted: bool,
}

impl<'a> Parser<'a> {
    fn new(file: FileId, tokens: &'a [Token], next_id: &'a mut u32) -> Self {
        Self {
            file,
            tokens,
            pos: 0,
            next_id,
            diags: Vec::new(),
            parenthesized: HashSet::new(),
            nesting: 0,
            aborted: false,
        }
    }

    fn enter_nesting(&mut self) -> bool {
        if self.aborted {
            return false;
        }
        if self.nesting >= MAX_NESTING {
            let span = self.current_span();
            self.diags.push(Diagnostic::new("E0103", "nesting too deep", span));
            self.aborted = true;
            self.pos = self.tokens.len();
            return false;
        }
        self.nesting += 1;
        true
    }

    fn leave_nesting(&mut self) {
        self.nesting = self.nesting.saturating_sub(1);
    }

    fn kind(&self) -> TokenKind {
        self.peek()
            .map(|t| t.kind.clone())
            .unwrap_or(TokenKind::Eof)
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn peek_kind_at(&self, offset: usize) -> TokenKind {
        self.tokens
            .get(self.pos + offset)
            .map(|t| t.kind.clone())
            .unwrap_or(TokenKind::Eof)
    }

    fn current_span(&self) -> Span {
        if let Some(tok) = self.peek() {
            tok.span
        } else if let Some(last) = self.tokens.last() {
            Span {
                file: last.span.file,
                start: last.span.end,
                end: last.span.end,
            }
        } else {
            Span {
                file: self.file,
                start: 0,
                end: 0,
            }
        }
    }

    fn at_eof(&self) -> bool {
        self.peek().is_none_or(|t| matches!(t.kind, TokenKind::Eof))
    }

    fn is(&self, template: &TokenKind) -> bool {
        std::mem::discriminant(&self.kind()) == std::mem::discriminant(template)
    }

    fn advance(&mut self) -> Token {
        if let Some(tok) = self.tokens.get(self.pos) {
            self.pos += 1;
            if matches!(tok.kind, TokenKind::Eof) {
                self.pos = self.pos.min(self.tokens.len());
            }
            tok.clone()
        } else {
            Token {
                kind: TokenKind::Eof,
                span: self.current_span(),
            }
        }
    }

    fn eat(&mut self, template: TokenKind) -> Option<Token> {
        if self.is(&template) {
            Some(self.advance())
        } else {
            None
        }
    }

    fn expect(&mut self, template: TokenKind, what: &str) -> Span {
        if let Some(tok) = self.eat(template) {
            tok.span
        } else {
            let span = self.current_span();
            let found = self.found();
            self.error("E0100", format!("expected {what}, found {found}"), span);
            span
        }
    }

    fn error(&mut self, code: &'static str, message: impl Into<String>, primary: Span) {
        self.push(Diagnostic::new(code, message, primary));
    }

    fn push(&mut self, diag: Diagnostic) {
        if !self.aborted {
            self.diags.push(diag);
        }
    }

    fn found(&self) -> String {
        match self.kind() {
            TokenKind::Ident(name) => format!("identifier `{name}`"),
            TokenKind::Int(_) => "integer literal".to_string(),
            TokenKind::Str(_) => "string literal".to_string(),
            TokenKind::Fn => "`fn`".to_string(),
            TokenKind::Export => "`export`".to_string(),
            TokenKind::Let => "`let`".to_string(),
            TokenKind::Var => "`var`".to_string(),
            TokenKind::Const => "`const`".to_string(),
            TokenKind::If => "`if`".to_string(),
            TokenKind::Else => "`else`".to_string(),
            TokenKind::While => "`while`".to_string(),
            TokenKind::For => "`for`".to_string(),
            TokenKind::In => "`in`".to_string(),
            TokenKind::Break => "`break`".to_string(),
            TokenKind::Continue => "`continue`".to_string(),
            TokenKind::Return => "`return`".to_string(),
            TokenKind::True => "`true`".to_string(),
            TokenKind::False => "`false`".to_string(),
            TokenKind::LParen => "`(`".to_string(),
            TokenKind::RParen => "`)`".to_string(),
            TokenKind::LBrace => "`{`".to_string(),
            TokenKind::RBrace => "`}`".to_string(),
            TokenKind::LBracket => "`[`".to_string(),
            TokenKind::RBracket => "`]`".to_string(),
            TokenKind::Comma => "`,`".to_string(),
            TokenKind::Semi => "`;`".to_string(),
            TokenKind::Colon => "`:`".to_string(),
            TokenKind::Arrow => "`->`".to_string(),
            TokenKind::Eq => "`=`".to_string(),
            TokenKind::PlusEq => "`+=`".to_string(),
            TokenKind::MinusEq => "`-=`".to_string(),
            TokenKind::StarEq => "`*=`".to_string(),
            TokenKind::SlashEq => "`/=`".to_string(),
            TokenKind::PercentEq => "`%=`".to_string(),
            TokenKind::Plus => "`+`".to_string(),
            TokenKind::Minus => "`-`".to_string(),
            TokenKind::Star => "`*`".to_string(),
            TokenKind::Slash => "`/`".to_string(),
            TokenKind::Percent => "`%`".to_string(),
            TokenKind::EqEq => "`==`".to_string(),
            TokenKind::BangEq => "`!=`".to_string(),
            TokenKind::Lt => "`<`".to_string(),
            TokenKind::Le => "`<=`".to_string(),
            TokenKind::Gt => "`>`".to_string(),
            TokenKind::Ge => "`>=`".to_string(),
            TokenKind::AmpAmp => "`&&`".to_string(),
            TokenKind::PipePipe => "`||`".to_string(),
            TokenKind::Bang => "`!`".to_string(),
            TokenKind::DotDot => "`..`".to_string(),
            TokenKind::DotDotEq => "`..=`".to_string(),
            TokenKind::Hash => "`#`".to_string(),
            TokenKind::Eof => "end of file".to_string(),
        }
    }

    fn failure_span(&mut self, code: &'static str, message: impl Into<String>, span: Span) {
        self.error(code, message, span);
    }

    fn expect_ident(&mut self, what: &str) -> Ident {
        if let TokenKind::Ident(name) = self.kind() {
            let tok = self.advance();
            Ident {
                name,
                span: tok.span,
            }
        } else {
            let span = self.current_span();
            let found = self.found();
            self.error("E0100", format!("expected {what}, found {found}"), span);
            Ident {
                name: String::new(),
                span,
            }
        }
    }

    fn parse_item(&mut self) -> Option<Item> {
        let first_span = self.current_span();
        let mut attrs = Vec::new();
        while self.is(&TokenKind::Hash) {
            self.advance();
            self.expect(TokenKind::LBracket, "`[`");
            let attr = self.expect_ident("attribute name");
            attrs.push(attr);
            self.expect(TokenKind::RBracket, "`]`");
        }

        if matches!(self.kind(), TokenKind::Const | TokenKind::Var)
            && let Some(attr) = attrs.first()
        {
            self.failure_span(
                "E0100",
                "attributes are only allowed on functions",
                attr.span,
            );
        }

        if self.is(&TokenKind::Const) {
            return Some(Item::Const(self.parse_const(first_span)));
        }

        if self.is(&TokenKind::Var) {
            return Some(Item::Array(self.parse_array(first_span)));
        }

        if self.is(&TokenKind::Fn) || self.is(&TokenKind::Export) {
            return Some(Item::Fn(self.parse_fn(attrs, first_span)));
        }

        let found = self.found();
        self.error(
            "E0100",
            format!("expected `fn`, `const`, or `var`, found {found}"),
            first_span,
        );
        self.recover_item();
        None
    }

    fn recover_item(&mut self) {
        while !self.at_eof() {
            if self.is(&TokenKind::Fn)
                || self.is(&TokenKind::Const)
                || self.is(&TokenKind::Var)
                || self.is(&TokenKind::Export)
                || self.is(&TokenKind::Hash)
            {
                break;
            }
            self.advance();
        }
    }

    fn parse_const(&mut self, start: Span) -> ConstDecl {
        self.expect(TokenKind::Const, "`const`");
        let name = self.expect_ident("constant name");
        self.expect(TokenKind::Colon, "`:`");
        let ty = self.parse_type();
        self.expect(TokenKind::Eq, "`=`");
        let value = self.parse_expr();
        let semi = self.expect(TokenKind::Semi, "`;`");
        ConstDecl {
            name,
            ty,
            value,
            span: Span {
                file: self.file,
                start: start.start,
                end: semi.end,
            },
        }
    }

    fn parse_array(&mut self, start: Span) -> ArrayDecl {
        self.expect(TokenKind::Var, "`var`");
        let name = self.expect_ident("array name");
        self.expect(TokenKind::Colon, "`:`");
        self.expect(TokenKind::LBracket, "`[`");
        let elem = self.parse_type();
        self.expect(TokenKind::Semi, "`;`");
        let size = self.parse_expr();
        self.expect(TokenKind::RBracket, "`]`");
        let semi = self.expect(TokenKind::Semi, "`;`");
        ArrayDecl {
            name,
            elem,
            size,
            span: Span {
                file: self.file,
                start: start.start,
                end: semi.end,
            },
        }
    }

    fn parse_fn(&mut self, attrs: Vec<Ident>, start: Span) -> FnDecl {
        let export = self.eat(TokenKind::Export).is_some();
        self.expect(TokenKind::Fn, "`fn`");
        let name = self.expect_ident("function name");
        self.expect(TokenKind::LParen, "`(`");
        let mut params = Vec::new();
        if !self.is(&TokenKind::RParen) {
            loop {
                let param_name = self.expect_ident("parameter name");
                self.expect(TokenKind::Colon, "`:`");
                let param_ty = self.parse_type();
                params.push((param_name, param_ty));
                if self.eat(TokenKind::Comma).is_some() {
                    if self.is(&TokenKind::RParen) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        self.expect(TokenKind::RParen, "`)`");
        let ret = if self.eat(TokenKind::Arrow).is_some() {
            Some(self.parse_type())
        } else {
            None
        };
        let body = self.parse_block();
        let span = Span {
            file: self.file,
            start: start.start,
            end: body.span.end,
        };
        FnDecl {
            name,
            export,
            attrs,
            params,
            ret,
            body,
            span,
        }
    }

    fn parse_type(&mut self) -> TypeName {
        if let TokenKind::Ident(name) = self.kind() {
            match name.as_str() {
                "int" => {
                    self.advance();
                    TypeName::Int
                }
                "bool" => {
                    self.advance();
                    TypeName::Bool
                }
                _ => {
                    let span = self.current_span();
                    self.push(
                        Diagnostic::new("E0100", format!("unknown type `{name}`"), span)
                            .with_help("the types are `int` and `bool`"),
                    );
                    self.advance();
                    TypeName::Int
                }
            }
        } else {
            let span = self.current_span();
            let found = self.found();
            self.error("E0100", format!("expected type name, found {found}"), span);
            TypeName::Int
        }
    }

    fn parse_block(&mut self) -> Block {
        if !self.enter_nesting() {
            let span = self.current_span();
            return Block {
                stmts: Vec::new(),
                span,
            };
        }
        let lbrace = self.expect(TokenKind::LBrace, "`{`");
        let mut stmts = Vec::new();
        while !self.is(&TokenKind::RBrace) && !self.at_eof() {
            let before = self.pos;
            if let Some(stmt) = self.parse_stmt() {
                stmts.push(stmt);
            }
            if self.pos == before {
                self.advance();
            }
        }
        let rbrace = if let Some(tok) = self.eat(TokenKind::RBrace) {
            tok.span
        } else {
            let span = self.current_span();
            let found = self.found();
            self.error("E0100", format!("expected `}}`, found {found}"), span);
            span
        };
        self.leave_nesting();
        Block {
            stmts,
            span: Span {
                file: self.file,
                start: lbrace.start,
                end: rbrace.end,
            },
        }
    }

    fn parse_stmt(&mut self) -> Option<Stmt> {
        let kind = self.kind();
        if let TokenKind::Ident(name) = &kind
            && name == "run"
            && matches!(self.peek_kind_at(1), TokenKind::Str(_))
        {
            let kw = self.advance();
            let lit = self.parse_string_literal("run requires a string literal");
            let semi = self.expect(TokenKind::Semi, "`;`");
            return Some(Stmt::Run {
                lit,
                span: Span {
                    file: self.file,
                    start: kw.span.start,
                    end: semi.end,
                },
            });
        }
        match kind {
            TokenKind::Let | TokenKind::Var => Some(self.parse_binding()),
            TokenKind::If => Some(self.parse_if()),
            TokenKind::While => {
                let kw = self.advance();
                let cond = self.parse_expr();
                let body = self.parse_block();
                let span = Span {
                    file: self.file,
                    start: kw.span.start,
                    end: body.span.end,
                };
                Some(Stmt::While { cond, body, span })
            }
            TokenKind::For => {
                let kw = self.advance();
                let var = self.expect_ident("loop variable");
                self.expect(TokenKind::In, "`in`");
                let from = self.parse_expr();
                let inclusive = if self.eat(TokenKind::DotDot).is_some() {
                    false
                } else if self.eat(TokenKind::DotDotEq).is_some() {
                    true
                } else {
                    let span = self.current_span();
                    let found = self.found();
                    self.error(
                        "E0100",
                        format!("expected `..` or `..=`, found {found}"),
                        span,
                    );
                    false
                };
                let to = self.parse_expr();
                let body = self.parse_block();
                let span = Span {
                    file: self.file,
                    start: kw.span.start,
                    end: body.span.end,
                };
                Some(Stmt::For {
                    var,
                    from,
                    to,
                    inclusive,
                    body,
                    span,
                })
            }
            TokenKind::Break => {
                let kw = self.advance();
                let semi = self.expect(TokenKind::Semi, "`;`");
                Some(Stmt::Break {
                    span: Span {
                        file: self.file,
                        start: kw.span.start,
                        end: semi.end,
                    },
                })
            }
            TokenKind::Continue => {
                let kw = self.advance();
                let semi = self.expect(TokenKind::Semi, "`;`");
                Some(Stmt::Continue {
                    span: Span {
                        file: self.file,
                        start: kw.span.start,
                        end: semi.end,
                    },
                })
            }
            TokenKind::Return => {
                let kw = self.advance();
                let value = if self.is(&TokenKind::Semi) {
                    None
                } else {
                    Some(self.parse_expr())
                };
                let semi = self.expect(TokenKind::Semi, "`;`");
                Some(Stmt::Return {
                    value,
                    span: Span {
                        file: self.file,
                        start: kw.span.start,
                        end: semi.end,
                    },
                })
            }
            TokenKind::LBrace => {
                let block = self.parse_block();
                let span = block.span;
                Some(Stmt::Block { block, span })
            }
            TokenKind::RBrace | TokenKind::Eof => None,
            _ => {
                let before = self.diags.len();
                let expr = self.parse_expr();
                let had_expr_error = self.diags.len() > before;
                let start = expr.span;

                if let Some(op) = self.assignment_op() {
                    self.advance();
                    let target = self.expr_to_place(expr);
                    let value = self.parse_expr();
                    let semi = self.expect(TokenKind::Semi, "`;`");
                    Some(Stmt::Assign {
                        target,
                        op,
                        value,
                        span: Span {
                            file: self.file,
                            start: start.start,
                            end: semi.end,
                        },
                    })
                } else {
                    if !matches!(expr.kind, ExprKind::Call(..)) && !had_expr_error {
                        self.failure_span(
                            "E0100",
                            "only call expressions can be used as statements",
                            expr.span,
                        );
                    }
                    let semi = self.expect(TokenKind::Semi, "`;`");
                    Some(Stmt::Expr {
                        expr,
                        span: Span {
                            file: self.file,
                            start: start.start,
                            end: semi.end,
                        },
                    })
                }
            }
        }
    }

    fn parse_binding(&mut self) -> Stmt {
        let kw = self.advance();
        let mutable = matches!(kw.kind, TokenKind::Var);
        let name = self.expect_ident("variable name");
        let ty = if self.eat(TokenKind::Colon).is_some() {
            Some(self.parse_type())
        } else {
            None
        };
        self.expect(TokenKind::Eq, "`=`");
        let init = self.parse_expr();
        let semi = self.expect(TokenKind::Semi, "`;`");
        Stmt::Let {
            name,
            mutable,
            ty,
            init,
            span: Span {
                file: self.file,
                start: kw.span.start,
                end: semi.end,
            },
        }
    }

    fn parse_if(&mut self) -> Stmt {
        let kw = self.advance();
        let cond = self.parse_expr();
        let then = self.parse_block();
        let els = if self.eat(TokenKind::Else).is_some() {
            if self.is(&TokenKind::If) {
                Some(Box::new(self.parse_if()))
            } else {
                let block = self.parse_block();
                let span = block.span;
                Some(Box::new(Stmt::Block { block, span }))
            }
        } else {
            None
        };
        let end = els.as_ref().map(|s| s.span().end).unwrap_or(then.span.end);
        let span = Span {
            file: self.file,
            start: kw.span.start,
            end,
        };
        Stmt::If {
            cond,
            then,
            els,
            span,
        }
    }

    fn assignment_op(&self) -> Option<Option<BinOp>> {
        match self.kind() {
            TokenKind::Eq => Some(None),
            TokenKind::PlusEq => Some(Some(BinOp::Add)),
            TokenKind::MinusEq => Some(Some(BinOp::Sub)),
            TokenKind::StarEq => Some(Some(BinOp::Mul)),
            TokenKind::SlashEq => Some(Some(BinOp::Div)),
            TokenKind::PercentEq => Some(Some(BinOp::Rem)),
            _ => None,
        }
    }

    fn expr_to_place(&mut self, expr: Expr) -> Place {
        match expr.kind {
            ExprKind::Var(ident) => Place::Var(ident),
            ExprKind::Score { holder, obj } => Place::Score { holder, obj },
            ExprKind::Index(name, index) => Place::Index { name, index },
            _ => {
                self.failure_span("E0100", "invalid assignment target", expr.span);
                Place::Var(Ident {
                    name: String::new(),
                    span: expr.span,
                })
            }
        }
    }

    fn parse_string_literal(&mut self, message: &str) -> StrLit {
        if let TokenKind::Str(value) = self.kind() {
            let tok = self.advance();
            StrLit {
                value,
                span: tok.span,
            }
        } else {
            let span = self.current_span();
            self.error("E0100", message, span);
            StrLit {
                value: String::new(),
                span,
            }
        }
    }

    fn mk_expr(&mut self, kind: ExprKind, span: Span) -> Expr {
        let id = ExprId(*self.next_id);
        *self.next_id = self.next_id.wrapping_add(1);
        Expr { id, kind, span }
    }

    fn parse_expr(&mut self) -> Expr {
        self.parse_expr_bp(0)
    }

    fn parse_expr_bp(&mut self, min_bp: u8) -> Expr {
        if !self.enter_nesting() {
            let span = self.current_span();
            return self.mk_expr(ExprKind::Int(0), span);
        }
        let mut lhs = self.parse_prefix();
        loop {
            let Some((op, lbp, rbp)) = self.binary_op() else {
                break;
            };
            if lbp < min_bp {
                break;
            }
            let op_tok = self.advance();
            if is_comparison(op)
                && !self.parenthesized.contains(&lhs.id)
                && matches!(lhs.kind, ExprKind::Binary(prev, _, _) if is_comparison(prev))
            {
                self.failure_span(
                    "E0101",
                    "comparison operators cannot be chained",
                    op_tok.span,
                );
            }
            let rhs = self.parse_expr_bp(rbp);
            let span = Span {
                file: self.file,
                start: lhs.span.start,
                end: rhs.span.end,
            };
            lhs = self.mk_expr(ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)), span);
        }
        self.leave_nesting();
        lhs
    }

    fn binary_op(&self) -> Option<(BinOp, u8, u8)> {
        match self.kind() {
            TokenKind::PipePipe => Some((BinOp::Or, 1, 2)),
            TokenKind::AmpAmp => Some((BinOp::And, 3, 4)),
            TokenKind::EqEq => Some((BinOp::Eq, 5, 6)),
            TokenKind::BangEq => Some((BinOp::Ne, 5, 6)),
            TokenKind::Lt => Some((BinOp::Lt, 5, 6)),
            TokenKind::Le => Some((BinOp::Le, 5, 6)),
            TokenKind::Gt => Some((BinOp::Gt, 5, 6)),
            TokenKind::Ge => Some((BinOp::Ge, 5, 6)),
            TokenKind::Plus => Some((BinOp::Add, 7, 8)),
            TokenKind::Minus => Some((BinOp::Sub, 7, 8)),
            TokenKind::Star => Some((BinOp::Mul, 9, 10)),
            TokenKind::Slash => Some((BinOp::Div, 9, 10)),
            TokenKind::Percent => Some((BinOp::Rem, 9, 10)),
            _ => None,
        }
    }

    fn parse_prefix(&mut self) -> Expr {
        match self.kind() {
            TokenKind::Minus => {
                let op = self.advance();
                let operand = self.parse_expr_bp(11);
                let span = Span {
                    file: self.file,
                    start: op.span.start,
                    end: operand.span.end,
                };
                self.mk_expr(ExprKind::Unary(UnOp::Neg, Box::new(operand)), span)
            }
            TokenKind::Bang => {
                let op = self.advance();
                let operand = self.parse_expr_bp(11);
                let span = Span {
                    file: self.file,
                    start: op.span.start,
                    end: operand.span.end,
                };
                self.mk_expr(ExprKind::Unary(UnOp::Not, Box::new(operand)), span)
            }
            TokenKind::Int(value) => {
                let tok = self.advance();
                self.mk_expr(ExprKind::Int(value), tok.span)
            }
            TokenKind::True => {
                let tok = self.advance();
                self.mk_expr(ExprKind::Bool(true), tok.span)
            }
            TokenKind::False => {
                let tok = self.advance();
                self.mk_expr(ExprKind::Bool(false), tok.span)
            }
            TokenKind::Ident(name) => {
                let tok = self.advance();
                let ident = Ident {
                    name: name.clone(),
                    span: tok.span,
                };
                if self.is(&TokenKind::LParen) {
                    match name.as_str() {
                        "score" => self.parse_score_call(ident),
                        "test" => self.parse_test_call(ident),
                        _ => self.parse_call(ident),
                    }
                } else if self.is(&TokenKind::LBracket) {
                    self.parse_index(ident)
                } else {
                    self.mk_expr(ExprKind::Var(ident), tok.span)
                }
            }
            TokenKind::LParen => {
                let lparen = self.advance();
                let mut inner = self.parse_expr();
                let rparen = self.expect(TokenKind::RParen, "`)`");
                self.parenthesized.insert(inner.id);
                inner.span = Span {
                    file: self.file,
                    start: lparen.span.start,
                    end: rparen.end,
                };
                inner
            }
            _ => {
                let span = self.current_span();
                let found = self.found();
                self.error("E0100", format!("expected expression, found {found}"), span);
                self.mk_expr(ExprKind::Int(0), span)
            }
        }
    }

    fn parse_call(&mut self, ident: Ident) -> Expr {
        self.advance();
        let mut args = Vec::new();
        if !self.is(&TokenKind::RParen) {
            loop {
                if self.is(&TokenKind::Semi) || self.is(&TokenKind::RBrace) || self.at_eof() {
                    break;
                }
                let before = self.pos;
                let arg = self.parse_expr();
                args.push(arg);
                if self.eat(TokenKind::Comma).is_some() {
                    continue;
                }
                if self.pos == before
                    && !self.is(&TokenKind::Semi)
                    && !self.is(&TokenKind::RBrace)
                    && !self.at_eof()
                {
                    self.advance();
                }
                break;
            }
        }
        let rparen = self.expect(TokenKind::RParen, "`)`");
        let span = Span {
            file: self.file,
            start: ident.span.start,
            end: rparen.end,
        };
        self.mk_expr(ExprKind::Call(ident, args), span)
    }

    fn parse_index(&mut self, ident: Ident) -> Expr {
        if !self.enter_nesting() {
            let span = self.current_span();
            return self.mk_expr(ExprKind::Int(0), span);
        }
        self.advance();
        let index = self.parse_expr();
        let rbracket = self.expect(TokenKind::RBracket, "`]`");
        self.leave_nesting();
        let span = Span {
            file: self.file,
            start: ident.span.start,
            end: rbracket.end,
        };
        self.mk_expr(ExprKind::Index(ident, Box::new(index)), span)
    }

    fn parse_score_call(&mut self, ident: Ident) -> Expr {
        self.advance();
        let holder = self.parse_builtin_str_arg();
        self.expect(TokenKind::Comma, "`,`");
        let obj = self.parse_builtin_str_arg();
        let rparen = self.expect(TokenKind::RParen, "`)`");
        let span = Span {
            file: self.file,
            start: ident.span.start,
            end: rparen.end,
        };
        self.mk_expr(ExprKind::Score { holder, obj }, span)
    }

    fn parse_test_call(&mut self, ident: Ident) -> Expr {
        self.advance();
        let lit = self.parse_builtin_str_arg();
        let rparen = self.expect(TokenKind::RParen, "`)`");
        let span = Span {
            file: self.file,
            start: ident.span.start,
            end: rparen.end,
        };
        self.mk_expr(ExprKind::Test(lit), span)
    }

    fn parse_builtin_str_arg(&mut self) -> StrLit {
        if let TokenKind::Str(value) = self.kind() {
            let tok = self.advance();
            StrLit {
                value,
                span: tok.span,
            }
        } else {
            let span = self.current_span();
            self.failure_span(
                "E0102",
                "`score` and `test` arguments must be string literals",
                span,
            );
            if !self.is(&TokenKind::Comma)
                && !self.is(&TokenKind::RParen)
                && !self.is(&TokenKind::Semi)
                && !self.is(&TokenKind::RBrace)
                && !self.at_eof()
            {
                let _ = self.parse_expr();
            }
            StrLit {
                value: String::new(),
                span,
            }
        }
    }
}

fn is_comparison(op: BinOp) -> bool {
    matches!(
        op,
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
    )
}

impl Stmt {
    fn span(&self) -> Span {
        match self {
            Stmt::Let { span, .. }
            | Stmt::Assign { span, .. }
            | Stmt::Expr { span, .. }
            | Stmt::If { span, .. }
            | Stmt::While { span, .. }
            | Stmt::For { span, .. }
            | Stmt::Break { span }
            | Stmt::Continue { span }
            | Stmt::Return { span, .. }
            | Stmt::Run { span, .. }
            | Stmt::Block { span, .. } => *span,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex;

    const SPEC: &str = r##"
// constants are compile-time and folded away
const LIMIT: int = 10;

#[load]
fn init() { run "say scorch loaded"; }

#[tick]
fn tick() {
    if test("entity @a[tag=start]") {
        score("#result", "game") = sum_squares(LIMIT);
        run "tag @a remove start";
    }
}

export fn sum_squares(n: int) -> int {
    var total = 0;
    for i in 0..n { total += i * i; }
    return total;
}
"##;

    fn parse(src: &str) -> Result<File, Vec<Diagnostic>> {
        let tokens = lex(FileId(0), src).expect("lexes");
        let mut next = 0;
        parse_file(FileId(0), &tokens, &mut next)
    }

    fn parse_expr(src: &str) -> Expr {
        let tokens = lex(FileId(0), src).expect("lexes");
        let mut next = 0;
        let mut parser = Parser::new(FileId(0), &tokens, &mut next);
        let expr = parser.parse_expr();
        assert!(
            parser.diags.is_empty(),
            "unexpected diagnostics: {:?}",
            parser.diags
        );
        expr
    }

    #[test]
    fn parses_spec_example() {
        let file = parse(SPEC).expect("spec example parses");
        insta::assert_debug_snapshot!(file);
    }

    #[test]
    fn precedence() {
        let expr = parse_expr("1 + 2 * 3 < 4 && !b || c");
        insta::assert_debug_snapshot!(expr);
    }

    #[test]
    fn chained_comparison_is_error() {
        let diags = parse("fn f() { let x = a < b < c; }").unwrap_err();
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].code, "E0101");
    }

    #[test]
    fn expected_token_names_found_token() {
        let diags = parse("fn f() { let x = 1 }").unwrap_err();
        assert_eq!(diags.len(), 1, "{diags:?}");
        assert_eq!(diags[0].code, "E0100");
        assert_eq!(diags[0].message, "expected `;`, found `}`");
    }

    #[test]
    fn unknown_type_has_help() {
        let diags = parse("fn f(x: real) {}").unwrap_err();
        let d = diags
            .iter()
            .find(|d| d.code == "E0100")
            .expect("unknown type diagnostic");
        assert_eq!(d.message, "unknown type `real`");
        assert_eq!(d.help.as_deref(), Some("the types are `int` and `bool`"));
    }

    #[test]
    fn score_needs_literals() {
        let diags = parse("fn f() { let x = score(x, \"game\"); }").unwrap_err();
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].code, "E0102");
    }

    #[test]
    fn nesting_too_deep_is_error() {
        let nested = format!("fn f() {{ let x = {}1{}; }}", "(".repeat(300), ")".repeat(300));
        let diags = parse(&nested).unwrap_err();
        assert_eq!(diags[0].code, "E0103");
        assert_eq!(diags[0].message, "nesting too deep");
    }

    #[test]
    fn recovers_multiple_errors() {
        let diags = parse("fn f() {\n    let a = ;\n    let b = ;\n}\n").unwrap_err();
        assert_eq!(diags.len(), 2);
    }

    #[test]
    fn run_is_contextual() {
        let file = parse(r#"fn f() { var run = 0; run = 1; run += 1; run "say hi"; }"#)
            .expect("contextual run parses");
        let Item::Fn(f) = &file.items[0] else {
            panic!("expected fn item");
        };
        assert!(matches!(f.body.stmts.last(), Some(Stmt::Run { .. })));
    }

    #[test]
    fn parenthesized_comparisons_ok() {
        parse("fn f() { let x = (a < b) == (c < d); }").expect("parenthesized comparisons parse");
        let diags = parse("fn f() { let x = a < b == c; }").unwrap_err();
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].code, "E0101");
    }

    #[test]
    fn parses_array_declaration() {
        let file = parse("var a: [int; N * 2];\nvar b: [bool; 3];")
            .expect("array declarations parse");
        assert_eq!(file.items.len(), 2);
        let Item::Array(a) = &file.items[0] else {
            panic!("expected array item");
        };
        assert_eq!(a.name.name, "a");
        assert_eq!(a.elem, TypeName::Int);
        assert!(matches!(a.size.kind, ExprKind::Binary(BinOp::Mul, _, _)));
        assert_eq!(a.span.start, 0);
        assert_eq!(a.span.end, "var a: [int; N * 2];".len() as u32);
        let Item::Array(b) = &file.items[1] else {
            panic!("expected array item");
        };
        assert_eq!(b.name.name, "b");
        assert_eq!(b.elem, TypeName::Bool);
    }

    #[test]
    fn parses_array_index_expressions_and_places() {
        let file = parse("fn f() {\n    x = a[i];\n    a[i + 1] += 2;\n    a[b[i]] = c[0];\n}")
            .expect("array uses parse");
        let Item::Fn(f) = &file.items[0] else {
            panic!("expected fn");
        };
        let Stmt::Assign {
            target,
            op,
            value,
            ..
        } = &f.body.stmts[0]
        else {
            panic!("expected assign");
        };
        assert!(matches!(target, Place::Var(ident) if ident.name == "x"));
        assert!(op.is_none());
        let ExprKind::Index(name, index) = &value.kind else {
            panic!("expected index expression");
        };
        assert_eq!(name.name, "a");
        assert!(matches!(&index.kind, ExprKind::Var(i) if i.name == "i"));
        assert_eq!(value.span.end - value.span.start, "a[i]".len() as u32);

        let Stmt::Assign {
            target,
            op,
            value,
            ..
        } = &f.body.stmts[1]
        else {
            panic!("expected assign");
        };
        assert_eq!(*op, Some(BinOp::Add));
        let Place::Index { name, index } = target else {
            panic!("expected index place");
        };
        assert_eq!(name.name, "a");
        assert!(matches!(
            &index.kind,
            ExprKind::Binary(BinOp::Add, l, r)
                if matches!(&l.kind, ExprKind::Var(v) if v.name == "i")
                    && matches!(r.kind, ExprKind::Int(1))
        ));
        assert!(matches!(value.kind, ExprKind::Int(2)));

        let Stmt::Assign {
            target,
            op,
            value,
            ..
        } = &f.body.stmts[2]
        else {
            panic!("expected assign");
        };
        assert!(op.is_none());
        let Place::Index { name, index } = target else {
            panic!("expected index place");
        };
        assert_eq!(name.name, "a");
        let ExprKind::Index(inner_name, inner_index) = &index.kind else {
            panic!("expected nested index");
        };
        assert_eq!(inner_name.name, "b");
        assert!(matches!(&inner_index.kind, ExprKind::Var(v) if v.name == "i"));
        let ExprKind::Index(inner_name, inner_index) = &value.kind else {
            panic!("expected index value");
        };
        assert_eq!(inner_name.name, "c");
        assert!(matches!(inner_index.kind, ExprKind::Int(0)));
    }

    #[test]
    fn array_index_requires_identifier_base() {
        for src in [
            "fn f() { let x = f()[0]; }",
            "fn f() { let x = (a)[0]; }",
            "fn f() { let x = a[0][1]; }",
        ] {
            let diags = parse(src).unwrap_err();
            assert!(diags.iter().any(|d| d.code == "E0100"), "{diags:?}");
        }
    }

    #[test]
    fn malformed_array_declaration_is_error() {
        let diags = parse("var a: [int];").unwrap_err();
        assert!(diags.iter().any(|d| d.code == "E0100"), "{diags:?}");
    }

    #[test]
    fn array_attributes_and_export_are_errors() {
        let diags = parse("#[load] var a: [int; 2];").unwrap_err();
        assert!(diags.iter().any(|d| d.code == "E0100"), "{diags:?}");
        let diags = parse("export var a: [int; 2];").unwrap_err();
        assert!(diags.iter().any(|d| d.code == "E0100"), "{diags:?}");
    }

    #[test]
    fn deeply_nested_array_indexes_are_e0103() {
        let nested = format!(
            "fn f() {{ let x = {}0{}; }}",
            "a[".repeat(300),
            "]".repeat(300)
        );
        let diags = parse(&nested).unwrap_err();
        assert_eq!(diags[0].code, "E0103");
        assert_eq!(diags[0].message, "nesting too deep");
    }

    #[test]
    fn call_recovery_keeps_braces() {
        let tokens = lex(FileId(0), "fn f() { g(}\nfn h() {}").expect("lexes");
        let mut next = 0;
        let mut parser = Parser::new(FileId(0), &tokens, &mut next);
        let mut items = Vec::new();
        while !parser.at_eof() {
            let before = parser.pos;
            if let Some(item) = parser.parse_item() {
                items.push(item);
            }
            if parser.pos == before {
                parser.advance();
            }
        }
        assert!(!parser.diags.is_empty());
        assert!(
            items
                .iter()
                .any(|item| matches!(item, Item::Fn(f) if f.name.name == "h")),
            "expected fn item `h`, got {items:?}"
        );
    }
}
