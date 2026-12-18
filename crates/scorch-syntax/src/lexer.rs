use crate::diag::Diagnostic;
use crate::span::{FileId, Span};
use crate::token::{Token, TokenKind};

pub fn lex(file: FileId, src: &str) -> Result<Vec<Token>, Diagnostic> {
    let bytes = src.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied();

        match b {
            b' ' | b'\t' | b'\r' | b'\n' => {
                i += 1;
            }
            b'/' if next == Some(b'/') => {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if next == Some(b'*') => {
                let start = i;
                i += 2;
                let mut depth = 1u32;
                while i < bytes.len() && depth > 0 {
                    if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                if depth > 0 {
                    return Err(error(
                        "E0002",
                        "unterminated block comment",
                        Span {
                            file,
                            start: start as u32,
                            end: bytes.len() as u32,
                        },
                    ));
                }
            }
            b'"' => {
                let start = i;
                i += 1;
                let mut value = String::new();
                let mut closed = false;
                while i < bytes.len() {
                    match bytes[i] {
                        b'"' => {
                            i += 1;
                            closed = true;
                            break;
                        }
                        b'\\' => {
                            if i + 1 >= bytes.len() {
                                return Err(error(
                                    "E0002",
                                    "unterminated string literal",
                                    Span {
                                        file,
                                        start: start as u32,
                                        end: bytes.len() as u32,
                                    },
                                ));
                            }
                            let esc = bytes[i + 1];
                            match esc {
                                b'"' => value.push('"'),
                                b'\\' => value.push('\\'),
                                b'n' => value.push('\n'),
                                _ => {
                                    return Err(error(
                                        "E0002",
                                        format!("unknown escape sequence `\\{}`", esc as char),
                                        Span {
                                            file,
                                            start: i as u32,
                                            end: (i + 2) as u32,
                                        },
                                    ));
                                }
                            }
                            i += 2;
                        }
                        _ => {
                            let ch = src[i..].chars().next().expect("valid UTF-8");
                            value.push(ch);
                            i += ch.len_utf8();
                        }
                    }
                }
                if !closed {
                    return Err(error(
                        "E0002",
                        "unterminated string literal",
                        Span {
                            file,
                            start: start as u32,
                            end: bytes.len() as u32,
                        },
                    ));
                }
                tokens.push(Token {
                    kind: TokenKind::Str(value),
                    span: Span {
                        file,
                        start: start as u32,
                        end: i as u32,
                    },
                });
            }
            b'0'..=b'9' => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                    i += 1;
                }
                let raw = &src[start..i];
                let digits: String = raw.chars().filter(|&c| c != '_').collect();
                let value = digits.parse::<u64>().unwrap_or(u64::MAX);
                if value > u32::MAX as u64 {
                    return Err(error(
                        "E0001",
                        format!("integer literal `{raw}` overflows 32 bits"),
                        Span {
                            file,
                            start: start as u32,
                            end: i as u32,
                        },
                    ));
                }
                tokens.push(Token {
                    kind: TokenKind::Int(value),
                    span: Span {
                        file,
                        start: start as u32,
                        end: i as u32,
                    },
                });
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let text = &src[start..i];
                let kind = match text {
                    "fn" => TokenKind::Fn,
                    "export" => TokenKind::Export,
                    "let" => TokenKind::Let,
                    "var" => TokenKind::Var,
                    "const" => TokenKind::Const,
                    "if" => TokenKind::If,
                    "else" => TokenKind::Else,
                    "while" => TokenKind::While,
                    "for" => TokenKind::For,
                    "in" => TokenKind::In,
                    "break" => TokenKind::Break,
                    "continue" => TokenKind::Continue,
                    "return" => TokenKind::Return,
                    "true" => TokenKind::True,
                    "false" => TokenKind::False,
                    _ => TokenKind::Ident(text.to_string()),
                };
                tokens.push(Token {
                    kind,
                    span: Span {
                        file,
                        start: start as u32,
                        end: i as u32,
                    },
                });
            }
            _ => {
                let rest = &src[i..];
                let (kind, len) = if rest.starts_with("..=") {
                    (TokenKind::DotDotEq, 3)
                } else if rest.starts_with("..") {
                    (TokenKind::DotDot, 2)
                } else if rest.starts_with("->") {
                    (TokenKind::Arrow, 2)
                } else if rest.starts_with("==") {
                    (TokenKind::EqEq, 2)
                } else if rest.starts_with("!=") {
                    (TokenKind::BangEq, 2)
                } else if rest.starts_with("<=") {
                    (TokenKind::Le, 2)
                } else if rest.starts_with(">=") {
                    (TokenKind::Ge, 2)
                } else if rest.starts_with("&&") {
                    (TokenKind::AmpAmp, 2)
                } else if rest.starts_with("||") {
                    (TokenKind::PipePipe, 2)
                } else if rest.starts_with("+=") {
                    (TokenKind::PlusEq, 2)
                } else if rest.starts_with("-=") {
                    (TokenKind::MinusEq, 2)
                } else if rest.starts_with("*=") {
                    (TokenKind::StarEq, 2)
                } else if rest.starts_with("/=") {
                    (TokenKind::SlashEq, 2)
                } else if rest.starts_with("%=") {
                    (TokenKind::PercentEq, 2)
                } else {
                    match b {
                        b'(' => (TokenKind::LParen, 1),
                        b')' => (TokenKind::RParen, 1),
                        b'{' => (TokenKind::LBrace, 1),
                        b'}' => (TokenKind::RBrace, 1),
                        b'[' => (TokenKind::LBracket, 1),
                        b']' => (TokenKind::RBracket, 1),
                        b',' => (TokenKind::Comma, 1),
                        b';' => (TokenKind::Semi, 1),
                        b':' => (TokenKind::Colon, 1),
                        b'=' => (TokenKind::Eq, 1),
                        b'+' => (TokenKind::Plus, 1),
                        b'-' => (TokenKind::Minus, 1),
                        b'*' => (TokenKind::Star, 1),
                        b'/' => (TokenKind::Slash, 1),
                        b'%' => (TokenKind::Percent, 1),
                        b'<' => (TokenKind::Lt, 1),
                        b'>' => (TokenKind::Gt, 1),
                        b'!' => (TokenKind::Bang, 1),
                        b'#' => (TokenKind::Hash, 1),
                        _ => {
                            let ch = rest.chars().next().expect("valid UTF-8");
                            let end = i + ch.len_utf8();
                            return Err(error(
                                "E0003",
                                format!("unexpected character `{ch}`"),
                                Span {
                                    file,
                                    start: i as u32,
                                    end: end as u32,
                                },
                            ));
                        }
                    }
                };
                tokens.push(Token {
                    kind,
                    span: Span {
                        file,
                        start: i as u32,
                        end: (i + len) as u32,
                    },
                });
                i += len;
            }
        }
    }

    tokens.push(Token {
        kind: TokenKind::Eof,
        span: Span {
            file,
            start: bytes.len() as u32,
            end: bytes.len() as u32,
        },
    });
    Ok(tokens)
}

