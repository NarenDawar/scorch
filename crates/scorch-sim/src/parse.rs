use crate::cmd::{
    Cmd, CmpKind, Cond, DataOp, ExecPart, Holder, OpKind, Range, ResLoc, normalize_resloc,
};
use crate::nbt::{Path, parse_path, parse_snbt};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub msg: String,
}

impl ParseError {
    fn new(msg: impl Into<String>) -> Self {
        Self { msg: msg.into() }
    }
}

struct Tok<'a> {
    text: &'a str,
    start: usize,
}

fn tokenize(s: &str) -> Vec<Tok<'_>> {
    let mut toks = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        toks.push(Tok {
            text: &s[start..i],
            start,
        });
    }
    toks
}

fn holder(name: &str, obj: &str) -> Holder {
    Holder {
        name: name.to_string(),
        obj: obj.to_string(),
    }
}

fn parse_i32(s: &str) -> Result<i32, ParseError> {
    s.parse::<i32>()
        .map_err(|_| ParseError::new(format!("invalid integer `{s}`")))
}

pub fn parse_line(line: &str) -> Result<Option<Cmd>, ParseError> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Ok(None);
    }
    if line.starts_with('$') {
        return Err(ParseError::new("macro lines are not supported"));
    }
    let toks = tokenize(line);
    let first = toks
        .first()
        .ok_or_else(|| ParseError::new("empty command"))?
        .text;
    let cmd = match first {
        "scoreboard" => parse_scoreboard(&toks)?,
        "function" => parse_function(&toks)?,
        "data" => parse_data(line, &toks)?,
        "execute" => parse_execute(line, &toks)?,
        "return" => parse_return(line, &toks)?,
        _ => Cmd::Raw(line.to_string()),
    };
    Ok(Some(cmd))
}

