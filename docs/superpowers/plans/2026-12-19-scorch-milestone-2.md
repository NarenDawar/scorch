# Scorch Milestone 2: Optimizer Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. In this project the controller (Claude) writes specs and reviews, and DeepSeek via the opencode-delegate skill writes all code (one package per task; split a task by its numbered parts if output gets too long).

**Goal:** At `-O2`, compiled programs run in no more executed commands than skilled hand-written datapacks on every benchmark, with any loss explained, and every optimization proven behavior-preserving by differential testing against an IR reference interpreter.

**Architecture:** A new `scorch-opt` crate runs SSA passes over the milestone-1 IR (fold, simplify, SCCP, DCE, CFG simplification, inlining, loop rotation, unrolling) with the verifier after every pass. `scorch-codegen` gains an optimizing back end used at `-O1`/`-O2`: out-of-SSA with liveness-based coalescing and coloring, cost-model instruction selection (immediates, constant holders, compare-and-branch fusion, condition chains), block layout that inlines single-predecessor blocks, and a peephole pass. An IR interpreter in `scorch-ir` defines program meaning; differential tests compare it with the simulator at every opt level, over the e2e programs, the benchmarks and generated random programs.

**Tech Stack:** Rust 2024 / 1.93 workspace; clap 4, ariadne, insta (dev), tempfile (dev). No new dependencies.

**Spec:** `docs/superpowers/specs/2026-12-18-scorch-design.md` (§7 pipeline and cost model, §8 testing, §9 CLI, §10 benchmarks, §11 milestone 2). Measured game facts: `docs/semantics.md` (binding). Current codegen conventions: `docs/codegen.md`.

> **Execution rulings (2026-12-19):** Task 4 shipped as inlining only. Loop rotation moved to Task 7 as codegen duplication of small loop-header functions at back-edge call sites (same command saving, no SSA repair). Full unrolling is dropped from milestone 2: it only fires on constant trip counts, which the benchmarks avoid by design. Task 6 also delivers a naive-layout optimizing back end (one function per block) so instruction selection is simulator-tested immediately; Task 7 adds the real layout, duplication, condition chains and peephole.

## Global Constraints

- Target Minecraft Java **26.4.1**, data pack format **129**; `pack.mcmeta` unchanged from milestone 1.
- Allowed dependencies stay `clap` 4, `ariadne`, `insta` (dev), `tempfile` (dev). Random-program testing uses a hand-rolled deterministic generator (xorshift64*, fixed seeds), not `proptest`.
- **Behavior is defined by the IR interpreter** for executions that finish within the chain limit. An optimization may make a program that previously hit the chain limit finish (that is the point of fewer commands); it may never change a result, a score write, the order of `run`/`score` side effects, or turn a finishing program into a failing one.
- Volatile operations are never removed, duplicated, or reordered relative to each other: `ScoreLoad`, `ScoreStore`, `RawCmd`, `RawTest`, and calls to impure functions. A function is **pure** if it (transitively) contains none of those.
- Codegen never emits `scoreboard players add/remove` with a negative or zero amount, and never with an amount outside the range Task 1 measures.
- `# <file>:<line>` comments stay on at every opt level (they cost 0).
- Opt levels: `-O0` = milestone-1 path exactly (no passes, naive codegen; its output must not change). `-O1` = fold, algebraic simplify, DCE, CFG simplify, plus the optimizing back end. `-O2` = everything in `-O1` plus SCCP, inlining, loop rotation, unrolling and condition-chain fusion. `build` and `run` default to `-O2`.
- Holders stay namespaced and documented: optimized back end uses `$f<id>.r<k>` for allocated registers, `$c.<n>` / `$c.m<n>` for constant holders (`m` = minus), and keeps the milestone-1 exported names `$<name>.p<i>` / `$<name>.ret`. `docs/codegen.md` is updated for every naming or lowering change.
- Every pass runs `verify` after it in debug builds and in tests; a verify failure panics with the pass name and the printed IR.
- Benchmark programs read their inputs from score holders on objective `bench` and write `#out bench`, so neither compiler nor reference can fold the whole computation to a constant.

## Review Focus

