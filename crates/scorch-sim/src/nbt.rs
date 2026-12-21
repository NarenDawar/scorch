use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Nbt {
    Int(i32),
    Str(String),
    Compound(BTreeMap<String, Nbt>),
    List(Vec<Nbt>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub key: String,
    pub index: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path(pub Vec<Segment>);

pub fn parse_path(s: &str) -> Result<Path, String> {
    if s.is_empty() {
        return Err("empty path".into());
    }
    let mut segments = Vec::new();
    for raw in s.split('.') {
        if raw.is_empty() {
            return Err(format!("invalid path `{s}`"));
        }
        let (key, index) = match raw.split_once('[') {
            None => (raw, None),
            Some((key, rest)) => {
                let inner = rest
                    .strip_suffix(']')
                    .ok_or_else(|| format!("invalid path segment `{raw}`"))?;
                if inner.is_empty() || inner.contains('[') || inner.contains(']') {
                    return Err(format!("invalid path segment `{raw}`"));
                }
                let index = inner
                    .parse::<i32>()
                    .map_err(|_| format!("invalid list index `{inner}`"))?;
                (key, Some(index))
            }
        };
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(format!("invalid path key `{key}`"));
        }
        segments.push(Segment {
            key: key.to_string(),
            index,
        });
    }
    Ok(Path(segments))
}

fn resolve_index(index: i32, len: usize) -> Option<usize> {
    let len_i = len as i64;
    let idx = if index < 0 {
        len_i + index as i64
    } else {
        index as i64
    };
    if idx < 0 || idx >= len_i {
        None
    } else {
        Some(idx as usize)
    }
}

pub fn get<'a>(root: &'a Nbt, path: &Path) -> Result<&'a Nbt, String> {
    let mut cur = root;
    for seg in &path.0 {
        let Nbt::Compound(map) = cur else {
            return Err(format!("expected compound before key `{}`", seg.key));
        };
        let child = map
            .get(&seg.key)
            .ok_or_else(|| format!("missing key `{}`", seg.key))?;
        cur = match seg.index {
            None => child,
            Some(index) => {
                let Nbt::List(list) = child else {
                    return Err(format!("key `{}` is not a list", seg.key));
                };
                let idx = resolve_index(index, list.len()).ok_or_else(|| {
                    format!("list index {index} out of range for `{}`", seg.key)
                })?;
                &list[idx]
            }
        };
    }
    Ok(cur)
}

pub fn set(root: &mut Nbt, path: &Path, value: Nbt) -> Result<(), String> {
    let segments = &path.0;
    if segments.is_empty() {
        *root = value;
        return Ok(());
    }
    set_in(root, segments, value)
}

fn set_in(cur: &mut Nbt, segments: &[Segment], value: Nbt) -> Result<(), String> {
    let seg = &segments[0];
    let Nbt::Compound(map) = cur else {
        return Err(format!("expected compound before key `{}`", seg.key));
    };
    if segments.len() == 1 {
        return match seg.index {
            None => {
                map.insert(seg.key.clone(), value);
                Ok(())
            }
            Some(index) => {
                let target = map
                    .get_mut(&seg.key)
                    .ok_or_else(|| format!("missing key `{}`", seg.key))?;
                let Nbt::List(list) = target else {
                    return Err(format!("key `{}` is not a list", seg.key));
                };
                let idx = resolve_index(index, list.len()).ok_or_else(|| {
                    format!("list index {index} out of range for `{}`", seg.key)
                })?;
                list[idx] = value;
                Ok(())
            }
        };
    }
    match seg.index {
        None => {
            let child = map
                .entry(seg.key.clone())
                .or_insert_with(|| Nbt::Compound(BTreeMap::new()));
            set_in(child, &segments[1..], value)
        }
        Some(index) => {
            let target = map
                .get_mut(&seg.key)
                .ok_or_else(|| format!("missing key `{}`", seg.key))?;
            let Nbt::List(list) = target else {
                return Err(format!("key `{}` is not a list", seg.key));
            };
            let idx = resolve_index(index, list.len()).ok_or_else(|| {
                format!("list index {index} out of range for `{}`", seg.key)
            })?;
            set_in(&mut list[idx], &segments[1..], value)
        }
    }
}

pub fn append(root: &mut Nbt, path: &Path, value: Nbt) -> Result<(), String> {
    let segments = &path.0;
    if segments.is_empty() {
        return Err("cannot append to root storage".into());
    }
    append_in(root, segments, value)
}

fn append_in(cur: &mut Nbt, segments: &[Segment], value: Nbt) -> Result<(), String> {
    let seg = &segments[0];
    let Nbt::Compound(map) = cur else {
        return Err(format!("expected compound before key `{}`", seg.key));
    };
    if segments.len() == 1 {
        return match seg.index {
            None => match map.get_mut(&seg.key) {
                None => {
                    map.insert(seg.key.clone(), Nbt::List(vec![value]));
                    Ok(())
                }
                Some(Nbt::List(list)) => {
                    list.push(value);
                    Ok(())
                }
                Some(_) => Err(format!("key `{}` is not a list", seg.key)),
            },
            Some(index) => {
                let target = map
                    .get_mut(&seg.key)
                    .ok_or_else(|| format!("missing key `{}`", seg.key))?;
                let Nbt::List(list) = target else {
                    return Err(format!("key `{}` is not a list", seg.key));
                };
                let idx = resolve_index(index, list.len()).ok_or_else(|| {
                    format!("list index {index} out of range for `{}`", seg.key)
                })?;
                match &mut list[idx] {
                    Nbt::List(inner) => {
                        inner.push(value);
                        Ok(())
                    }
                    _ => Err(format!("key `{}` is not a list", seg.key)),
                }
            }
        };
    }
    match seg.index {
        None => {
            let child = map
                .entry(seg.key.clone())
                .or_insert_with(|| Nbt::Compound(BTreeMap::new()));
            append_in(child, &segments[1..], value)
        }
        Some(index) => {
            let target = map
                .get_mut(&seg.key)
                .ok_or_else(|| format!("missing key `{}`", seg.key))?;
            let Nbt::List(list) = target else {
                return Err(format!("key `{}` is not a list", seg.key));
            };
            let idx = resolve_index(index, list.len()).ok_or_else(|| {
                format!("list index {index} out of range for `{}`", seg.key)
            })?;
            append_in(&mut list[idx], &segments[1..], value)
        }
    }
}

