# Scorch: an optimizing compiler for Minecraft datapacks

*Design spec, 2026-12-18. "Scorch" is a working title (score + torch).*

## 1. Intent

A for-fun learning project, not a product: build a real compiler, with parsing, type checking, an SSA IR, optimization passes and code generation, for a target where speed is measurable.

The target is the Minecraft Java Edition datapack. Its "language" is the command system: integer-only scoreboard math, no expressions, no blocks, no locals, loops by recursion, and every executed command costs tick time under a hard 65,536-command chain limit. People still write games, CPUs and pathfinders in it by hand.

Scorch lets you write normal-looking code and emits a datapack that runs **fewer commands than a careful human would write**. Fewer executed commands means a faster pack, and that is the claim the project lives or dies on.

## 2. Prior work and how Scorch stands out

Researched 2026-12-18:

| Tool | What it is | Output optimization |
|---|---|---|
| Sandstone (TS) | Library that generates commands | Control-flow lowering only |
| Kore (Kotlin) | Typed datapack DSL, broad coverage, active (2.29) | Opt-in execute-chain shortening, dead-function pruning; says speed is not the goal |
| Beet / Bolt / bolt-expressions (Python) | Toolchain + Python-flavored command language | Expression shortening with numbered temp scores |
| JMC | Small JS-like language | None claimed |
| Helix (TS, targets 26.3) | New (0.1.2), near-zero users | None claimed |
| Langcraft, Command Block Assembly, CMCFC | LLVM IR / C to datapack | Old versions, huge output, little optimization |
| Recrafted mcfunction-compiler | Fabric **mod** that speeds up execution at runtime | Runtime only, needs a mod |

**Gap:** nobody treats *executed-command count in vanilla* as the goal and proves results with numbers. Scorch's identity:

1. A real optimizing middle end (SSA, constant propagation, copy coalescing, condition fusion, inlining) aimed at the command cost model.
2. Measured results: a built-in simulator counts executed commands; a benchmark suite compares `-O0`, `-O2` and hand-written references. Numbers go in the README.
3. Built for the current version (26.4.1) and its modern features (`return`, `return run`, `execute if function`).
4. Explainable output: `scorch explain` shows source, IR after each pass, and emitted commands with costs.

## 3. Goals, non-goals, anti-goals

**Goals**
- Compile a small typed language to a working 26.4.1 datapack.
- At `-O2`, use fewer executed commands than hand-written references on every benchmark, or explain in the README why not.
- Correctness backed by differential testing (§8).
- Codebase that teaches: clear phases, each inspectable from the CLI.

**Non-goals**
- Typed wrappers for every game command, or JSON assets (loot tables, recipes, worldgen). Kore and Sandstone already do this well.
- Resource packs, Bedrock, mods.
- Speeding up entity-heavy commands (`@e[...]`): they cost the same whoever writes them.
- Money, users, marketing.

**Anti-goals** (failure even if it "works")
- An optimization that changes program behavior. A wrong answer beats no optimization in no case.
- Speed claims without a benchmark behind them.
- Output so mangled that a user can't map a command back to the source line (emit `# file:line` comments at `-g`, on by default).

## 4. Approaches considered

**Implementation language** (user picked **Rust**):
- **Rust (chosen):** enums plus exhaustive `match` fit ASTs and IRs; fast; compiles to WASM for a later web playground. Cost: slower to write early, and graph-shaped IR needs index-based arenas rather than references.
- TypeScript: fastest iteration, free browser playground, weaker at catching compiler bugs.
- Python: plugs into beet, but the weakest fit for a teaching compiler. Dropped.

**Compiler architecture** (my call):
- **Own front end + own SSA IR (chosen):** we own every pass, which is the point of the project.
- Compile LLVM IR (Langcraft-style): gets C/Rust for free, but the interesting work moves into LLVM and the output is huge. Rejected.
- Template-based emit with a peephole pass afterwards: simplest, but cannot do real data-flow optimization. This is what `-O0` is, plus peephole.

## 5. Constraints

