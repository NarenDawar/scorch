# Scorch Milestone 3 (Completeness) Implementation Plan

> **For agentic workers:** executed via opencode-delegate: Claude (controller) writes one `.oc-tasks/m3-*.md` spec per task, DeepSeek implements in a worktree on `oc/m3-*`, the controller reviews and merges with `--no-ff`. Steps use checkbox (`- [ ]`) syntax. Ledger: `.oc-tasks/progress-m3.md`.

**Goal:** Recursion, exported functions with parameters, `run`/`test` interpolation through macros, clearer diagnostics, loop-entry threading, and README numbers, with `-O2` still matching or beating every hand-written reference.

**Architecture:** Recursion keeps static score holders and adds save/restore around *recursive call sites only* (caller and callee in the same cyclic call-graph SCC), using a storage stack. Interpolation turns `{name}` in a `run`/`test` string into IR operands; codegen splices known constants as text and sends the rest through one macro function per site. Loop-entry threading adds a general SSA updater to `scorch-opt` and lets `Thread` clone a block whose definitions are used outside it.

**Tech Stack:** Rust 2024 workspace (rust 1.93), clap 4, ariadne, insta (dev), tempfile (dev). No new dependencies.

**Spec:** `docs/superpowers/specs/2026-12-18-scorch-design.md` (§6 game interop, §7, §11 milestone 3). Game facts: `docs/semantics.md` (binding). Conventions: `docs/codegen.md`, `AGENTS.md`.

## Global Constraints

- Target is vanilla Minecraft Java **26.4.1**; the simulator must agree with the real server.
- The unit of cost is the executed command (`crates/scorch-sim/src/cost.rs`); new commands get costs from probe Q17–Q20, never guessed.
- Allowed deps only: clap 4, ariadne, insta (dev), tempfile (dev).
- Before finishing any task: `cargo test --workspace` and `cargo clippy --workspace -- -D warnings` pass. Never weaken or delete a test to make it pass.
- Never edit `tools/`. DeepSeek cannot read outside its worktree; the controller runs anything that needs the server.
- Compiler-owned storage is `<ns>:__` (one storage id per pack). Paths: `s` = recursion stack (list of compounds), `m` = macro arguments (compound).
- Holders keep the `$` prefix and objective `__<ns>`.
- `-O2` bench ratios must not regress (current: collatz 0.85, gcd/powmod 1.00, is_prime 704/703, fib/isqrt 1.01, sum_squares 1.02).

## Review Focus

1. Self-recursion whose argument order swaps parameters (`f(b, a)` inside `f(a, b)`): call-argument copies must be a parallel copy, or values clobber each other. Test in Task 3 (`recursion_swap.sco`).
2. A recursive call inside a loop, with loop variables live across the call: every live register must be saved, including ones in parameter holders. Test in Task 3 (`recursion_loop.sco`).
3. Raw commands that already use braces (`tellraw @a {"text":"hi"}`, NBT `{Count:1b}`) must compile unchanged; only `{ident}` with a plain identifier interpolates. Test in Task 5 (`interp_braces.sco`).
4. Interpolating a negative value or `-2147483648` must produce the exact decimal text the game prints. Test in Task 5 (sim unit test + `interp_values.sco`).
5. Calling an exported function with params from hand-written commands, twice in a row with different args, must not see stale values. Test in Task 4 (`export_params.sco` calls it twice).

---

### Task 1: Probes Q17–Q20 (storage and macro facts)

**Files:** create probe functions under `probes/semantics/data/probe/function/`; modify `setup.mcfunction`, `crates/scorch-mc/src/probe.rs`; after the controller runs them, append Q17–Q20 rows to `docs/semantics.md`.

Questions (controller records answers):
- Q17 cost under the chain limit of: `data modify storage probe:s s append value {}`, `execute store result storage probe:s s[-1].a int 1 run scoreboard players get #one probe`, `execute store result score q17_x probe run data get storage probe:s s[-1].a`, `data remove storage probe:s s[-1]`. Expected 1, 2, 2, 1 under Q16 rules; verify.
- Q18 macro call cost: `function probe:mac with storage probe:s m` where `mac` has one `$scoreboard players set q18 probe $(v)` line: total cost and the resulting value (store `v` first via `execute store result storage probe:s m.v int 1 run scoreboard players get ...`).
- Q19 macro substitution text of ints: values `-7`, `0`, `2147483647`, `-2147483648` round-tripped through `$scoreboard players set q19_<k> probe $(v)`.
- Q20 macro condition result: macro body `$return run execute if score #one probe matches $(v)` called as `execute store result score q20_<k> probe run function probe:mtest with storage probe:s m`, with `v` matching (expect 1) and not matching (expect 0 or unchanged: record which), plus its cost.

