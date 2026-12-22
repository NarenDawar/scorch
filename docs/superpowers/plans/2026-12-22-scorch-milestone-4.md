# Scorch Milestone 4 (Arrays) Implementation Plan

> **For agentic workers:** executed via opencode-delegate: Claude (controller) writes one `.oc-tasks/m4-*.md` spec per task, DeepSeek implements in a worktree on `oc/m4-*`, the controller reviews and merges with `--no-ff` into `milestone-4`. Ledger: `.oc-tasks/progress-m4.md`.

**Goal:** Top-level fixed-size `int`/`bool` arrays that at `-O2` need no more executed commands than hand-written packs.

**Architecture:** An element is one score, `$a.<name>.<i>`. Two new IR instructions carry array accesses through every pass. The back end writes run-time accesses as marked lines, and a final pass moves marked lines into shared macro functions.

**Tech Stack:** Rust 2024 workspace, clap 4, ariadne, insta (dev), tempfile (dev). No new dependencies.

**Spec:** `docs/superpowers/specs/2026-12-22-arrays-design.md`. Game facts: `docs/semantics.md` Q21-Q25 (measured, binding). Conventions: `docs/codegen.md`, `AGENTS.md`.

## Global Constraints

- Target is vanilla Minecraft Java **26.4.1**. Costs come from `docs/semantics.md`, never guessed.
- Programs without arrays compile to byte-identical packs until Task 7; after it, no existing benchmark's `-O2` count rises.
- An out-of-range read gives `0`/`false`; an out-of-range write does nothing; both at every level and in the interpreter.
- All arrays together hold at most `16384` elements; each has at least 1.
- `cargo test --workspace` and `cargo clippy --workspace -- -D warnings` pass after every task. No test is weakened or deleted.
- DeepSeek never touches `tools/` or anything outside its worktree. The controller runs whatever needs the server.

## Review Focus

1. **Aliasing:** `let t = a[i]; a[i] = a[j]; a[j] = t;` with `i == j`, and `a[i] = 1; x = a[j];` with `i == j`. The later read sees the write. (Tasks 3, 6, 8)
2. **An index that comes from an array:** `a[a[i]]`, and `i = a[i]; a[i] = 1`. The second access uses the new index, not the one stored for the first macro. (Task 5)
3. **Hidden writers:** `run "function t:bump"` between two reads of `a[0]`, where the export `bump` writes it. The second read sees the write. (Tasks 6, 8)
4. **Recursion:** a callee's array writes stay visible after the caller's locals are restored. (Task 4)
5. **Extreme indexes:** `a[-1]`, `a[N]`, `a[-2147483648]`, and an index that overflowed. Reads give 0, writes change no element. (Tasks 3, 4, 6)

## Tasks

### Task 1: Probes (controller, done 2026-12-22)

- [x] Q21-Q25 measured on the server. They confirm the design unchanged.

### Task 2: Syntax and type checking

**Files:** `scorch-syntax` `token.rs`, `lexer.rs`, `ast.rs`, `parser.rs`; `scorch-sema` `lib.rs`, `check.rs`; `docs/errors.md`. In `scorch-ir/src/build.rs`, new match arms are `unreachable!("arrays: lowered in the next task")`.

**Produces:**
- `Item::Array(ArrayDecl { name: Ident, elem: TypeName, size: Expr, span: Span })`
- `Place::Index { name: Ident, index: Box<Expr> }`, `ExprKind::Index(Ident, Box<Expr>)`
- `pub struct ArrayId(pub u32)`, `pub struct ArrayInfo { pub name: String, pub elem: Ty, pub len: u32 }`
- `Sema.arrays: Vec<ArrayInfo>`, `Sema.array_uses: HashMap<Span, ArrayId>`, keyed by the span of the name in an index expression or place

**Rules:** the declaration is `var name: [int; EXPR];`. Arrays share the top-level namespace (E0202) and a local shadows an array. A non-`int` index and a compound assignment to a `bool` element are E0220; a wrong stored type is E0218. New codes:
- `E0223` constant index out of range (literals, constants, arithmetic on them)
- `E0224` array size below 1, or more than 16384 elements in total
- `E0225` array used without an index, or indexing something that is not an array

- [ ] Failing tests: parser snapshots for the declaration, `a[i]`, `a[i + 1] += 2`, `a[b[i]]`; one sema test per rule above, including a size given by a `const`, a constant index of `-1` and `N`, and a shadowing local.
- [ ] Implement; the existing suite stays green; commit.