1. **Side-effect order across passes.** A loop with a `score(...)` write or `run` inside, unrolled or rotated, must emit the same writes in the same order and count. Test in Task 4 (unroll/rotate keep a `run` per iteration) and in Task 8's random programs, which include score writes.
2. **Coalescing across loop back-edges.** Two values that are both live at a loop header (the swap case, and `a, b = b, a+b` in fib) must never share a holder. Test in Task 5 (`swap_loop` and fib interference) and differentially in Task 8.
3. **Immediate edge values.** `x + i32::MIN`, `x - i32::MIN`, `x < i32::MIN`, `x <= i32::MAX`, `x * -1`, `x / 0` must lower correctly (no negative `add`, no out-of-range `matches`, tautologies folded). Test in Task 6.
4. **Division by zero and floor semantics under folding.** Constant folding, SCCP and algebraic rules (`x / 1`, `x % 1`, `x * 0`, `0 / x`) must agree with Q1/Q2: `0 / 0 == 0`, `x % 1 == 0`, `x / -1` wraps at `i32::MIN`. Test in Task 2.
5. **Functions that never return or never terminate.** Inlining a function whose body ends in `Unreachable`, or removing a pure call to a function containing `while true {}`, must not break the verifier or the caller's CFG. Test in Task 4.

---

### Task 1: Probe the remaining semantics

**Files:**
- Create: `probes/semantics/data/probe/function/{addmax,removemax,chain_if,matches_neg,unless_score}.mcfunction`
- Modify: `crates/scorch-mc/src/probe.rs` (run and report the new probes), `docs/semantics.md` (controller fills in the measured rows)

**Interfaces:**
- Consumes: `probe::run` and the probe pack from milestone 1.
- Produces: rows Q12–Q15 in `docs/semantics.md` that Task 6 relies on.

Questions to measure (each probe writes its result to a score `probe` holder; `probe.rs` prints them like the existing ones):
- Q12: is `scoreboard players add $x probe 2147483647` accepted, and `remove ... 2147483647`? Is `add ... 0` accepted?
- Q13: cost of `execute if score $a p matches 1 if score $b p matches 1 run <cmd>` (chained conditions): measure with the limit at 10 as in Q7.
- Q14: `execute if score $x p matches ..-5` and `matches -2147483648..` parse and behave as ranges.
- Q15: cost and result of `execute unless score $a p = $b p run <cmd>`.

- [ ] **Step 1:** Write the probe functions and extend `probe.rs`; `cargo test -p scorch-mc` passes (unit tests only).
- [ ] **Step 2 (controller):** Run `cargo run -p scorch-mc -- probe` against the server, record Q12–Q15 in `docs/semantics.md`, and make the simulator match any surprise (with a sim test pinning it).
- [ ] **Step 3:** Commit `probe: add/remove range, chained conditions, negative ranges`.

---

### Task 2: IR interpreter + `scorch-opt` skeleton with fold, simplify, DCE

**Files:**
- Create: `crates/scorch-ir/src/interp.rs`; `crates/scorch-opt/Cargo.toml`, `src/{lib.rs,manager.rs,fold.rs,simplify.rs,dce.rs,purity.rs}`
- Modify: `crates/scorch-ir/src/lib.rs`

**Interfaces:**
- Produces (`interp.rs`):
  - `pub struct Env { pub scores: HashMap<(String, String), i32>, pub stubs: HashMap<String, bool>, pub raw_log: Vec<String>, pub fuel: u64 }`
  - `pub enum InterpError { OutOfFuel, UnstubbedTest(String), Unreachable }`
  - `pub fn call(m: &Module, f: FuncId, args: &[i32], env: &mut Env) -> Result<Option<i32>, InterpError>`: each executed instruction or terminator spends 1 fuel. Arithmetic uses the semantics.md rules (wrapping, floor div/mod, `x/0 = x`, `x%0 = x`); `ScoreLoad` of an unset holder is 0; `RawCmd` appends to `raw_log`; `RawTest` reads `stubs`.
