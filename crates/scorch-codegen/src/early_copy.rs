use scorch_ir::cfg_utils::reverse_postorder;
use scorch_ir::ir::{BlockCall, BlockId, Function, Inst, InstKind, Terminator, Value};

use crate::liveness::{inst_uses, Liveness};

/// When a block passes one of a loop's variables on as another one (`y` becomes `x`)
/// and then computes the next `x`, copies `x` as soon as the old `y` is no longer
/// needed. The next `x` can then be computed in place.
pub fn early_arg_copies(f: &mut Function) {
    // Copies are only used inside their block, so this stays right for the others.
    let live = Liveness::compute(f);
    for bid in reverse_postorder(f) {
        for else_edge in [false, true] {
            copy_edge_args(f, &live, bid, else_edge);
        }
    }
}

fn edge(term: &mut Terminator, else_edge: bool) -> Option<&mut BlockCall> {
    match term {
        Terminator::Jump(call) if !else_edge => Some(call),
        Terminator::Branch { then, .. } if !else_edge => Some(then),
        Terminator::Branch { els, .. } if else_edge => Some(els),
        _ => None,
    }
}

fn copy_edge_args(f: &mut Function, live: &Liveness, bid: BlockId, else_edge: bool) {
    let b = bid.0 as usize;
    let Some(call) = edge(&mut f.blocks[b].term, else_edge).cloned() else {
        return;
    };
    let other = edge(&mut f.blocks[b].term, !else_edge).cloned();
    let passed_to_other = |v: Value| other.as_ref().is_some_and(|other| other.args.contains(&v));
    let read_in_other =
        |v: Value| other.as_ref().is_some_and(|other| live.live_in(other.block).contains(&v));
    let params = f.blocks[call.block.0 as usize].params.clone();
    if params.len() != call.args.len() {
        return;
    }
    let mut copies = Vec::new();
    for (i, (&p, &v)) in params.iter().zip(&call.args).enumerate() {
        let insts = &f.blocks[b].insts;
        let uses = |inst: &Inst, v: Value| inst_uses(&inst.kind).contains(&v);
        // The first place where the old value of `p` is not needed any more.
        let at = if live.live_in(bid).contains(&p) {
            insts.iter().rposition(|inst| uses(inst, p)).map_or(0, |i| i + 1)
        } else {
            0
        };
        let is_param = params.contains(&v) && v != p;
        let occurs_once = call.args.iter().filter(|&&a| a == v).count() == 1;
        if is_param
            && occurs_once
            && !call.args.contains(&p)
            && !passed_to_other(p)
            && !read_in_other(p)
            && !read_in_other(v)
            && insts[at..].iter().any(|inst| uses(inst, v))
        {
            copies.push((at, i, v));
        }
    }
    // From the back, so the earlier positions stay valid.
    copies.sort_by_key(|&(at, ..)| std::cmp::Reverse(at));
    for (at, i, v) in copies {
        let new = Value(f.value_types.len() as u32);
        f.value_types.push(f.value_types[v.0 as usize]);
        let block = &mut f.blocks[b];
        replace_uses(&mut block.insts[at..], v, new);
        let copy = Inst {
            result: Some(new),
            kind: InstKind::Copy(v),
            span: block.insts[at].span,
        };
        block.insts.insert(at, copy);
        if let Some(call) = edge(&mut block.term, else_edge) {
            call.args[i] = new;
        }
        // The copy serves the other way out too, so the original ends here.
        for arg in edge(&mut block.term, !else_edge).into_iter().flat_map(|c| &mut c.args) {
            if *arg == v {
                *arg = new;
            }
        }
    }
}

fn replace_uses(insts: &mut [Inst], old: Value, new: Value) {
    for inst in insts {
        match &mut inst.kind {
            InstKind::Iconst(_) | InstKind::ScoreLoad { .. } => {}
            InstKind::RawCmd(parts) | InstKind::RawTest(parts) => {
                for part in parts {
                    if let scorch_ir::ir::RawPart::Val(v) = part
                        && *v == old
                    {
                        *v = new;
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
            InstKind::Neg(a) | InstKind::Not(a) | InstKind::Copy(a) => {
                if *a == old {
                    *a = new;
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
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use scorch_ir::ir::{InstKind, Module, Terminator};
    use scorch_ir::verify::verify;
    use scorch_opt::OptLevel;
    use scorch_syntax::span::SourceMap;
    use scorch_syntax::{lexer, parser};

    use super::early_arg_copies;

    fn compile_at(src: &str, level: OptLevel) -> Module {
        let mut map = SourceMap::default();
        let file = map.add(PathBuf::from("main.sco"), src.to_string());
        let tokens = lexer::lex(file, src).expect("lex");
        let mut next_id = 0u32;
        let ast = parser::parse_file(file, &tokens, &mut next_id).expect("parse");
        let files = vec![ast];
        let sema = scorch_sema::analyze(&files).expect("sema");
        let mut module = scorch_ir::build::build_module(&files, &sema);
        assert_eq!(verify(&module), Ok(()));
        scorch_opt::optimize(&mut module, level);
        assert_eq!(verify(&module), Ok(()));
        module
    }

    fn compile_o2(src: &str) -> Module {
        compile_at(src, OptLevel::O2)
    }

    fn find_fn<'a>(m: &'a Module, name: &str) -> &'a scorch_ir::ir::Function {
        m.funcs
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no function {name}"))
    }

    #[test]
    fn isqrt_latch_gets_copy_of_loop_param() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("bench")
            .join("isqrt")
            .join("main.sco");
        let text = fs::read_to_string(&path).expect("read isqrt");
        // O2 rotation turns the loop latch into a conditional self-branch; use
        // O1 to keep the unconditional latch jump this pass handles.
        let mut m = compile_at(&text, OptLevel::O1);
        let idx = m
            .funcs
            .iter()
            .position(|f| f.name == "isqrt")
            .expect("isqrt function");
        let before = m.funcs[idx].clone();

        let mut latch = None;
        for (bi, block) in before.blocks.iter().enumerate() {
            if let Terminator::Jump(call) = &block.term
                && let Some(target) = before.blocks.get(call.block.0 as usize)
                && target.params.len() >= 2
                && call.args.len() == target.params.len()
                && call.args[1] == target.params[0]
                && call.args[1] != target.params[1]
            {
                latch = Some((bi, target.params[0]));
                break;
            }
        }
        let (bi, loop_param) = latch.expect("isqrt latch jump");

        let mut fc = before;
        early_arg_copies(&mut fc);
        m.funcs[idx] = fc.clone();
        assert_eq!(verify(&m), Ok(()));

        let block = &fc.blocks[bi];
        let first = &block.insts[0];
        let InstKind::Copy(operand) = first.kind else {
            panic!("first instruction is {:?}", first.kind);
        };
        assert_eq!(operand, loop_param);
        let copy_result = first.result.expect("copy result");
        let Terminator::Jump(call) = &block.term else {
            panic!("latch terminator changed");
        };
        assert_eq!(call.args[1], copy_result);
    }

    #[test]
    fn jump_args_that_are_not_target_params_unchanged() {
        let m = compile_o2(
            r#"
fn sum_squares(n: int) -> int {
    var total = 0;
    for i in 0..n { total += i * i; }
    return total;
}
"#,
        );
        let before = find_fn(&m, "sum_squares").clone();
        let mut after = before.clone();
        early_arg_copies(&mut after);
        assert_eq!(before, after);
    }
}