### Task 3: IR, interpreter and existing passes

**Files:** `scorch-ir` `ir.rs`, `build.rs`, `verify.rs`, `print.rs`, `interp.rs`; every exhaustive match in `scorch-opt` and in codegen `liveness.rs`, `regalloc.rs`, `early_copy.rs`. Lowering arms stay `unreachable!` until Task 4.

**Produces:**
- `InstKind::ArrayLoad { array: ArrayId, index: Value, in_bounds: bool }`
- `InstKind::ArrayStore { array: ArrayId, index: Value, value: Value, in_bounds: bool }`; the builder always sets `in_bounds: false`
- `Module.arrays: Vec<ArrayInfo>`
- `Env.arrays: Vec<Vec<i32>>`, sized on first use, persisting across calls
- `InterpError::BadBounds`, returned when an access marked `in_bounds` is out of range. This makes every later test check the range analysis.

**Rules:** order of evaluation is index, then (compound) element load, then right-hand side, operation, store. This matches compound assignment to `score(...)` today. A function containing either instruction is not pure. DCE removes an unused `ArrayLoad`, never an `ArrayStore`. SCCP treats a load as unknown.

- [ ] Failing tests: interpreter results for Review Focus 1 and 5; `a[f()] += 1` calls `f` once; an unused load disappears and a store stays; `verify` rejects a wrong index type, value type or `ArrayId`.
- [ ] Implement; commit.

### Task 4: Correct code at every level

**Files:** codegen `names.rs`, `lower.rs`, `isel.rs`, `emit.rs`, `regalloc.rs`; `scorch-sim` only if a command form is missing; `scorch-cli/tests/programs/array_*.sco`, `tests/gen/mod.rs`, `tests/differential.rs`; `docs/codegen.md`.

**Produces:** `Names::element(array_name: &str, index: i32) -> String`, giving `$a.<name>.<i>`.

**Rules:**
- `__/load` emits `scoreboard players add <element> O 0` for every element of every declared array, in declaration order, after the objective.
- Constant index in range: plain score operand. Constant index out of range after optimization: a read sets 0, a write emits nothing.
- Run-time index: one macro function per access through `macros::emit_macro_call`. Read: `scoreboard players operation <d> O = $a.<name>.$(v0) O`. Write: `execute if score <index> O matches 0..<N-1> run scoreboard players …`, with the guard omitted when `in_bounds`.
- Differential tests compare every element with `Env.arrays`.

- [ ] Failing e2e programs: `array_basic`, `array_bounds` (Focus 5), `array_alias` (Focus 1), `array_index_chain` (Focus 2), `array_hidden_write` (Focus 3), `array_recursion` (Focus 4), `array_bool`, `array_persist` (two calls).
- [ ] The program generator emits arrays of 1 to 8 elements with indexes both in and out of range.
- [ ] Implement; `SCORCH_FUZZ=300` passes. Controller runs the new programs on the real server. Commit.

### Task 5: Shared macro bodies

**Files:** create codegen `macroize.rs`; modify `isel.rs`, `opt_lower.rs`, `layout.rs`, `peephole.rs`; `docs/codegen.md`.

**Produces:** `pub fn macroize(files: &mut BTreeMap<String, Vec<String>>, ...)`, and marked lines: isel writes a run-time element as `$a.<name>.\u{1}<index holder>\u{1}`.

**Algorithm:** peephole, then macroize, then tail paste and dead-file removal once more.
1. In each file, find the first marked line `p`. Capture every index holder used at or after `p` that is not written between `p` and that use.
2. Replace `p..end` by one `execute store result storage S m.v<k> …` per captured holder and `function <macro> with storage S m`.
3. The macro body is the old `p..end`, with markers replaced by `$(v<k>)` and `$` put before the lines that have one.
4. A marked line whose holder was rewritten after `p` starts a nested macro at that line.

Before isel, pure instructions feeding an index move ahead of the block's first array access, so one macro can serve both. The first peephole never pastes a file with marked lines. Its rules, and if-conversion, treat a marked holder as possibly equal to any element of the same array.

- [ ] Failing tests: `t = a[i]; a[i] = a[j]; a[j] = t` uses one macro and two index stores; Focus 2 gives two nested macros; a branch on an element lands inside the macro; no `\u{1}` survives in any pack; Task 4 programs pass.
- [ ] Implement; `SCORCH_FUZZ=300` passes; commit.