- [ ] Step 1: DeepSeek adds probe files + runner entries + holder list, unit tests green.
- [ ] Step 2: Controller runs the probes on the 26.4.1 server and writes the Q17–Q20 rows in `docs/semantics.md`.
- [ ] Step 3: Commit.

### Task 2: Simulator storage, `execute store … storage`, macros

**Files:** modify `crates/scorch-sim/src/{cmd.rs,parse.rs,machine.rs,cost.rs}`, `crates/scorch-sim/src/pack.rs` (load `$` lines); tests in those files.

**Produces:** sim support for
- `data modify storage <id> <path> append value {}` and `... set value []`
- `data remove storage <id> <path>`
- `execute store result storage <id> <path> int 1 run <cmd>`
- `execute store result score <h> <o> run data get storage <id> <path>`
- `function <loc> with storage <id> <path>` (path optional = root); the callee's `$` lines substitute `$(name)` from that compound (ints print as decimal) and are then parsed and run as normal commands; a non-`$` line in a macro function runs as is. Missing key = `SimError` (game rejects the call).
- Storage model: `BTreeMap<String /*id*/, Nbt>`, `enum Nbt { Int(i32), Compound(BTreeMap<String, Nbt>), List(Vec<Nbt>) }`. Paths: `key`, `key.key`, `key[-1]`, `key[-1].key`, `key[<n>]`. Other paths = `ParseError`.
- Costs from Q17/Q18/Q20.
- Raw commands after substitution are logged with the substituted text (so tests can read `tp @s 3 64 -5`).

- [ ] Step 1: failing unit tests: stack push/store/load/pop round trip; macro substitution of `-2147483648`; `function … with storage` cost matches Q18; missing key errors.
- [ ] Step 2: implement; tests pass; commit.

### Task 3: Recursion via save/restore at recursive call sites

**Files:** modify `crates/scorch-sema/src/check.rs` (drop E0211, keep the code reserved/unused), `crates/scorch-sema/src/lib.rs` test; create `crates/scorch-ir/src/callgraph.rs` (`pub fn scc_ids(m: &Module) -> Vec<Option<usize>>`: `Some(id)` for functions in a cyclic SCC incl. self-loops, else `None`); modify `crates/scorch-opt/src/inline.rs` (never inline a callee with `scc_ids[callee].is_some()`), `crates/scorch-opt/src/purity.rs` (cyclic SCC members are impure), `crates/scorch-ir/src/interp.rs` (depth guard: error past 2000 frames), `crates/scorch-codegen/src/{lower.rs,isel.rs,emit.rs}`, `crates/scorch-cli/tests/gen/mod.rs` (bounded recursion), e2e programs; `docs/codegen.md` section "Recursion".

**Design (both -O0 and -O1/2):** a call is *recursive* iff `scc_ids[caller] == scc_ids[callee]` and is `Some`. For a recursive call at instruction `i` of block `b`:
1. `save` = holders of values in `live_after(b, i)` minus the call's own result, mapped through the same holder function codegen uses for operands (`names.value` at -O0, `reg` at -O2), skipping values that are immediates/constants; dedupe; sort.
2. Emit, in order: if `save` non-empty, `data modify storage <ns>:__ s append value {}`, then per holder `h` with index `k`: `execute store result storage <ns>:__ s[-1].h<k> int 1 run scoreboard players get <h> <O>`; argument copies as a **parallel copy** (reuse the existing jump parallel-copy routine and its `$f<id>.t<k>` temps); `function <callee entry>`; result copy from `ret(callee)`; per holder `execute store result score <h> <O> run data get storage <ns>:__ s[-1].h<k>`; `data remove storage <ns>:__ s[-1]`.
3. Non-recursive calls are unchanged byte for byte (snapshots must not move).
4. `__/load` gains `data modify storage <ns>:__ s set value []` only when the module has a recursive call.