- Produces (`scorch-opt`):
  - `pub enum OptLevel { O0, O1, O2 }`
  - `pub fn optimize(m: &mut Module, level: OptLevel)`; `manager.rs` runs the pass list for the level to a fixpoint (max 8 rounds), verifying after each pass.
  - `pub trait Pass { fn name(&self) -> &'static str; fn run(&mut self, m: &mut Module) -> bool /*changed*/; }`
  - `purity::pure_functions(m: &Module) -> Vec<bool>` (indexed by FuncId).
  - `fold`: constant folding of `Binary`/`Cmp`/`Neg`/`Not` over `Iconst` operands, with the same arithmetic as the interpreter: one shared `scorch_sema::arith` module (`floor_div`, `floor_mod`, `apply(op, a, b)`), moved out of sema's const evaluator, used by sema, the interpreter and `fold` (scorch-ir already depends on scorch-sema, so no cycle).
  - `simplify`: `x+0`, `0+x`, `x-0`, `x-x → 0`, `x*1`, `1*x`, `x*0 → 0`, `x/1`, `x%1 → 0`, `x/-1 → neg x`, `min(x,x)`, `max(x,x)`, `neg (neg x)`, `not (not b)`, `cmp x,x` (Eq/Le/Ge → true, Ne/Lt/Gt → false). **Not** `0/x → 0` or `0%x → 0` (both hold, but `x/x` does not: `0/0 = 0`); write a test that `x/x` is left alone.
  - `dce`: remove instructions with unused results that are not volatile; a `Call` to a pure function is removable; then drop unused block params (and matching args).

- [ ] **Step 1: Failing tests.** `interp` tests over the e2e programs: for each `crates/scorch-cli/tests/programs/*.sco` with `// expect:` lines (skip `error:`/`sim-error:`), build IR at `-O0` and check the interpreter reproduces the expectations. Pass tests with insta snapshots of the printed IR before/after: `fold_arith`, `fold_div_zero` (`7/0 → 7`, `0/0 → 0`), `fold_floor` (`-7/2 → -4`, `7%-2 → -1`), `simplify_identities`, `simplify_keeps_x_div_x`, `dce_keeps_score_store_and_raw`, `dce_removes_pure_call`, `dce_keeps_impure_call`, `dce_drops_unused_block_param`.
- [ ] **Step 2: Run `cargo test -p scorch-ir -p scorch-opt`.** Expected: FAIL.
- [ ] **Step 3: Implement.** Moving the arithmetic must not change any sema test.
- [ ] **Step 4: Run tests.** Expected: PASS; clippy clean.
- [ ] **Step 5: Commit** `feat(opt): IR interpreter, pass manager, fold/simplify/DCE`.

---

### Task 3: CFG simplification + SCCP

**Files:**
- Create: `crates/scorch-opt/src/{cfg.rs,sccp.rs}`