### Task 6: Range facts and operand fusion

**Files:** create `scorch-opt/src/range.rs`, codegen `fuse.rs`; modify `manager.rs`, `liveness.rs`, `regalloc.rs`, `isel.rs`.

**Produces:**
- `pub fn mark_in_bounds(m: &mut Module) -> bool`, run once after the pass loop at `-O1` and `-O2`
- `pub fn fused_loads(f: &Function) -> BTreeMap<Value, (BlockId, usize)>`, mapping a load to its single user (the instruction count means the terminator)

**Range analysis:** one interval per value, i64 arithmetic, and the full `i32` range on possible overflow. A block parameter joins its incoming arguments, each narrowed by the comparison on its edge. Values are narrowed by dominating comparisons. Widening jumps to the constants in the function, then to the `i32` limits.

**Fusion:** a load with one user in the same block becomes a direct operand when no array store that may alias, `run`, `test` or call lies between. Its index stays live until the user. `+= -= *= /= %=` accept an unproven index (unset reads as 0, Q11). Comparisons, `min`, `max` and bool conditions need `in_bounds`. `a[i] = a[i] op x` becomes one line on the element.

- [ ] Failing tests: in bounds for `for i in 0..N`, a nested sieve loop, `j - 1` under `j > 0`, `x % N`; not in bounds for `i + 1` in `0..N`, a parameter, a product that may overflow; `s += a[i]` in a loop is one line in the macro; Focus 1, 3 and 5 stay correct at every level.
- [ ] Implement; `SCORCH_FUZZ=1000` never returns `BadBounds`; commit.

### Task 7: Loop unrolling (`-O2`)

**Files:** create `scorch-opt/src/unroll.rs`; modify `manager.rs`, `lib.rs`.

**Produces:** `pub struct Unroll { pub max_trip: u32, pub max_insts: usize }` with defaults 16 and 200, a `Pass` that runs after `Rotate`.

**Rule:** fully unroll an innermost loop with one latch whose trip count, simulated from constant start, step and limit, is at most `max_trip`, when trips times body size is at most `max_insts`. Values used after the loop go through `ssa_update::rewrite_uses`. Loops with `break` keep their exits.

- [ ] Failing tests: `for i in 0..8 { a[i] = i; }` compiles with no macro; trip counts 0, 1, 16 (unrolled) and 17 (not); a loop with `break`; a value used after the loop; order of `run` commands unchanged.
- [ ] Implement; `SCORCH_FUZZ=1000` passes; no existing benchmark rises; commit.

### Task 8: Load and store forwarding (`-O2`)

**Files:** create `scorch-opt/src/forward.rs`; modify `manager.rs`.

**Produces:** `pub struct Forward`, a `Pass`, within one block.

**Rule:** a load after a load or store of the same array and same index reuses the value. A store is dropped when the same element is stored again with no possible read between. Two indexes may alias unless they are different constants. `run`, `test` and calls to impure functions forget everything. Reuse of a *stored* value needs a constant in-range index or `in_bounds`, since an out-of-range write is not readable.

- [ ] Failing tests: one per sentence of the rule, plus Focus 1 and 3.
- [ ] Implement; `SCORCH_FUZZ=1000` passes; commit.

### Task 9: Benchmarks and docs

**Files:** create `bench/{sieve,insertion_sort,histogram}/`; modify `scorch-mc/tests/realgame.rs`, the benchmark count asserts in `cli.rs` and `differential.rs`, `README.md`, `AGENTS.md`.

**Rules:** each reference is what a skilled author would write: macros with several lines per index, constant holders, no bounds checks, and a header naming its tricks. Inputs stay under the 65,536 limit: sieve to 100, sort 16 values, histogram 64 values into 8 bins.

- [ ] DeepSeek writes the benchmarks and docs. The controller checks that each reference is honest and tunes the compiler where `-O2` loses.

### Task 10: Final verification (controller)

- [ ] `SCORCH_FUZZ=3000`, split over parallel seed ranges; the full real-game suite; `scorch bench`; a whole-branch review.
- [ ] Ask the user before merging `milestone-4` into master or pushing.

## Order

2 → 3 → 4 → 5 → 6 → 9 → 10. Tasks 7 and 8 touch only `scorch-opt`, so they run in parallel with 5 and 6 once 4 is merged; Task 8's `in_bounds` case is tested on hand-marked IR until 6 lands.