- [ ] Step 1: failing tests: sema accepts `recursion_error.sco` (rename to `recursion_fact.sco`, expect fact(10)=3628800); new e2e `recursion_fib.sco` (fib(15)=610), `recursion_mutual.sco` (is_even/is_odd of 21), `recursion_swap.sco` (Review Focus 1), `recursion_loop.sco` (Review Focus 2); `scc_ids` unit tests (self-loop, 2-cycle, acyclic); interp depth-guard test.
- [ ] Step 2: implement; generator emits recursive functions with a decreasing counter parameter, depth ≤ 12; `SCORCH_FUZZ=300` differential run passes.
- [ ] Step 3: commit.

### Task 4: Exported functions with parameters

**Files:** `crates/scorch-sema/src/check.rs` (E0209 now only for `#[tick]`/`#[load]`; message `tick/load function \`X\` cannot take parameters`), `crates/scorch-codegen/src/names.rs` (exported param holder becomes `$<name>.arg<i>`; ret stays `$<name>.ret`), `crates/scorch-cli/tests/e2e.rs` (new header `// set: <holder> <obj> = <n>` applied before the next `// call:`; headers run in file order), `docs/codegen.md` names table, README "Calling exported functions".

- [ ] Step 1: failing e2e `export_params.sco`: `export fn add(a: int, b: int) -> int`; headers set `$add.arg0`/`$add.arg1`, call `t:add`, expect `$add.ret`; then set different args, call again, expect new value (Review Focus 5); internal Scorch call to `add` also works.
- [ ] Step 2: implement; realgame e2e program added (controller runs it); commit.

### Task 5: `run`/`test` interpolation through macros

**Files:** `crates/scorch-ir/src/ir.rs` (`RawCmd(Vec<RawPart>)`, `RawTest(Vec<RawPart>)`, `pub enum RawPart { Lit(String), Val(Value) }`), `build.rs`, every pass/use-visitor that matches `RawCmd`/`RawTest` (`dce.rs`, `sccp.rs`, `purity.rs`, `thread.rs`, `inline.rs` value remap, `verify.rs`, `print.rs`, `interp.rs`, codegen `liveness.rs`, `regalloc.rs`, `lower.rs`, `isel.rs`, `emit.rs`); `crates/scorch-sema/src/check.rs`; e2e programs; `docs/codegen.md` "Macros"; README.

**Rules:**
- In a `run`/`test` literal, `{ident}` where `ident` matches `[A-Za-z_][A-Za-z0-9_]*` exactly is an interpolation; any other brace text is literal. `ident` must name an `int` local, param or const (new error `E0217 interpolated name \`x\` is not an int`; unknown name = E0201).
- Codegen: a `Val` whose value is a known constant is spliced as decimal text (no macro). If no `Val` remains, emit exactly as today. Otherwise: per remaining distinct value `k` (in first-use order) `execute store result storage <ns>:__ m.v<k> int 1 run scoreboard players get <holder> <O>`, then `function <ns>:__/f<F>/m<n> with storage <ns>:__ m`; the macro file holds one line `$<text with $(v<k>)>` (`m<n>` numbered per function in emission order).
- `test` with values: macro line `$return run execute if <text>`, call site `execute store result score <dst> <O> run function … with storage <ns>:__ m` (exact form per Q20); it never fuses into a branch.
- Interp logs raw commands with substituted text, matching the sim's raw log (differential test compares them).

- [ ] Step 1: failing tests: `interp_run.sco` (`run "tp @s {x} 64 {z}"` in a loop, raw log checked), `interp_braces.sco` (Review Focus 3), `interp_values.sco` (Review Focus 4), `interp_test.sco` (stubbed `test` with a value), sema E0217 test, constant-splice snapshot (no macro file emitted).
- [ ] Step 2: implement; commit.

### Task 6: Loop rotation with an SSA updater