fn parse_scoreboard(toks: &[Tok<'_>]) -> Result<Cmd, ParseError> {
    let sub = toks
        .get(1)
        .ok_or_else(|| ParseError::new("incomplete scoreboard command"))?
        .text;
    if sub == "objectives" {
        let action = toks
            .get(2)
            .ok_or_else(|| ParseError::new("incomplete scoreboard objectives command"))?
            .text;
        if action != "add" {
            return Err(ParseError::new(format!(
                "unsupported scoreboard objectives action `{action}`"
            )));
        }
        if toks.len() != 5 {
            return Err(ParseError::new(
                "expected `scoreboard objectives add <name> <criterion>`",
            ));
        }
        return Ok(Cmd::ObjectiveAdd(toks[3].text.to_string()));
    }
    if sub != "players" {
        return Err(ParseError::new(format!(
            "unsupported scoreboard subcommand `{sub}`"
        )));
    }
    let action = toks
        .get(2)
        .ok_or_else(|| ParseError::new("incomplete scoreboard players command"))?
        .text;
    match action {
        "set" | "add" | "remove" => {
            if toks.len() != 6 {
                return Err(ParseError::new(
                    "expected `scoreboard players <set|add|remove> <holder> <obj> <n>`",
                ));
            }
            let h = holder(toks[3].text, toks[4].text);
            let amount = parse_i32(toks[5].text)?;
            if action == "set" {
                Ok(Cmd::Set(h, amount))
            } else if amount < 0 {
                Err(ParseError::new("negative add/remove amount"))
            } else if action == "add" {
                Ok(Cmd::Add(h, amount))
            } else {
                Ok(Cmd::Remove(h, amount))
            }
        }
        "get" => {
            if toks.len() != 5 {
                return Err(ParseError::new(
                    "expected `scoreboard players get <holder> <obj>`",
                ));
            }
            Ok(Cmd::Get(holder(toks[3].text, toks[4].text)))
        }
        "operation" => {
            if toks.len() != 8 {
                return Err(ParseError::new(
                    "expected `scoreboard players operation <holder> <obj> <op> <holder> <obj>`",
                ));
            }
            let target = holder(toks[3].text, toks[4].text);
            let op = parse_op(toks[5].text)?;
            let source = holder(toks[6].text, toks[7].text);
            Ok(Cmd::Op(target, op, source))
        }
        _ => Err(ParseError::new(format!(
            "unsupported scoreboard players action `{action}`"
        ))),
    }
}

fn parse_op(s: &str) -> Result<OpKind, ParseError> {
    match s {
        "=" => Ok(OpKind::Assign),
        "+=" => Ok(OpKind::Add),
        "-=" => Ok(OpKind::Sub),
        "*=" => Ok(OpKind::Mul),
        "/=" => Ok(OpKind::Div),
        "%=" => Ok(OpKind::Mod),
        "<" => Ok(OpKind::Min),
        ">" => Ok(OpKind::Max),
        "><" => Ok(OpKind::Swap),
        _ => Err(ParseError::new(format!("invalid operation `{s}`"))),
    }
}

fn parse_cmp(s: &str) -> Result<CmpKind, ParseError> {
    match s {
        "<" => Ok(CmpKind::Lt),
        "<=" => Ok(CmpKind::Le),
        "=" => Ok(CmpKind::Eq),
        ">=" => Ok(CmpKind::Ge),
        ">" => Ok(CmpKind::Gt),
        _ => Err(ParseError::new(format!("invalid comparison `{s}`"))),
    }
}

fn parse_range(s: &str) -> Result<Range, ParseError> {
    if let Some((lo, hi)) = s.split_once("..") {
        let min = if lo.is_empty() {
            None
        } else {
            Some(parse_i32(lo)?)
        };
        let max = if hi.is_empty() {
            None
        } else {
            Some(parse_i32(hi)?)
        };
        Ok(Range { min, max })
    } else {
        let v = parse_i32(s)?;
        Ok(Range {
            min: Some(v),
            max: Some(v),
        })
    }
}

fn parse_path_token(token: &str) -> Result<Path, ParseError> {
    parse_path(token).map_err(ParseError::new)
}

fn parse_function(toks: &[Tok<'_>]) -> Result<Cmd, ParseError> {
    if toks.len() >= 3 && toks[2].text == "with" {
        if toks.len() < 5 || toks[3].text != "storage" {
            return Err(ParseError::new(
                "expected `function <namespace:path> with storage <id> [<path>]`",
            ));
        }
        let arg = toks[1].text;
        if arg.starts_with('#') {
            return Err(ParseError::new("function tags cannot take storage arguments"));
        }
        if toks.len() > 6 {
            return Err(ParseError::new(
                "expected `function <namespace:path> with storage <id> [<path>]`",
            ));
        }
        let path = if toks.len() == 6 {
            Some(parse_path_token(toks[5].text)?)
        } else {
            None
        };
        return Ok(Cmd::FunctionWith {
            loc: ResLoc(normalize_resloc(arg)),
            storage: toks[4].text.to_string(),
            path,
        });
    }
    if toks.len() != 2 {
        return Err(ParseError::new("expected `function <namespace:path>`"));
    }
    let arg = toks[1].text;
    if let Some(tag) = arg.strip_prefix('#') {
        Ok(Cmd::FunctionTag(ResLoc(normalize_resloc(tag))))
    } else {
        Ok(Cmd::Function(ResLoc(normalize_resloc(arg))))
    }
}

fn parse_data(line: &str, toks: &[Tok<'_>]) -> Result<Cmd, ParseError> {
    let action = toks
        .get(1)
        .ok_or_else(|| ParseError::new("incomplete data command"))?
        .text;
    match action {
        "modify" => {
            if toks.len() == 10
                && toks[2].text == "storage"
                && toks[5].text == "set"
                && toks[6].text == "from"
                && toks[7].text == "storage"
            {
                return Ok(Cmd::DataCopy {
                    storage: toks[3].text.to_string(),
                    path: parse_path_token(toks[4].text)?,
                    from_storage: toks[8].text.to_string(),
                    from_path: parse_path_token(toks[9].text)?,
                });
            }
            if toks.len() < 8
                || toks.get(2).is_none_or(|t| t.text != "storage")
                || toks.get(6).is_none_or(|t| t.text != "value")
            {
                return Err(ParseError::new(
                    "expected `data modify storage <id> <path> <set|append> value <snbt>`",
                ));
            }
            let op = match toks[5].text {
                "set" => DataOp::Set,
                "append" => DataOp::Append,
                other => {
                    return Err(ParseError::new(format!(
                        "unsupported data modify operation `{other}`"
                    )));
                }
            };
            let value_text = line[toks[7].start..].trim();
            let value = parse_snbt(value_text).map_err(ParseError::new)?;
            Ok(Cmd::DataModify {
                storage: toks[3].text.to_string(),
                path: parse_path_token(toks[4].text)?,
                op,
                value,
            })
        }
        "remove" | "get" => {
            if toks.len() != 5 || toks[2].text != "storage" {
                return Err(ParseError::new(format!(
                    "expected `data {action} storage <id> <path>`"
                )));
            }
            let storage = toks[3].text.to_string();
            let path = parse_path_token(toks[4].text)?;
            if action == "remove" {
                Ok(Cmd::DataRemove { storage, path })
            } else {
                Ok(Cmd::DataGet { storage, path })
            }
        }
        "merge" => Ok(Cmd::Raw(line.to_string())),
        other => Err(ParseError::new(format!(
            "unsupported data subcommand `{other}`"
        ))),
    }
}

fn parse_return(line: &str, toks: &[Tok<'_>]) -> Result<Cmd, ParseError> {
    if toks.len() == 1 {
        return Ok(Cmd::Return(0));
    }
    match toks[1].text {
        "fail" => {
            if toks.len() != 2 {
                return Err(ParseError::new("`return fail` takes no arguments"));
            }
            Ok(Cmd::ReturnFail)
        }
        "run" => {
            if toks.len() < 3 {
                return Err(ParseError::new("`return run` needs a command"));
            }
            let rest = &line[toks[2].start..];
            let cmd = parse_line(rest)?
                .ok_or_else(|| ParseError::new("`return run` needs a command"))?;
            Ok(Cmd::ReturnRun(Box::new(cmd)))
        }
        value => {
            if toks.len() != 2 {
                return Err(ParseError::new("invalid `return` arguments"));
            }
            Ok(Cmd::Return(parse_i32(value)?))
        }
    }
}

fn parse_score_cond(toks: &[Tok<'_>], i: &mut usize) -> Result<Cond, ParseError> {
    let base = *i;
    let h_name = toks
        .get(base + 1)
        .ok_or_else(|| ParseError::new("incomplete score condition"))?
        .text;
    let h_obj = toks
        .get(base + 2)
        .ok_or_else(|| ParseError::new("incomplete score condition"))?
        .text;
    let target = holder(h_name, h_obj);
    let op = toks
        .get(base + 3)
        .ok_or_else(|| ParseError::new("incomplete score condition"))?
        .text;
    if op == "matches" {
        let range_tok = toks
            .get(base + 4)
            .ok_or_else(|| ParseError::new("incomplete matches range"))?
            .text;
        *i = base + 5;
        Ok(Cond::ScoreMatches(target, parse_range(range_tok)?))
    } else {
        let cmp = parse_cmp(op)?;
        let other_name = toks
            .get(base + 4)
            .ok_or_else(|| ParseError::new("incomplete score comparison"))?
            .text;
        let other_obj = toks
            .get(base + 5)
            .ok_or_else(|| ParseError::new("incomplete score comparison"))?
            .text;
        *i = base + 6;
        Ok(Cond::ScoreCmp(target, cmp, holder(other_name, other_obj)))
    }
}

fn parse_execute(line: &str, toks: &[Tok<'_>]) -> Result<Cmd, ParseError> {
    let mut parts = Vec::new();
    let mut run = None;
    let mut i = 1;
    while i < toks.len() {
        match toks[i].text {
            "run" => {
                if i + 1 >= toks.len() {
                    return Err(ParseError::new("`execute run` needs a command"));
                }
                let rest = &line[toks[i + 1].start..];
                let cmd = parse_line(rest)?
                    .ok_or_else(|| ParseError::new("`execute run` needs a command"))?;
                run = Some(Box::new(cmd));
                i = toks.len();
            }
            "if" | "unless" => {
                let unless = toks[i].text == "unless";
                i += 1;
                if i >= toks.len() {
                    return Err(ParseError::new("`execute if/unless` needs a condition"));
                }
                if toks[i].text == "score" {
                    let cond = parse_score_cond(toks, &mut i)?;
                    parts.push(if unless {
                        ExecPart::Unless(cond)
                    } else {
                        ExecPart::If(cond)
                    });
                } else {
                    let start = toks[i].start;
                    let mut j = i;
                    while j < toks.len() && toks[j].text != "run" {
                        j += 1;
                    }
                    let end = if j < toks.len() {
                        toks[j].start
                    } else {
                        line.len()
                    };
                    let raw = line[start..end].trim_end().to_string();
                    if raw.is_empty() {
                        return Err(ParseError::new("empty execute condition"));
                    }
                    let cond = Cond::Raw(raw);
                    parts.push(if unless {
                        ExecPart::Unless(cond)
                    } else {
                        ExecPart::If(cond)
                    });
                    i = j;
                }
            }
            "store" => {
                if i + 4 >= toks.len() {
                    return Err(ParseError::new("incomplete `execute store`"));
                }
                let kind = toks[i + 1].text;
                let target = toks[i + 2].text;
                if target == "storage" {
                    if kind != "result" {
                        return Err(ParseError::new(
                            "only `execute store result storage` is supported",
                        ));
                    }
                    if i + 6 >= toks.len()
                        || toks[i + 5].text != "int"
                        || toks[i + 6].text != "1"
                    {
                        return Err(ParseError::new(
                            "expected `execute store result storage <id> <path> int 1`",
                        ));
                    }
                    parts.push(ExecPart::StoreResultStorage {
                        storage: toks[i + 3].text.to_string(),
                        path: parse_path_token(toks[i + 4].text)?,
                    });
                    i += 7;
                    continue;
                }
                if target != "score" {
                    return Err(ParseError::new(
                        "only `execute store <result|success> score` or `store result storage` is supported",
                    ));
                }
                let h = holder(toks[i + 3].text, toks[i + 4].text);
                match kind {
                    "result" => parts.push(ExecPart::StoreResult(h)),
                    "success" => parts.push(ExecPart::StoreSuccess(h)),
                    _ => {
                        return Err(ParseError::new(format!(
                            "invalid execute store kind `{kind}`"
                        )));
                    }
                }
                i += 5;
            }
            other => {
                return Err(ParseError::new(format!(
                    "unsupported execute option `{other}`"
                )));
            }
        }
    }
    Ok(Cmd::Execute(parts, run))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(name: &str, obj: &str) -> Holder {
        holder(name, obj)
    }

    #[test]
    fn parses_operation() {
        assert_eq!(
            parse_line("scoreboard players operation $a __d += $b __d").unwrap(),
            Some(Cmd::Op(h("$a", "__d"), OpKind::Add, h("$b", "__d")))
        );
    }

    #[test]
    fn parses_execute_chain() {
        let c = parse_line(
            "execute if score $i __d matches ..9 unless score $a __d = $b __d run function d:__/f0/b1",
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            c,
            Cmd::Execute(
                vec![
                    ExecPart::If(Cond::ScoreMatches(
                        h("$i", "__d"),
                        Range {
                            min: None,
                            max: Some(9)
                        }
                    )),
                    ExecPart::Unless(Cond::ScoreCmp(
                        h("$a", "__d"),
                        CmpKind::Eq,
                        h("$b", "__d")
                    )),
                ],
                Some(Box::new(Cmd::Function(ResLoc(
                    "d:__/f0/b1".into()
                ))))
            )
        );
    }

    #[test]
    fn store_success_with_raw_condition() {
        let c = parse_line("execute store success score $v __d if entity @s[tag=boss]")
            .unwrap()
            .unwrap();
        assert_eq!(
            c,
            Cmd::Execute(
                vec![
                    ExecPart::StoreSuccess(h("$v", "__d")),
                    ExecPart::If(Cond::Raw("entity @s[tag=boss]".into())),
                ],
                None
            )
        );
    }

    #[test]
    fn comments_blank_raw_and_macro() {
        assert_eq!(parse_line("# main.sco:3").unwrap(), None);
        assert_eq!(parse_line("   ").unwrap(), None);
        assert_eq!(
            parse_line("say hi").unwrap(),
            Some(Cmd::Raw("say hi".into()))
        );
        assert!(parse_line("$say $(x)").is_err());
    }

    #[test]
    fn matches_ranges() {
        let cases = [
            (
                "5",
                Range {
                    min: Some(5),
                    max: Some(5),
                },
            ),
            (
                "5..",
                Range {
                    min: Some(5),
                    max: None,
                },
            ),
            (
                "..-3",
                Range {
                    min: None,
                    max: Some(-3),
                },
            ),
            (
                "-2..7",
                Range {
                    min: Some(-2),
                    max: Some(7),
                },
            ),
        ];
        for (text, range) in cases {
            let line = format!("execute if score $a __d matches {text}");
            let c = parse_line(&line).unwrap().unwrap();
            assert_eq!(
                c,
                Cmd::Execute(
                    vec![ExecPart::If(Cond::ScoreMatches(h("$a", "__d"), range))],
                    None
                )
            );
        }
    }

    #[test]
    fn return_forms() {
        assert_eq!(
            parse_line("return 0").unwrap(),
            Some(Cmd::Return(0))
        );
        assert_eq!(
            parse_line("return fail").unwrap(),
            Some(Cmd::ReturnFail)
        );
        assert_eq!(
            parse_line("return run function d:x").unwrap(),
            Some(Cmd::ReturnRun(Box::new(Cmd::Function(ResLoc(
                "d:x".into()
            )))))
        );
    }

    #[test]
    fn negative_add_is_parse_error() {
        assert!(parse_line("scoreboard players add $a v -1").is_err());
    }

    #[test]
    fn parses_array_element_holder() {
        assert_eq!(
            parse_line("scoreboard players operation $d __d = $a.x.-5 __d")
                .unwrap(),
            Some(Cmd::Op(
                h("$d", "__d"),
                OpKind::Assign,
                h("$a.x.-5", "__d")
            ))
        );
    }
}