- Target: Minecraft Java Edition **26.4.1** (released 2026-12-17), vanilla, no mods. Folder layout `data/<ns>/function/*.mcfunction`. Data pack version **129.0**, read from the server jar's `version.json`; the builder confirms the exact `pack.mcmeta` shape (recent versions use `min_format`/`max_format`) against the real server.
- Scoreboard values are 32-bit signed ints and wrap on overflow. Scorch `int` matches.
- Scoreboard `/=` and `%=` are believed to be floor division and floor modulo (Java `floorDiv`/`floorMod`), not truncation. Scorch's `/` and `%` are defined to match the game, whatever the game does. Verify in-game in milestone 1; also verify divide-by-zero behavior and define the language semantics to match.
- Default `maxCommandChainLength` is 65,536. The simulator enforces it. **This is a hard ceiling per invocation**: it counts executed commands, so no loop lowering avoids it. A program that exceeds it is a runtime error. The simulator reports "chain limit exceeded" with the source location, and in-game the rest of the chain is silently dropped. Spreading work across ticks is out of scope for v1 (my call: it changes program semantics and deserves its own design). Benchmark inputs are chosen to stay well under the limit.
- `scoreboard players add` and `remove` take only non-negative amounts (believed 0 to 2³¹−1). Codegen picks `add` or `remove` by sign, and −2³¹ goes through a constant holder.
- Runs on Windows. Rust stable.

## 6. The language (v1)

Rust-flavored syntax, file extension `.sco`. One source directory compiles to one datapack with one namespace.

```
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

fn fib(n: int) -> int {            // recursion is allowed
    if n < 2 { return n; }
    return fib(n - 1) + fib(n - 2);
}
```

**Types:** `int` (32-bit, wrapping), `bool`, unit. No floats, arrays, structs or strings in v1.

**Bindings:** `let` (immutable), `var` (mutable), `const` (global compile-time constant).

**Statements:** `if / else if / else`, `while`, `for i in a..b` (exclusive; `a..=b` inclusive), `break`, `continue`, `return`, assignment and compound assignment (`+= -= *= /= %=`).

**Expressions:** `+ - * / %`, comparisons, `&& || !` (short-circuit), unary minus, calls, builtins `min(a, b)` / `max(a, b)` (they map to the `<` / `>` scoreboard operations).

**Functions:** `fn` is private: names are mangled and may be inlined away. `export fn` gets the stable name `<ns>:<name>`, callable from commands. Exported parameters and return values use a documented convention (params and the result in fixed score holders such as `$<name>.arg0` and `$<name>.ret`) so hand-written commands can call them. `#[tick]` and `#[load]` add a function to the `minecraft:tick` / `minecraft:load` tags; these take no params.

**Game interop (v1):**
- `run "<command>";`: emit a raw command verbatim.
- `test("<execute condition>")` as a `bool`: becomes `execute if <condition>`, for example `test("entity @s[tag=boss]")`.
- `score("<holder>", "<objective>")`: read or write an existing scoreboard value as an `int` place. Treated as volatile: the optimizer never caches it across a `run`, `test`, call, or another `score` write.
- Raw commands run in whatever execution context (`@s`, position) the calling command set up. Scorch does not model context.
- **Re-entry rule** (my call): raw `run`/`test` text may call `export fn`s, directly or through tags, but never private functions; private names are mangled and undocumented. For score allocation and inlining, every `run`/`test` is treated as a call to *every* exported function. That keeps static slots sound: a slot is never shared between a value live across a `run` and any slot an exported function's call tree uses.
- `run` and `test` take **string literals only** in v1. Interpolating computed values, such as `run "tp @s {x} 64 {z}"`, compiles to a macro function call (`function ... with storage ...`). It's planned for milestone 3 and documented as costly, because macro lines are re-parsed on each call.

**Source files** (my call): every `.sco` file in the source directory shares one flat namespace-wide scope. No imports in v1. Duplicate top-level names are an error.

## 7. Compiler architecture

Cargo workspace. Crates, which the builder can split differently:

```
scorch-syntax   lexer, parser, AST, spans, diagnostics
scorch-sema     name resolution, type checking -> typed AST
scorch-ir       SSA IR, AST->IR lowering, verifier, printer
scorch-opt      optimization passes + pass manager
scorch-codegen  out-of-SSA, score allocation, CFG->functions, emit
scorch-sim      mcfunction simulator + command counter
scorch-cli      `scorch` binary
```

### Pipeline

1. **Lex + parse:** hand-written lexer and recursive-descent parser, with Pratt parsing for expressions. Errors carry spans; rendered with `ariadne` or `codespan-reporting` (builder's choice).
2. **Semantic analysis:** scopes, types, `var` vs `let` mutability, missing-return checks, call graph.
3. **Lower to IR:** a CFG of basic blocks in SSA form with **block parameters** instead of phi nodes (Cranelift style; simpler to build and transform in Rust). Values and blocks live in index arenas. Instructions are simple three-address ops: `iconst`, `add/sub/mul/div/rem`, `min/max`, `cmp`, `call`, `score_load/score_store` (volatile), `raw_cmd`, `raw_test`. Terminators are `jump`, `branch`, `return`. An IR verifier runs after every pass in debug builds.
4. **Optimize** (`-O0` runs none, `-O1` the cheap ones, `-O2` all):
   - Constant folding and sparse conditional constant propagation.
   - Algebraic simplification (`x+0`, `x*1`, `x*0`, `x-x`, ...).
   - Copy propagation and dead code elimination.
   - CFG simplification: merge straight-line blocks, remove empty blocks, fold constant branches.
   - Inlining of small and single-call private functions, under a size budget.
   - Unrolling of loops with small constant trip counts, under a size budget.
5. **Codegen:**
   - **Out of SSA and score allocation:** each value maps to a fake-player score on one objective (`__<ns>` by default). Liveness-based coalescing removes the `scoreboard players operation a = b` copies that naive codegen produces; these copies are the biggest waste in hand-written and naive output. Graph coloring also minimizes the number of distinct holders. Non-recursive functions get static slots, kept non-overlapping along call-graph paths. **Recursive functions** (detected as call-graph SCCs) save live values to a frame stack in data storage around recursive calls: correct but slow, and the docs say so.
   - **Instruction selection** with the cost model:
     - add or subtract a constant: `scoreboard players add/remove` (1 command; pick by sign, and verify the allowed argument range).
     - Multiply, divide or modulo by a constant: operate against a constant holder (`#c<N>`) set once in a generated load function.
     - Compare and branch: fuse into the condition, as in `execute if score $a __ns < $b __ns run ...`, or `matches` ranges against constants. A `bool` is only materialized into a score when it is stored or returned.
     - `&&` chains become a single `execute if ... if ... run`.
   - **CFG to function files:** after block merging, each remaining block that is a branch or loop target becomes one `.mcfunction`. Lowering is **continuation-passing**: `execute if <cond> run return run function <then>` exits the current block's function, so the then-function must itself call (or contain) the join block, while the else path continues inline and reaches the join normally. This means no second check, at the price of possibly duplicating small join blocks; the builder picks a duplication budget versus emitting the join as its own function. Loops become a header function that calls itself at the end of the body. `return run function` is *not* a true tail call: each iteration still enters a new function frame. Milestone 1 measures the maximum recursion depth on 26.4.1. If it is below what the chain limit allows, loops get partly unrolled bodies, several iterations per call, to stay under the depth limit.
   - **Peephole** over the emitted commands: drop self-copies, merge `execute` prefixes, inline one-line functions at the call site.
   - **Emit:** `pack.mcmeta`, function files, tag JSON, the generated load function (constants and objective creation), and optionally a `.zip`.

### Cost model

The unit is the **executed command**: every command line the game runs counts 1, including `function`, `return` and each `execute ... run` line. Nested commands run by `execute ... run` count once. This matches how the game counts toward `maxCommandChainLength`; verify that during milestone 1. The cost model lives in one module so it can be tuned.

**What "beats a human" means** (my call): the primary, falsifiable metric is the executed-command count in the simulator, because it is deterministic and is exactly what the chain limit spends. A secondary sanity check times each benchmark in a real world (many iterations under `/tick sprint`, or the server's function profiler, if 26.4.1 exposes one) to make sure count wins aren't eaten by expensive commands such as `function` calls versus `scoreboard` ops. Hand-written references use the known community idioms (constant holders, `matches` ranges, `execute store`, `return run` early exits), not strawmen. Each reference gets a header comment naming the tricks it uses.

## 8. Simulator and testing

**`scorch-sim`** is an interpreter for exactly the command subset Scorch emits: `scoreboard` (objectives, set, add, remove, operation, get), `execute` (`if/unless score` with comparisons and `matches`, `store result score`, `run`), `function`, `return` / `return run` / `return fail`, `data` storage for the recursion stack, and `say`/`tellraw` captured as output. It runs a function, reports the executed-command count, enforces the chain limit, and fails loudly on any command it doesn't understand. Raw `run`/`test` commands are recorded and stubbed: tests supply their results.

**Testing layers**
- Unit tests per phase; `insta` snapshot tests for the AST, IR after each pass, and emitted files.
- **Reference interpreter** on the IR: it defines the language's meaning.
- **Differential testing:** for every test program and every opt level, IR-interpreter result == simulator result on the emitted pack. `proptest`-generated random programs run the same check. This is the main defense against the "optimizer changes behavior" anti-goal.
- **Real-game check:** a script starts a vanilla 26.4.1 server (Java required), installs the pack, runs functions over RCON and reads scores back with `scoreboard players get`. It runs on demand, not on every test run, and confirms the simulator matches the game. Environment (set up 2026-12-18, user approved): `tools/server/server.jar` (26.4.1, SHA-1 verified), `tools/jdk25/` (Temurin 25.0.5.1, unpacked zip, not on PATH; the system default stays Java 21), EULA accepted in `tools/server/eula.txt`, `server-ip=127.0.0.1`, flat world. RCON is off; the milestone 1 plan turns it on with a locally generated password kept out of git. `tools/` is gitignored. Milestone 1 also uses it to settle the open semantics questions in §5 and §7.

## 9. CLI

```
scorch build <src-dir> -o <out-dir> [-O0|-O1|-O2] [--zip] [--ns <namespace>]
scorch run   <src-dir> <fn> [args...]     # simulate; prints result + command count
scorch bench [--compare]                   # benchmark table: O0 vs O2 vs hand-written
scorch explain <src-dir> <fn>             # source, IR per pass, emitted commands, cost
```

## 10. Benchmarks

`bench/` holds programs, each with a hand-written mcfunction reference written the way a skilled datapack author would: sum of squares, iterative fib, recursive fib, gcd, integer sqrt (Newton), collatz steps, fast exponentiation mod m, primality by trial division. Metrics: executed commands for fixed inputs (primary), function file count, total lines. `scorch bench` prints a table. The README carries it.

## 11. Milestones

1. **End to end, naive:** parser, sema, AST-to-IR, `-O0` codegen, simulator, `run`, and the real-game script. Settle the open semantics (division, divide by zero, add/remove range, recursion depth, cost counting). Done when sum_squares runs in the simulator and in a real 26.4.1 world with the same result.
2. **Optimizer:** SSA passes, score coalescing, condition fusion, peephole, the IR interpreter, differential tests, the benchmark suite with hand-written references, `explain`. Done when `-O2` beats or matches every hand-written reference, with any losses explained.
3. **Completeness:** recursion via the storage stack, `export` calling convention, `run`/`test` interpolation via macros, error-message quality, README with numbers.
4. **Later, not planned yet:** fixed-point numbers, arrays (storage plus macros, or function trees), structs, WASM web playground.

## 12. Left to the builder

- Crate split, AST/IR data-structure details, arena library or hand-rolled.
- Diagnostics library, CLI library (`clap` expected).
- Exact mangling scheme and holder naming, as long as it's documented and namespaced.
- Inline and unroll budgets.
- Benchmark input values.
- Anything marked "verify" in §5 and §7 gets settled empirically in milestone 1, and the language semantics follow the game.
