#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Lit(String),
    Name(String),
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn split(s: &str) -> Vec<Piece> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut lit = String::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(close) = s[i + 1..].find('}')
        {
            let end = i + 1 + close;
            let name = &s[i + 1..end];
            if valid_name(name) {
                if !lit.is_empty() {
                    out.push(Piece::Lit(std::mem::take(&mut lit)));
                }
                out.push(Piece::Name(name.to_string()));
                i = end + 1;
                continue;
            }
        }
        let ch = s[i..].chars().next().expect("valid char boundary");
        lit.push(ch);
        i += ch.len_utf8();
    }
    if !lit.is_empty() {
        out.push(Piece::Lit(lit));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(s: &str) -> Piece {
        Piece::Lit(s.to_string())
    }

    fn name(s: &str) -> Piece {
        Piece::Name(s.to_string())
    }

    #[test]
    fn splits_two_names() {
        assert_eq!(
            split("tp @s {x} 64 {z}"),
            vec![lit("tp @s "), name("x"), lit(" 64 "), name("z")]
        );
    }

    #[test]
    fn json_braces_stay_literal() {
        assert_eq!(
            split(r#"tellraw @a {"text":"hi"}"#),
            vec![lit(r#"tellraw @a {"text":"hi"}"#)]
        );
    }

    #[test]
    fn invalid_names_stay_literal() {
        for s in ["{Count:1b}", "{}", "{ x }", "{1x}"] {
            assert_eq!(split(s), vec![lit(s)]);
        }
    }

    #[test]
    fn adjacent_names() {
        assert_eq!(split("{a}{b}"), vec![name("a"), name("b")]);
    }

    #[test]
    fn unclosed_brace_stays_literal() {
        assert_eq!(split("x{y"), vec![lit("x{y")]);
    }
}