**Finding (2026-12-21, controller):** the parked "+1 loop-entry" commands are not all entry tests. fib_iter and sum_squares pay 1 to copy `#n` into a compiler holder; the ref reads `#n bench` straight in its loop condition. That is unsound for Scorch: `execute if score` fails on an unset holder while Scorch reads unset as 0 (Q11), so the copy stays and the README explains it. isqrt's +1 is an exit copy (`r0 = r2; #out = r0`), a regalloc coalescing miss, left as is unless cheap later. is_prime's +1 is real: the ref folds `d*d` with `d = 2` to `set $sq 4` at entry. `Thread` cannot do this (the entry condition `4 <= n` is not constant), so the fix is loop rotation.

**Files:** create `crates/scorch-opt/src/ssa_update.rs`, `crates/scorch-opt/src/rotate.rs`; modify `crates/scorch-opt/src/lib.rs`, `manager.rs` (O2 only: `Rotate` right after `Inline`); tests in the new files; snapshot/bench updates.

**Produces:** `pub fn rewrite_uses(f: &mut Function, old: Value, defs: &[(BlockId, Value)])` (Braun et al. 2013 SSA reconstruction with block params; trivial params removed before returning) and `pub struct Rotate` (`Pass`).

**Rotate:** a block J (not block 0) is rotated when its terminator is a `Branch` whose targets are not J, it has ≤ 4 instructions, all pure (`Iconst`, `Binary`, `Cmp`, `Neg`, `Not`, `Copy`), and it has at least one back-edge predecessor (P→J with J dominating P). For every non-back-edge edge E→J: new block N_E holds J's instructions cloned with J's params replaced by that edge's args and fresh result values, and a copy of J's branch with operands remapped; the edge now targets N_E with no args. Then for every J param and instruction result `v` used outside J: `rewrite_uses(f, v, [(J, v), (N_E, mapped_E(v)) for each E])`. Rotating a loop removes J's non-back-edge preds, so a second run does nothing.

- [ ] Step 1: failing tests: `rewrite_uses` unit tests (diamond join gets one param; loop body join gets a param; all-same-arg params removed; `verify` passes); `rotate` tests: idempotent (second run returns false), `verify` passes, interp results unchanged on fib/is_prime/sum_squares-style functions; is_prime bench O2 ≤ 703.
- [ ] Step 2: implement; `SCORCH_FUZZ=1000` passes; no bench's O2 count goes up.
- [ ] Step 3: commit.

### Task 7: Diagnostics

**Files:** `crates/scorch-syntax/src/diag.rs` (add `notes: Vec<String>` and `help: Option<String>` to `Diagnostic`, rendered via ariadne `with_note`/`with_help`), `crates/scorch-syntax/src/parser.rs`, `crates/scorch-sema/src/check.rs`, tests; create `docs/errors.md` (every code, one line, one example).

**Changes:**
- E0100 messages name what was found: `expected \`;\`, found \`}\``.
- Split E0203: `E0218 mismatched types: expected X, found Y` (assignments, returns, args), `E0219 condition must be bool, found int`, `E0220 operator \`op\` needs int operands` (keep E0203 for remaining cases).
- Split E0201: `E0221 unknown function \`f\``. Both add `help: did you mean \`g\`?` when a name in scope is within edit distance 2.
- E0216 splits: `E0222 test(...) condition is empty`.
- Notes: E0209 `note: tick/load functions are called by the game with no arguments`; E0206 label at the function's closing brace.
- Update every e2e/sema test expecting a moved code.

- [ ] Step 1: failing tests per new code + one rendered snapshot with a help line.
- [ ] Step 2: implement; commit.

### Task 8: Benchmarks, real game, README

**Files:** create `bench/fib_rec/{main.sco,inputs.txt,expect.txt,ref/}` (recursive fib(12)=144, hand-written ref using the same storage-stack pattern a skilled author would write) and `bench/macro_tp/` (interpolated `run` in a loop, ref uses a hand-written macro); `crates/scorch-mc/tests/realgame.rs` cases for recursion, export params, interpolation; README sections (Recursion, Exported functions, Interpolation, Errors, refreshed bench table).

- [ ] Step 1: DeepSeek writes benches, refs, realgame cases, README text.
- [ ] Step 2: controller runs `scorch bench`, the realgame suite, `SCORCH_FUZZ=3000`, a whole-branch review, then asks the user before merging `milestone-3` into master.

## Order

1 → 2 → 3 → 4 → 5 → 7 → 8, serial (shared files). Task 6 runs in parallel with 2–4 (new files in `scorch-opt` + `manager.rs`).