fn error(code: &'static str, message: impl Into<String>, primary: Span) -> Diagnostic {
    Diagnostic {
        code,
        message: message.into(),
        primary,
        labels: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::span::Span;
    use crate::token::TokenKind::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        lex(FileId(0), src)
            .unwrap()
            .into_iter()
            .map(|t| t.kind)
            .collect()
    }

    #[test]
    fn lexes_function_header() {
        assert_eq!(
            kinds("export fn sum_squares(n: int) -> int {"),
            vec![
                Export,
                Fn,
                Ident("sum_squares".into()),
                LParen,
                Ident("n".into()),
                Colon,
                Ident("int".into()),
                RParen,
                Arrow,
                Ident("int".into()),
                LBrace,
                Eof,
            ]
        );
    }

    #[test]
    fn range_operators() {
        assert_eq!(kinds("0..n"), vec![Int(0), DotDot, Ident("n".into()), Eof]);
        assert_eq!(
            kinds("0..=n"),
            vec![Int(0), DotDotEq, Ident("n".into()), Eof]
        );
    }

    #[test]
    fn string_escapes() {
        assert_eq!(
            kinds(r#""a\"b\\c\nd""#),
            vec![Str("a\"b\\c\nd".into()), Eof]
        );
    }

    #[test]
    fn ints_with_underscores() {
        assert_eq!(kinds("1_000 42"), vec![Int(1_000), Int(42), Eof]);
    }

    #[test]
    fn nested_block_comment() {
        assert_eq!(
            kinds("a /* outer /* inner */ still */ b"),
            vec![Ident("a".into()), Ident("b".into()), Eof]
        );
    }

    #[test]
    fn error_codes() {
        let file = FileId(3);

        let e = lex(file, "4294967296").unwrap_err();
        assert_eq!(e.code, "E0001");
        assert_eq!(
            e.primary,
            Span {
                file,
                start: 0,
                end: 10
            }
        );

        let e = lex(file, "\"abc").unwrap_err();
        assert_eq!(e.code, "E0002");
        assert_eq!(
            e.primary,
            Span {
                file,
                start: 0,
                end: 4
            }
        );

        let e = lex(file, "a @ b").unwrap_err();
        assert_eq!(e.code, "E0003");
        assert_eq!(
            e.primary,
            Span {
                file,
                start: 2,
                end: 3
            }
        );
    }
}