pub fn remove(root: &mut Nbt, path: &Path) -> bool {
    remove_in(root, &path.0)
}

fn remove_in(cur: &mut Nbt, segments: &[Segment]) -> bool {
    let Some((seg, rest)) = segments.split_first() else {
        return false;
    };
    let Nbt::Compound(map) = cur else {
        return false;
    };
    if rest.is_empty() {
        return match seg.index {
            None => map.remove(&seg.key).is_some(),
            Some(index) => {
                let Some(Nbt::List(list)) = map.get_mut(&seg.key) else {
                    return false;
                };
                let Some(idx) = resolve_index(index, list.len()) else {
                    return false;
                };
                list.remove(idx);
                true
            }
        };
    }
    match seg.index {
        None => match map.get_mut(&seg.key) {
            Some(child) => remove_in(child, rest),
            None => false,
        },
        Some(index) => {
            let Some(Nbt::List(list)) = map.get_mut(&seg.key) else {
                return false;
            };
            let Some(idx) = resolve_index(index, list.len()) else {
                return false;
            };
            remove_in(&mut list[idx], rest)
        }
    }
}

pub fn parse_snbt(s: &str) -> Result<Nbt, String> {
    let mut parser = SnbtParser { s, pos: 0 };
    parser.skip_ws();
    let value = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos != parser.s.len() {
        return Err(format!("unexpected trailing text in SNBT `{s}`"));
    }
    Ok(value)
}

struct SnbtParser<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> SnbtParser<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.pos..]
    }

    fn peek(&self) -> Option<u8> {
        self.s.as_bytes().get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        if self.peek() == Some(byte) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!("expected `{}` in SNBT", byte as char))
        }
    }

    fn parse_value(&mut self) -> Result<Nbt, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_compound(),
            Some(b'[') => self.parse_list(),
            Some(b'"') => self.parse_string(),
            Some(b'-') | Some(b'0'..=b'9') => self.parse_int(),
            Some(b) => Err(format!("unexpected `{}` in SNBT", b as char)),
            None => Err("unexpected end of SNBT".into()),
        }
    }

    fn parse_compound(&mut self) -> Result<Nbt, String> {
        self.expect(b'{')?;
        let mut map = BTreeMap::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Ok(Nbt::Compound(map));
            }
            let key = self.parse_key()?;
            self.skip_ws();
            self.expect(b':')?;
            let value = self.parse_value()?;
            map.insert(key, value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Nbt::Compound(map));
                }
                _ => return Err("expected `,` or `}` in SNBT compound".into()),
            }
        }
    }

    fn parse_key(&mut self) -> Result<String, String> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err("expected compound key in SNBT".into());
        }
        Ok(self.s[start..self.pos].to_string())
    }

    fn parse_list(&mut self) -> Result<Nbt, String> {
        self.expect(b'[')?;
        let mut list = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(Nbt::List(list));
            }
            list.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Nbt::List(list));
                }
                _ => return Err("expected `,` or `]` in SNBT list".into()),
            }
        }
    }

    fn parse_string(&mut self) -> Result<Nbt, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        while let Some(b) = self.peek() {
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(Nbt::Str(out));
                }
                b'\\' => {
                    self.pos += 1;
                    let esc = self
                        .peek()
                        .ok_or_else(|| "unterminated escape in SNBT string".to_string())?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        other => {
                            return Err(format!(
                                "unsupported escape `\\{}` in SNBT string",
                                other as char
                            ));
                        }
                    }
                }
                _ => {
                    let ch = self.rest()
                        .chars()
                        .next()
                        .ok_or_else(|| "invalid UTF-8 in SNBT string".to_string())?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
        Err("unterminated SNBT string".into())
    }

    fn parse_int(&mut self) -> Result<Nbt, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == digits_start {
            return Err("invalid int literal in SNBT".into());
        }
        let text = &self.s[start..self.pos];
        text.parse::<i32>()
            .map(Nbt::Int)
            .map_err(|_| format!("invalid int literal `{text}` in SNBT"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_paths_and_snbt() {
        let path = parse_path("s[-1].h0").unwrap();
        assert_eq!(
            path,
            Path(vec![
                Segment {
                    key: "s".into(),
                    index: Some(-1)
                },
                Segment {
                    key: "h0".into(),
                    index: None
                }
            ])
        );
        assert!(parse_path("a..b").is_err());
        assert!(parse_path("a[x]").is_err());
        assert!(parse_path("$a").is_err());

        let value = parse_snbt(r#"{h:"mc_neg", v:-7, xs:[{},1]}"#).unwrap();
        let Nbt::Compound(map) = value else {
            panic!("expected compound");
        };
        assert_eq!(map.get("h"), Some(&Nbt::Str("mc_neg".into())));
        assert_eq!(map.get("v"), Some(&Nbt::Int(-7)));
        assert!(parse_snbt("1 2").is_err());
        assert!(parse_snbt("foo").is_err());
    }
}
