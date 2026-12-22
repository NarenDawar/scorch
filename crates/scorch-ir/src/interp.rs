use std::collections::HashMap;

use scorch_sema::FuncId;
use scorch_sema::arith::{self, ArithOp};

use crate::ir::*;

pub struct Env {
    pub scores: HashMap<(String, String), i32>,
    pub stubs: HashMap<String, bool>,
    pub raw_log: Vec<String>,
    pub fuel: u64,
    pub arrays: Vec<Vec<i32>>,
}

impl Env {
    pub fn new(fuel: u64) -> Self {
        Self {
            scores: HashMap::new(),
            stubs: HashMap::new(),
            raw_log: Vec::new(),
            fuel,
            arrays: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterpError {
    OutOfFuel,
    UnstubbedTest(String),
    Unreachable,
    CallDepth,
    BadBounds,
}

const MAX_CALL_DEPTH: usize = 2000;

pub fn call(
    m: &Module,
    f: FuncId,
    args: &[i32],
    env: &mut Env,
) -> Result<Option<i32>, InterpError> {
    call_at(m, f, args, env, 1)
}

fn call_at(
    m: &Module,
    f: FuncId,
    args: &[i32],
    env: &mut Env,
    depth: usize,
) -> Result<Option<i32>, InterpError> {
    if depth > MAX_CALL_DEPTH {
        return Err(InterpError::CallDepth);
    }
    for i in env.arrays.len()..m.arrays.len() {
        env.arrays.push(vec![0; m.arrays[i].len as usize]);
    }
    let func = &m.funcs[f.0 as usize];
    let mut values = vec![0i32; func.value_types.len()];
    let entry = &func.blocks[0];
    for (param, &arg) in entry.params.iter().zip(args) {
        values[param.0 as usize] = arg;
    }
    let mut block_index = 0usize;
    loop {
        let block = &func.blocks[block_index];
        for inst in &block.insts {
            spend(env)?;
            match &inst.kind {
                InstKind::Iconst(n) => write(&mut values, inst.result, *n),
                InstKind::Binary(op, a, b) => {
                    let value = arith::apply(map_binop(*op), read(&values, *a), read(&values, *b));
                    write(&mut values, inst.result, value);
                }
                InstKind::Cmp(op, a, b) => {
                    let value = compare(*op, read(&values, *a), read(&values, *b));
                    write(&mut values, inst.result, value);
                }
                InstKind::Neg(a) => {
                    let value = read(&values, *a).wrapping_neg();
                    write(&mut values, inst.result, value);
                }
                InstKind::Not(a) => {
                    let value = 1 - read(&values, *a);
                    write(&mut values, inst.result, value);
                }
                InstKind::Copy(a) => {
                    let value = read(&values, *a);
                    write(&mut values, inst.result, value);
                }
                InstKind::Call(callee, call_args) => {
                    let bound: Vec<i32> = call_args.iter().map(|&a| read(&values, a)).collect();
                    let result = call_at(m, *callee, &bound, env, depth + 1)?;
                    write(&mut values, inst.result, result.unwrap_or(0));
                }
                InstKind::ScoreLoad { holder, obj } => {
                    let value = env
                        .scores
                        .get(&(holder.clone(), obj.clone()))
                        .copied()
                        .unwrap_or(0);
                    write(&mut values, inst.result, value);
                }
                InstKind::ScoreStore { holder, obj, value } => {
                    let v = read(&values, *value);
                    env.scores.insert((holder.clone(), obj.clone()), v);
                }
                InstKind::ArrayLoad {
                    array,
                    index,
                    in_bounds,
                } => {
                    let i = read(&values, *index);
                    let arr = &env.arrays[array.0 as usize];
                    let value = if i < 0 || i as usize >= arr.len() {
                        if *in_bounds {
                            return Err(InterpError::BadBounds);
                        }
                        0
                    } else {
                        arr[i as usize]
                    };
                    write(&mut values, inst.result, value);
                }
                InstKind::ArrayStore {
                    array,
                    index,
                    value,
                    in_bounds,
                } => {
                    let i = read(&values, *index);
                    let v = read(&values, *value);
                    let arr = &mut env.arrays[array.0 as usize];
                    if i < 0 || i as usize >= arr.len() {
                        if *in_bounds {
                            return Err(InterpError::BadBounds);
                        }
                    } else {
                        arr[i as usize] = v;
                    }
                }
                InstKind::RawCmd(parts) => {
                    let text = render_parts(parts, &values);
                    env.raw_log.push(text.clone());
                    apply_scoreboard_set(&text, env);
                }
                InstKind::RawTest(parts) => {
                    let text = render_parts(parts, &values);
                    let value = *env
                        .stubs
                        .get(&text)
                        .ok_or_else(|| InterpError::UnstubbedTest(text.clone()))?;
                    write(&mut values, inst.result, i32::from(value));
                }
            }
        }
        spend(env)?;
        match &block.term {
            Terminator::Jump(target) => {
                block_index = enter(&func.blocks, target, &mut values);
            }
            Terminator::Branch { cond, then, els } => {
                let taken = if read(&values, *cond) != 0 { then } else { els };
                block_index = enter(&func.blocks, taken, &mut values);
            }
            Terminator::Return(value) => {
                return Ok(value.map(|v| read(&values, v)));
            }
            Terminator::Unreachable => return Err(InterpError::Unreachable),
        }
    }
}

pub fn run_entry(m: &Module, f: FuncId, env: &mut Env) -> Result<Option<i32>, InterpError> {
    call(m, f, &[], env)
}

fn render_parts(parts: &[RawPart], values: &[i32]) -> String {
    let mut out = String::new();
    for part in parts {
        match part {
            RawPart::Lit(s) => out.push_str(s),
            RawPart::Val(v) => out.push_str(&read(values, *v).to_string()),
        }
    }
    out
}

fn apply_scoreboard_set(command: &str, env: &mut Env) {
    let parts: Vec<&str> = command.split_whitespace().collect();
    if let ["scoreboard", "players", "set", holder, obj, value] = parts.as_slice()
        && let Ok(value) = value.parse::<i32>()
    {
        env.scores
            .insert((holder.to_string(), obj.to_string()), value);
    }
}

fn spend(env: &mut Env) -> Result<(), InterpError> {
    if env.fuel == 0 {
        return Err(InterpError::OutOfFuel);
    }
    env.fuel -= 1;
    Ok(())
}

fn read(values: &[i32], value: Value) -> i32 {
    values[value.0 as usize]
}

fn write(values: &mut [i32], result: Option<Value>, value: i32) {
    if let Some(result) = result {
        values[result.0 as usize] = value;
    }
}

fn enter(blocks: &[Block], target: &BlockCall, values: &mut [i32]) -> usize {
    let args: Vec<i32> = target.args.iter().map(|&a| read(values, a)).collect();
    let block = &blocks[target.block.0 as usize];
    for (param, &arg) in block.params.iter().zip(&args) {
        values[param.0 as usize] = arg;
    }
    target.block.0 as usize
}

fn map_binop(op: BinOp) -> ArithOp {
    match op {
        BinOp::Add => ArithOp::Add,
        BinOp::Sub => ArithOp::Sub,
        BinOp::Mul => ArithOp::Mul,
        BinOp::Div => ArithOp::Div,
        BinOp::Rem => ArithOp::Rem,
        BinOp::Min => ArithOp::Min,
        BinOp::Max => ArithOp::Max,
    }
}

fn compare(op: CmpOp, a: i32, b: i32) -> i32 {
    let result = match op {
        CmpOp::Eq => a == b,
        CmpOp::Ne => a != b,
        CmpOp::Lt => a < b,
        CmpOp::Le => a <= b,
        CmpOp::Gt => a > b,
        CmpOp::Ge => a >= b,
    };
    i32::from(result)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use scorch_sema::{FuncId, analyze};
    use scorch_syntax::lexer;
    use scorch_syntax::parser;
    use scorch_syntax::span::FileId;

    use super::*;
    use crate::build::build_module;

    fn compile_src(src: &str) -> Module {
        let id = FileId(0);
        let tokens = lexer::lex(id, src).expect("lex");
        let mut next_id = 0u32;
        let file = parser::parse_file(id, &tokens, &mut next_id).expect("parse");
        let files = vec![file];
        let sema = analyze(&files).expect("sema");
        build_module(&files, &sema)
    }

    fn func_id(m: &Module, name: &str) -> FuncId {
        let index = m
            .funcs
            .iter()
            .position(|f| f.name == name)
            .unwrap_or_else(|| panic!("no function `{name}`"));
        FuncId(index as u32)
    }

    enum Action {
        Set(String, String, i32),
        Call(String),
        Check(String, String, i32),
    }

    #[derive(Default)]
    struct Spec {
        actions: Vec<Action>,
        expects: Vec<(String, String, i32)>,
        stubs: Vec<(String, bool)>,
        error: bool,
        sim_error: bool,
    }

    fn parse_score(value: &str, trimmed: &str) -> (String, String, i32) {
        let parts: Vec<&str> = value.split_whitespace().collect();
        assert_eq!(parts.len(), 4, "bad score header: {trimmed}");
        assert_eq!(parts[2], "=", "bad score header: {trimmed}");
        let n: i32 = parts[3].parse().expect("score value");
        (parts[0].to_string(), parts[1].to_string(), n)
    }

    fn parse_spec(text: &str) -> Spec {
        let mut spec = Spec::default();
        for line in text.lines() {
            let trimmed = line.trim();
            let Some(rest) = trimmed.strip_prefix("// ") else {
                continue;
            };
            if let Some(value) = rest.strip_prefix("call:") {
                spec.actions
                    .push(Action::Call(value.trim().to_string()));
            } else if let Some(value) = rest.strip_prefix("expect:") {
                spec.expects.push(parse_score(value, trimmed));
            } else if let Some(value) = rest.strip_prefix("set:") {
                let (holder, obj, n) = parse_score(value, trimmed);
                spec.actions.push(Action::Set(holder, obj, n));
            } else if let Some(value) = rest.strip_prefix("check:") {
                let (holder, obj, n) = parse_score(value, trimmed);
                spec.actions.push(Action::Check(holder, obj, n));
            } else if let Some(value) = rest.strip_prefix("stub:") {
                let (cond, flag) = value
                    .rsplit_once('=')
                    .unwrap_or_else(|| panic!("bad stub header: {trimmed}"));
                let flag = match flag.trim() {
                    "true" => true,
                    "false" => false,
                    other => panic!("bad stub value `{other}`: {trimmed}"),
                };
                spec.stubs.push((cond.trim().to_string(), flag));
            } else if rest.starts_with("error:") {
                spec.error = true;
            } else if rest.starts_with("sim-error:") {
                spec.sim_error = true;
            }
        }
        spec
    }

    fn run_program(path: &Path) {
        let text = fs::read_to_string(path).expect("read program");
        let spec = parse_spec(&text);
        if spec.error || spec.sim_error || (spec.actions.is_empty() && spec.expects.is_empty()) {
            return;
        }
        let module = compile_src(&text);
        let mut env = Env::new(10_000_000);
        for (cond, flag) in &spec.stubs {
            env.stubs.insert(cond.clone(), *flag);
        }
        for (index, func) in module.funcs.iter().enumerate() {
            if func.load {
                run_entry(&module, FuncId(index as u32), &mut env).unwrap_or_else(|err| {
                    panic!("{}: load `{}` failed: {err:?}", path.display(), func.name)
                });
            }
        }
        for action in &spec.actions {
            match action {
                Action::Set(holder, obj, n) => {
                    env.scores.insert((holder.clone(), obj.clone()), *n);
                }
                Action::Call(name) => {
                    let fid = func_id(&module, name);
                    let func = &module.funcs[fid.0 as usize];
                    let args: Vec<i32> = if func.export {
                        (0..func.blocks[0].params.len())
                            .map(|i| {
                                env.scores
                                    .get(&(format!("${name}.arg{i}"), "__t".to_string()))
                                    .copied()
                                    .unwrap_or(0)
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    let result = call(&module, fid, &args, &mut env).unwrap_or_else(|err| {
                        panic!("{}: call `{name}` failed: {err:?}", path.display())
                    });
                    if func.export && let Some(value) = result {
                        env.scores
                            .insert((format!("${name}.ret"), "__t".to_string()), value);
                    }
                }
                Action::Check(holder, obj, expected) => {
                    let actual = env.scores.get(&(holder.clone(), obj.clone())).copied();
                    assert_eq!(
                        actual,
                        Some(*expected),
                        "{}: expected {holder} {obj} = {expected}, got {actual:?}",
                        path.display()
                    );
                }
            }
        }
        for (holder, obj, expected) in &spec.expects {
            let actual = env.scores.get(&(holder.clone(), obj.clone())).copied();
            assert_eq!(
                actual,
                Some(*expected),
                "{}: expected {holder} {obj} = {expected}, got {actual:?}",
                path.display()
            );
        }
    }

    #[test]
    fn interp_e2e_programs() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("scorch-cli")
            .join("tests")
            .join("programs");
        let mut files: Vec<PathBuf> = fs::read_dir(&dir)
            .expect("read programs dir")
            .map(|entry| entry.expect("dir entry").path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("sco"))
            .collect();
        files.sort();
        assert!(!files.is_empty(), "no programs in {}", dir.display());
        for file in files {
            run_program(&file);
        }
    }

    #[test]
    fn interp_floor_division() {
        let src = r#"
fn div(a: int, b: int) -> int {
    return a / b;
}
fn rem(a: int, b: int) -> int {
    return a % b;
}
"#;
        let module = compile_src(src);
        let div = func_id(&module, "div");
        let rem = func_id(&module, "rem");
        let mut env = Env::new(1_000);
        assert_eq!(call(&module, div, &[-7, 2], &mut env), Ok(Some(-4)));
        assert_eq!(call(&module, div, &[7, -2], &mut env), Ok(Some(-4)));
        assert_eq!(call(&module, rem, &[-7, 2], &mut env), Ok(Some(1)));
        assert_eq!(call(&module, rem, &[7, -2], &mut env), Ok(Some(-1)));
    }

    #[test]
    fn interp_copy() {
        use crate::ir::{Block, BlockCall, Inst, Value};
        use crate::ir::{Function, InstKind, Module, Terminator};
        use scorch_sema::Ty;
        use scorch_syntax::span::{FileId, Span};

        let span = Span {
            file: FileId(0),
            start: 0,
            end: 0,
        };
        let module = Module {
            funcs: vec![Function {
                name: "copy".to_string(),
                export: false,
                tick: false,
                load: false,
                ret: Ty::Int,
                value_types: vec![Ty::Int, Ty::Int],
                blocks: vec![Block {
                    params: vec![Value(0)],
                    insts: vec![Inst {
                        result: Some(Value(1)),
                        kind: InstKind::Copy(Value(0)),
                        span,
                    }],
                    term: Terminator::Jump(BlockCall {
                        block: crate::ir::BlockId(1),
                        args: vec![Value(1)],
                    }),
                }, Block {
                    params: vec![Value(2)],
                    insts: Vec::new(),
                    term: Terminator::Return(Some(Value(2))),
                }],
            }],
            arrays: Vec::new(),
        };
        // Keep value_types aligned with the block param Value(2).
        let mut module = module;
        module.funcs[0].value_types.push(Ty::Int);
        let mut env = Env::new(100);
        assert_eq!(call(&module, FuncId(0), &[42], &mut env), Ok(Some(42)));
    }

    #[test]
    fn interp_out_of_fuel() {
        let src = r#"
fn spin() {
    while true {
    }
}
"#;
        let module = compile_src(src);
        let mut env = Env::new(100);
        assert_eq!(
            run_entry(&module, func_id(&module, "spin"), &mut env),
            Err(InterpError::OutOfFuel)
        );
    }

    #[test]
    fn interp_call_depth() {
        let handle = std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(|| {
                let src = r#"
fn spin(n: int) -> int {
    return spin(n + 1);
}
"#;
                let module = compile_src(src);
                let mut env = Env::new(10_000_000);
                run_entry(&module, func_id(&module, "spin"), &mut env)
            })
            .expect("spawn");
        assert_eq!(handle.join().expect("join"), Err(InterpError::CallDepth));
    }

    #[test]
    fn interp_raw_cmd_interpolation() {
        let src = r#"
fn f() {
    let z = -5;
    for i in 0..3 {
        run "tp @s {i} 64 {z}";
    }
}
"#;
        let module = compile_src(src);
        let mut env = Env::new(1_000);
        run_entry(&module, func_id(&module, "f"), &mut env).expect("run");
        assert_eq!(
            env.raw_log,
            vec!["tp @s 0 64 -5", "tp @s 1 64 -5", "tp @s 2 64 -5"]
        );
    }

    #[test]
    fn interp_raw_test_interpolation() {
        let src = r#"
fn f() -> bool {
    let n = 3;
    return test("score @s hp matches {n}");
}
"#;
        let module = compile_src(src);
        let fid = func_id(&module, "f");
        let mut env = Env::new(1_000);
        env.stubs.insert("score @s hp matches 3".to_string(), true);
        assert_eq!(run_entry(&module, fid, &mut env), Ok(Some(1)));
    }

    #[test]
    fn interp_unstubbed_test() {
        let src = r#"
fn f() -> bool {
    return test("entity @s");
}
"#;
        let module = compile_src(src);
        let fid = func_id(&module, "f");
        let mut env = Env::new(1_000);
        assert_eq!(
            run_entry(&module, fid, &mut env),
            Err(InterpError::UnstubbedTest("entity @s".to_string()))
        );
        let mut env = Env::new(1_000);
        env.stubs.insert("entity @s".to_string(), true);
        assert_eq!(run_entry(&module, fid, &mut env), Ok(Some(1)));
        let mut env = Env::new(1_000);
        env.stubs.insert("entity @s".to_string(), false);
        assert_eq!(run_entry(&module, fid, &mut env), Ok(Some(0)));
    }

    #[test]
    fn interp_in_bounds_load_out_of_range_is_bad_bounds() {
        use crate::ir::{Block, Function, Inst, InstKind, Module, Terminator, Value};
        use scorch_sema::{ArrayId, ArrayInfo, Ty};
        use scorch_syntax::span::{FileId, Span};

        let span = Span {
            file: FileId(0),
            start: 0,
            end: 0,
        };
        let module = Module {
            funcs: vec![Function {
                name: "load".to_string(),
                export: false,
                tick: false,
                load: false,
                ret: Ty::Int,
                value_types: vec![Ty::Int, Ty::Int],
                blocks: vec![Block {
                    params: Vec::new(),
                    insts: vec![
                        Inst {
                            result: Some(Value(0)),
                            kind: InstKind::Iconst(5),
                            span,
                        },
                        Inst {
                            result: Some(Value(1)),
                            kind: InstKind::ArrayLoad {
                                array: ArrayId(0),
                                index: Value(0),
                                in_bounds: true,
                            },
                            span,
                        },
                    ],
                    term: Terminator::Return(Some(Value(1))),
                }],
            }],
            arrays: vec![ArrayInfo {
                name: "a".to_string(),
                elem: Ty::Int,
                len: 3,
            }],
        };
        let mut env = Env::new(1_000);
        assert_eq!(
            call(&module, FuncId(0), &[], &mut env),
            Err(InterpError::BadBounds)
        );
    }
}