**Interfaces:**
- Consumes: Task 2's `Pass`, the IR, `verify`.
- Produces: `cfg::SimplifyCfg` and `sccp::Sccp` passes.
  - `SimplifyCfg`: fold `Branch` on an `Iconst` condition (or with identical targets and args) to `Jump`; delete unreachable blocks and renumber densely (entry stays 0; reuse the builder's renumbering helper by moving it into `scorch_ir::cfg_utils`); merge a block into its predecessor when the predecessor ends in `Jump` to it and it has exactly one predecessor (substitute params with args); thread a jump to an empty block whose terminator is `Jump` (forwarding args correctly).
  - `Sccp`: Wegman–Zadeck sparse conditional constant propagation over block params (lattice Top/Const/Bottom, executable-edge set). Replace constant values with `Iconst` and leave dead branches for `SimplifyCfg`. Calls, score loads and raw tests are Bottom.

- [ ] **Step 1: Failing tests** (snapshot + verify + interpreter equality on the test program): `fold_constant_branch`, `remove_unreachable_after_fold`, `merge_straight_line`, `thread_empty_jump`, `sccp_loop_invariant_constant` (a var assigned the same constant on every path through a loop becomes a constant), `sccp_dead_branch` (`if 1 > 2 { score(...) = 1; }` disappears), `sccp_keeps_score_load_unknown`.
- [ ] **Step 2: Run `cargo test -p scorch-opt`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run tests.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(opt): CFG simplification and SCCP`.

---

### Task 4: Inlining, loop rotation, unrolling

**Files:**
- Create: `crates/scorch-opt/src/{inline.rs,loops.rs}`

**Interfaces:**
- Produces: `inline::Inline { budget: usize }`, `loops::Rotate`, `loops::Unroll { max_trip: u32, max_insts: usize }` passes, and `loops::find_loops(f: &Function) -> Vec<Loop>` (natural loops from back edges via the dominator tree; reuse `verify`'s dominator code by moving it to `scorch_ir::dom`).
- Rules (my calls; record any change in `docs/codegen.md`):
  - Inline a callee at a call site when it has one call site in the module, or its instruction count is ≤ `budget` (default 12). Any callee qualifies (sema already rejects recursion); an exported, `tick` or `load` callee is copied into the caller but its own function stays. Afterwards remove functions with no callers that are not exported, `tick` or `load`.
  - Rotation: turn a loop whose header tests the condition and exits into guard + body-with-latch-test (`while c { B }` → `if c { do { B } while c }`), duplicating the header's instructions only if they are pure and at most 4 instructions; otherwise leave the loop.
  - Unrolling: fully unroll a rotated loop whose trip count is a compile-time constant ≤ `max_trip` (default 16) and whose unrolled size ≤ `max_insts` (default 200). Partial unrolling is out of scope.

- [ ] **Step 1: Failing tests** (snapshot + verify + interpreter equality): `inline_single_call`, `inline_small_function`, `inline_callee_ending_unreachable`, `no_inline_large_multi_call`, `rotate_while`, `rotate_keeps_volatile_header` (header with a score load is not duplicated), `unroll_constant_trip` (a `for i in 0..4 { run "say x"; }` gives 4 raw commands in order), `no_unroll_unknown_trip`, `dce_pure_infinite_call_ok` (a pure call to `while true {}` with unused result is removed and the program verifies).
- [ ] **Step 2: Run `cargo test -p scorch-opt`.** Expected: FAIL.
- [ ] **Step 3: Implement**, and register passes in `manager.rs` per the level table in Global Constraints.
- [ ] **Step 4: Run tests.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(opt): inlining, loop rotation, full unrolling`.

---

### Task 5: Out of SSA with coalescing and register allocation

**Files:**
- Create: `crates/scorch-codegen/src/{liveness.rs,regalloc.rs}`

**Interfaces:**
- Consumes: the IR after `optimize`.
- Produces:
  - `liveness::Liveness::compute(f: &Function)` with `live_in(b)`, `live_out(b)`, and per-instruction live-after sets (block params are defined at block entry; BlockCall args are uses at the end of the predecessor).
  - `regalloc::allocate(f: &Function, live: &Liveness) -> Alloc` where `Alloc { reg_of: Vec<Option<u32>> /*per Value*/, count: u32 }`.
  - Algorithm: build an interference graph (values live at the same point interfere; a block param interferes with everything live-in to its block except itself). Coalesce each block param with its incoming args when they don't interfere (aggressive coalescing, union-find, re-check interference after each union), then greedy-color in order of first definition. Values only used as immediates get no register: `regalloc::is_immediate_only(f, v) -> bool` is true for an `Iconst` whose every use is the constant operand of `Binary` (Add/Sub/Mul/Div/Rem/Min/Max) or of a `Cmp` that fuses into its block's branch (Task 6 defines fusion; implement the predicate here and Task 6 reuses it).
  - Holder name for register k of function f: `$f<id>.r<k>`. Edge copies are the remaining arg→param moves whose registers differ, emitted as a parallel copy with the milestone-1 temporary scheme.

- [ ] **Step 1: Failing tests:** `sum_squares_copies_coalesced` (after `-O2` the loop has zero `operation … = …` self-copies and at most one edge copy), `swap_loop_no_clobber` (the two swapped values never share a register; run in the simulator and compare with the interpreter), `fib_iterative_interference` (`a, b` live across the header get different registers), `params_and_ret_unchanged_for_exports`.
- [ ] **Step 2: Run `cargo test -p scorch-codegen`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run tests.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(codegen): liveness, coalescing, register allocation`.

---

### Task 6: Instruction selection with the cost model

**Files:**
- Create: `crates/scorch-codegen/src/{cost.rs,isel.rs}`
- Modify: `crates/scorch-codegen/src/emit.rs` (constant holders in `__/load`), `docs/codegen.md`

**Interfaces:**
- Produces: `cost::cost_of_line(line: &str) -> u32` (static cost, same rules as the simulator's, used by tests and `explain`), `isel::select(f: &Function, alloc: &Alloc, names: &Names) -> Vec<Selected>` used by Task 7's layout; it reuses `regalloc::is_immediate_only`.
- Lowering table (O = `__<ns>`; `a`, `b`, `d` registers; `c` a constant):
  - `d = a + c`: copy `a` into `d` if they differ, then `add d c` for `c > 0`, `remove d (-c)` for `c < 0` with `-c` in range (Q12), nothing for `c == 0`; `i32::MIN` uses the constant holder. Same for `a - c` with the sign flipped (`- i32::MIN` uses the holder).
  - `* / % min max` by a constant: `operation d O <op>= $c.<n> O` (or `$c.m<n>`); collect the constants per pack and set each once in `__/load` with `scoreboard players set $c.<n> O <n>`.
  - `Iconst` used only as an immediate is not materialized; otherwise `set`.
  - `Cmp` whose only use is the `Branch` of the same block, and `Not`/`RawTest` likewise, fuse into the branch: `execute if score a O < b O run return run function T'`; with a constant, `matches` ranges (`x < c` → `matches ..c-1`, `x >= c` → `matches c..`, `x == c` → `matches c`, `x != c` → `unless … matches c`); tautologies and contradictions at the `i32` edges never reach here (folded), but assert them.
  - `-O2` condition chains: a branch to a block that contains no instructions and only branches again with the same false target becomes one `execute if A if B run return run function T'` (cost per Q13).
  - A `bool` gets a register only when stored, passed, returned, or used by more than its fusing branch.

- [ ] **Step 1: Failing tests** (string asserts on emitted lines plus simulator-vs-interpreter equality): `add_const_uses_add`, `sub_const_uses_remove`, `add_int_min_uses_holder`, `mul_const_uses_constant_holder` (and the load function sets it), `cmp_branch_fused`, `cmp_const_uses_matches`, `ne_uses_unless`, `bool_stored_is_materialized`, `condition_chain_fused` (`if a > 0 && b > 0`), `edge_values` (Review Focus 3 cases all correct in the simulator).
- [ ] **Step 2: Run `cargo test -p scorch-codegen`.** Expected: FAIL.
- [ ] **Step 3: Implement**, and document the table in `docs/codegen.md`.
- [ ] **Step 4: Run tests.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(codegen): cost-model instruction selection`.

---

### Task 7: Block layout + peephole + optimizing back end wiring

**Files:**
- Create: `crates/scorch-codegen/src/{layout.rs,peephole.rs,opt_lower.rs}`
- Modify: `crates/scorch-codegen/src/{lib.rs,emit.rs}`, `docs/codegen.md`

**Interfaces:**
- Produces: `opt_lower::lower_module_opt(m: &Module, names: &Names, map: &SourceMap, level: OptLevel) -> BTreeMap<String, Vec<String>>`; `emit::build_pack` takes `level` and uses `lower_module` (milestone 1, unchanged) at `O0`, `lower_module_opt` otherwise.
- Layout rules:
  - A block with exactly one predecessor that reaches it by `Jump`, or as the fall-through (else) side of a `Branch`, is emitted inline in the predecessor's function.
  - A block reached from several places becomes its own function, unless its selected body is ≤ 3 commands and ends in `Return` or `Unreachable`, in which case it is duplicated at each site (duplication budget 3).
  - Edge functions exist only when an edge needs copies and the target is a function; otherwise the `function` call goes straight to the target.
  - Loop headers (targets of back edges) are always functions.
- Peephole (iterate to a fixpoint): drop `operation x O = x O`; inline a callee function whose whole body is one command at its `function` call sites (keep the file if it is also called from a tag or is an exported entry); remove a `function` file nobody references (not exported/tick/load/`__/load`).

- [ ] **Step 1: Failing tests:** `sum_squares_o2_beats_reference` (`scorch run examples/sum_squares main` at `-O2` ≤ 64 commands and `#result = 285`), `if_else_join_inlined`, `small_return_block_duplicated`, `one_line_function_inlined`, `o0_output_unchanged` (snapshot of `examples/sum_squares` at `-O0` equals milestone 1's).
- [ ] **Step 2: Run `cargo test --workspace`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run tests.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(codegen): block layout, peephole, -O1/-O2 back end`.

---

### Task 8: CLI levels, `explain`, differential testing

**Files:**
- Modify: `crates/scorch-cli/src/{lib.rs,main.rs}`, `crates/scorch-cli/tests/e2e.rs`
- Create: `crates/scorch-cli/src/explain.rs`, `crates/scorch-cli/tests/{differential.rs,gen/mod.rs}`

**Interfaces:**
- Consumes: `optimize`, `build_pack(level)`, `interp::call`, the simulator.
- Produces:
  - `compile_dir(src, ns, level: OptLevel)`; `-O0|-O1|-O2` on `build` and `run`, default `-O2`.
  - `scorch explain <src> <fn> [-O..] [--ns ..]`: prints the function's source lines, the IR after lowering and after each pass that changed it (headed `== after <pass> ==`), the emitted files for its blocks, and each file's static cost (`cost_of_line` sum).
  - `scorch run ... --set "<holder> <obj>=<n>"` (repeatable) to preset scores before the call.
- Tests:
  - `e2e.rs` runs every program at all three levels with identical expectations.
  - `differential.rs`: for every e2e program and every benchmark (Task 9), at each level, interpreter result (scores, raw log, return) equals simulator result after running the pack.
  - `gen/mod.rs`: deterministic random program generator (xorshift64*, seeds 0..N): nested `if`/`while`/`for` with bounded trip counts, `break`/`continue`, early `return`, `&& || !`, calls between 1–4 private functions with args, `min/max`, negation, division and modulo including by zero, score reads and writes on a fixed objective, edge literals. 300 seeds in the normal test run, `SCORCH_FUZZ=<n>` env var for more. A mismatch prints the seed and the source.
- [ ] **Step 1: Failing tests** as above, plus `explain_shows_passes` (stdout contains `== after sccp ==` for a program SCCP changes).
- [ ] **Step 2: Run `cargo test --workspace`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run tests** (and `SCORCH_FUZZ=3000 cargo test -p scorch-cli --test differential` once). Expected: PASS.
- [ ] **Step 5: Commit** `feat(cli): opt levels, explain, differential and random-program tests`.

---

### Task 9: Benchmarks, `scorch bench`, real-game check, README

**Files:**
- Create: `bench/<name>/{main.sco,inputs.txt,expect.txt}` and `bench/<name>/ref/` (a datapack: `pack.mcmeta`, `data/ref/function/main.mcfunction` plus helpers) for `sum_squares`, `fib_iter`, `gcd`, `isqrt`, `collatz`, `powmod`, `is_prime`; `crates/scorch-cli/src/bench.rs`
- Modify: `crates/scorch-cli/src/main.rs`, `crates/scorch-mc/tests/realgame.rs`, `README.md`

**Interfaces:**
- `inputs.txt` lines `<holder> bench = <n>`; `expect.txt` lines `#out bench = <n>`. Each `main.sco` has `export fn main()` reading its inputs via `score("<holder>", "bench")` and writing `score("#out", "bench")`; it creates no objectives (the harness does `scoreboard objectives add bench dummy`). Each `ref` pack's `ref:main` does the same with hand-written commands in the community idioms (constant holders, `matches` ranges, `execute store`, `return run` early exits, `add/remove` immediates) and starts with a header comment naming the tricks it uses.
- `scorch bench [--compare]`: for each benchmark, run the reference and the compiled pack at `-O0` and `-O2` in the simulator with the inputs, check every output against `expect.txt` (fail loudly on mismatch), and print a table: name, ref commands, O0 commands, O2 commands, O2/ref ratio, function file count and total lines for ref and O2.
- Recursive fib is out of scope until milestone 3 (recursion); the README says so.

- [ ] **Step 1: Write the programs, references, inputs and expected outputs** (expected values computed by hand or by the IR interpreter, and checked against the reference in the simulator).
- [ ] **Step 2: Implement `scorch bench`** with a test that runs it and checks all outputs match.
- [ ] **Step 3 (controller):** Extend `realgame.rs` with an `#[ignore]` test that runs every e2e program and benchmark at `-O2` (and each reference) on the real server and compares with the simulator; run it.
- [ ] **Step 4: README:** the benchmark table from `scorch bench`, an "Optimizations" section listing the passes with one line each, and for any benchmark where `-O2` loses to the reference, the reason.
- [ ] **Step 5: Run `cargo test --workspace` and clippy.** Expected: clean. **Commit** `feat: benchmarks, scorch bench, README numbers`.

Done when: every benchmark's `-O2` count ≤ its reference count (or the README explains the loss), all differential tests pass at every level, and the real-game test passes.
