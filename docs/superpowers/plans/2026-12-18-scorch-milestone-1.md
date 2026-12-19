# Scorch Milestone 1 (End to End, Naive) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Compile a `.sco` source directory to a working Minecraft 26.4.1 datapack at `-O0`, run it in a command-counting simulator, and prove the simulator and a real server agree on `sum_squares`.

**Architecture:** A Cargo workspace with one crate per phase: syntax (lexer, parser, AST), sema (names, types, call graph), IR (SSA with block parameters, built with Braun et al.'s on-the-fly algorithm), codegen (naive one-holder-per-value, continuation-passing block functions), sim (parses and runs mcfunction text, counts commands), mc (drives a real server over RCON), and cli (driver plus `scorch` binary). Real-game semantics probes run first, so the simulator is built on measured facts.

**Tech Stack:** Rust 1.93 (edition 2024), `clap` 4 (CLI), `ariadne` (diagnostics), `insta` (snapshot tests), `tempfile` (dev). Real server: `tools/server/server.jar` (26.4.1) run with `tools/jdk25/bin/java.exe`.

**Spec:** `docs/superpowers/specs/2026-12-18-scorch-design.md`

## Global Constraints

- Target Minecraft Java Edition **26.4.1**, vanilla, no mods. Data pack version **129.0**. Functions live at `data/<ns>/function/*.mcfunction`.
- Scorch `int` is 32-bit signed and wraps on overflow. `/` and `%` mean exactly what scoreboard `/=` and `%=` do in 26.4.1, as recorded in `docs/semantics.md` (Task 2).
- `maxCommandChainLength` defaults to 65,536 and is a hard ceiling. Exceeding it is a runtime error in the simulator, reported with the function name.
- One scoreboard objective per pack: `__<ns>`. Holder names are documented in `docs/codegen.md` (Task 10).
- `run`/`test` take string literals only. A newline inside one is a compile error.
- Every emitted command derived from source is preceded by a `# <file>:<line>` comment whenever the line changes (the `-g` default).
- No recursion in milestone 1: a call-graph cycle is a compile error naming the cycle.
- Milestone 1 only: `export fn` and `#[tick]`/`#[load]` functions take no parameters, which is a compile error otherwise. Exported functions may return a value in holder `$<name>.ret`.
- `tools/` stays gitignored. The RCON password lives only in `tools/server/server.properties`.
- Runs on Windows. Paths in code use `std::path`, never hard-coded `/`.

## Review Focus

1. **Out-of-range and edge literals.** `-2147483648` must compile to that value; `2147483648` alone, or larger, is a compile error with a span. Test in Task 7.
2. **Invalid names reaching the pack.** A namespace or `export fn` name outside `[a-z0-9_]` must give a compile error, not a pack the game refuses to load. Test in Task 7 (fn names) and Task 11 (namespace).
3. **Duplicate definitions across files.** Two `.sco` files defining the same top-level name must give an error naming both locations. Test in Task 7.
4. **Runaway loops.** `while true {}` must stop at the chain limit with a "chain limit exceeded in <function>" error, not hang. Test in Task 4 (sim) and Task 12 (end to end).
5. **Control flow after `return`, `break` or `continue`.** Unreachable statements must not crash IR building. A non-unit function where some path falls off the end is a sema error. Tests in Task 7 and Task 9.

---

## File Structure

```
Cargo.toml                       workspace
crates/scorch-mc/                real server driver (Tasks 1-2)
  src/lib.rs  src/rcon.rs  src/server.rs  src/main.rs
crates/scorch-sim/               simulator (Tasks 3-4)
  src/lib.rs  src/cmd.rs  src/parse.rs  src/pack.rs  src/machine.rs  src/cost.rs
crates/scorch-syntax/            Tasks 5-6
  src/lib.rs  src/span.rs  src/diag.rs  src/token.rs  src/lexer.rs  src/ast.rs  src/parser.rs
crates/scorch-sema/              Task 7
  src/lib.rs  src/check.rs  src/callgraph.rs
crates/scorch-ir/                Tasks 8-9
  src/lib.rs  src/ir.rs  src/print.rs  src/verify.rs  src/build.rs
crates/scorch-codegen/           Tasks 10-11
  src/lib.rs  src/names.rs  src/lower.rs  src/emit.rs
crates/scorch-cli/               Tasks 11-12
  src/lib.rs (driver)  src/main.rs  tests/e2e.rs  tests/programs/*.sco
probes/semantics/                hand-written probe datapack (Task 2)
examples/sum_squares/main.sco    Task 12
docs/semantics.md  docs/codegen.md
```

---

### Task 1: Workspace + real-server driver

**Files:**
- Create: `Cargo.toml`, `crates/scorch-mc/Cargo.toml`, `crates/scorch-mc/src/{lib.rs,rcon.rs,server.rs,main.rs}`

**Interfaces:**
- Produces:
  - `rcon::encode_packet(id: i32, kind: i32, body: &str) -> Vec<u8>` and `rcon::decode_packet(buf: &[u8]) -> Option<(Packet, usize)>`, where `Packet { id: i32, kind: i32, body: String }`. Format: little-endian `len, id, type`, body bytes, two NULs. Types: 3 = login, 2 = command, 0 = response.
  - `Rcon::connect(addr: &str, password: &str) -> io::Result<Rcon>`, `Rcon::exec(&mut self, cmd: &str) -> io::Result<String>`
  - `server::setup(tools: &Path) -> io::Result<()>`: writes into `tools/server/server.properties` `enable-rcon=true`, `rcon.port=25575`, `rcon.password=<24 random alphanumerics>` (only if not already set), `broadcast-rcon-to-ops=false`, keeping existing keys.
  - `McServer::start(tools: &Path) -> io::Result<McServer>`: spawns `tools/jdk25/bin/java.exe -Xmx2G -jar server.jar nogui` with cwd `tools/server`, waits for a stdout line containing `Done (` (timeout 180 s), then connects RCON with the password read from `server.properties`.
  - `McServer::cmd(&mut self, c: &str) -> io::Result<String>`, `McServer::install_pack(&mut self, pack_dir: &Path, name: &str) -> io::Result<()>` (copies to `tools/server/world/datapacks/<name>`, replacing an existing copy, then runs `reload`), `McServer::get_score(&mut self, holder: &str, obj: &str) -> io::Result<Option<i32>>` (parses `"<holder> has <n> [<obj>]"`), `McServer::stop(self)` (`stop` command, then wait for exit).
  - Binary `scorch-mc` with subcommands `setup`, `exec <command>` (starts, runs one command, prints, stops).
  - Helper `pub fn tools_dir() -> PathBuf`: `<workspace root>/tools`, found via `CARGO_MANIFEST_DIR` and `../..`.

- [ ] **Step 1: Write failing unit tests in `rcon.rs`**

```rust
#[test] fn encode_login_packet() {
    let p = encode_packet(7, 3, "pw");
    assert_eq!(&p[0..4], &(4 + 4 + 2 + 2i32).to_le_bytes());
    assert_eq!(&p[4..8], &7i32.to_le_bytes());
    assert_eq!(&p[8..12], &3i32.to_le_bytes());
    assert_eq!(&p[12..], b"pw\0\0");
}
#[test] fn decode_roundtrip_and_partial() {
    let p = encode_packet(1, 0, "hello");
    assert_eq!(decode_packet(&p[..5]), None);
    let (pk, used) = decode_packet(&p).unwrap();
    assert_eq!((pk.id, pk.kind, pk.body.as_str(), used), (1, 0, "hello", p.len()));
}
```
Also, in `server.rs`: `#[test] fn score_reply_parsing()` asserts `parse_score_reply("#r has 285 [test]") == Some(285)` and `parse_score_reply("Can't get value of #r for test; none is set") == None`.

- [ ] **Step 2: Run `cargo test -p scorch-mc`.** Expected: FAIL (functions not defined).
- [ ] **Step 3: Implement** the interfaces above. Generate the password from `std::collections::hash_map::RandomState` hashed with the current time; no `rand` dependency.
- [ ] **Step 4: Run `cargo test -p scorch-mc`.** Expected: PASS.
- [ ] **Step 5: Live check (manual, slow).** Run `cargo run -p scorch-mc -- setup`, then `cargo run -p scorch-mc -- exec "seed"`. Expected: prints `Seed: [...]`, and the server process exits afterwards. The first run generates the world and can take a minute or two.
- [ ] **Step 6: Commit** `feat(mc): RCON client and real server driver`.

---

### Task 2: Semantics probes on the real server

**Files:**
- Create: `probes/semantics/pack.mcmeta`, `probes/semantics/data/probe/function/*.mcfunction`, `crates/scorch-mc/src/probe.rs`, `docs/semantics.md`
- Modify: `crates/scorch-mc/src/main.rs` (add `probe` subcommand)

**Interfaces:**
- Consumes: `McServer` from Task 1.
- Produces: `docs/semantics.md`, a table of measured facts that Task 4 encodes and later tasks cite: **Q1** division and modulo rounding, **Q2** divide and modulo by zero (result and whether the command fails), **Q3** whether `scoreboard players add` accepts negatives (does the function still load?), **Q4** overflow wrapping, **Q5** `execute store success` vs `store result` values for `if score` and `if entity` (0 and 3 matches), **Q6** maximum `function` nesting depth for plain `function` and for `return run function`, **Q7** what counts toward the chain limit (plain line, `execute ... run X`, `function` line, comment), **Q8** whether `return run function X` stops the rest of the caller, **Q9** the exact `pack.mcmeta` shape the server accepts without warnings, **Q10** the gamerule name for the chain limit in 26.4.1 (list gamerules with `/gamerule` and check; it may have been renamed).

- [ ] **Step 1: Write the probe pack.** One function per question, each writing its answers to holders on objective `probe`, e.g. `scoreboard players set a probe 7`, `scoreboard players set b probe -2`, `scoreboard players operation a probe /= b probe`. Probe functions:
  - Q3 lives in its own file `probe:addneg`. If the line fails to parse, the server drops that function, and the probe reports "missing".
  - Q6 uses a counter plus self-recursion, with the chain limit raised to 10,000,000 for the probe and restored to 65,536 afterwards.
  - Q7 sets the limit to 10 and runs a function of 15 counting lines of mixed kinds, then reads how far the counter got.
  - Q5 summons and kills 3 marker entities, so the probe leaves nothing behind.
- [ ] **Step 2: Implement `probe::run(server: &mut McServer) -> Vec<(String, String)>`.** It installs the pack, runs each probe function, reads the holders back, and also reports any `Unknown function` replies.
- [ ] **Step 3: Run `cargo run -p scorch-mc -- probe`.** Expected: a filled table printed for Q1–Q10, with no RCON errors.
- [ ] **Step 4: Write `docs/semantics.md`.** One row per question: question, probe used, measured answer, and what Scorch does because of it. Defaults to check against: floor division and modulo; divide by zero leaves the target unchanged; `add` rejects negatives; overflow wraps; every executed line counts 1. Where a measurement differs from a default, say so in bold.
- [ ] **Step 5: Commit** `docs: measured 26.4.1 command semantics`.

---

### Task 3: Simulator command parser

**Files:**
- Create: `crates/scorch-sim/Cargo.toml`, `src/lib.rs`, `src/cmd.rs`, `src/parse.rs`

**Interfaces:**
- Produces (in `cmd.rs`):
  - `enum Cmd { ObjectiveAdd(String), Set(Holder, i32), Add(Holder, i32), Remove(Holder, i32), Get(Holder), Op(Holder, OpKind, Holder), Execute(Vec<ExecPart>, Option<Box<Cmd>>), Function(ResLoc), FunctionTag(ResLoc), Return(i32), ReturnFail, ReturnRun(Box<Cmd>), Raw(String) }`
  - `struct Holder { name: String, obj: String }`
  - `enum OpKind { Assign, Add, Sub, Mul, Div, Mod, Min, Max, Swap }`, for `= += -= *= /= %= < > ><`
  - `enum ExecPart { If(Cond), Unless(Cond), StoreResult(Holder), StoreSuccess(Holder) }`
  - `enum Cond { ScoreCmp(Holder, CmpKind, Holder), ScoreMatches(Holder, Range), Raw(String) }`, with `CmpKind { Lt, Le, Eq, Ge, Gt }` and `Range { min: Option<i32>, max: Option<i32> }`
  - `struct ResLoc(String)`, normalized to `ns:path`
  - `parse.rs`: `pub fn parse_line(line: &str) -> Result<Option<Cmd>, ParseError>` returns `None` for blank and `#` lines and an error for `$` macro lines. Any command whose first word isn't in the subset becomes `Cmd::Raw(line)`. An `execute if/unless` condition that isn't `score` becomes `Cond::Raw(text up to " run " or end)`.

- [ ] **Step 1: Write failing tests in `parse.rs`**

```rust
#[test] fn parses_operation() {
    assert_eq!(parse_line("scoreboard players operation $a __d += $b __d").unwrap(),
        Some(Cmd::Op(h("$a","__d"), OpKind::Add, h("$b","__d"))));
}
#[test] fn parses_execute_chain() {
    let c = parse_line("execute if score $i __d matches ..9 unless score $a __d = $b __d run function d:__/f0/b1").unwrap().unwrap();
    assert_eq!(c, Cmd::Execute(vec![
        ExecPart::If(Cond::ScoreMatches(h("$i","__d"), Range{min:None,max:Some(9)})),
        ExecPart::Unless(Cond::ScoreCmp(h("$a","__d"), CmpKind::Eq, h("$b","__d")))],
        Some(Box::new(Cmd::Function(ResLoc("d:__/f0/b1".into()))))));
}
#[test] fn store_success_with_raw_condition() {
    let c = parse_line("execute store success score $v __d if entity @s[tag=boss]").unwrap().unwrap();
    assert_eq!(c, Cmd::Execute(vec![ExecPart::StoreSuccess(h("$v","__d")),
        ExecPart::If(Cond::Raw("entity @s[tag=boss]".into()))], None));
}
#[test] fn comments_blank_raw_and_macro() {
    assert_eq!(parse_line("# main.sco:3").unwrap(), None);
    assert_eq!(parse_line("   ").unwrap(), None);
    assert_eq!(parse_line("say hi").unwrap(), Some(Cmd::Raw("say hi".into())));
    assert!(parse_line("$say $(x)").is_err());
}
#[test] fn matches_ranges() { /* "5" -> 5..5, "5.." -> min 5, "..-3" -> max -3, "-2..7" */ }
#[test] fn return_forms() { /* "return 0", "return fail", "return run function d:x" */ }
```
- [ ] **Step 2: Run `cargo test -p scorch-sim`.** Expected: FAIL.
- [ ] **Step 3: Implement** a whitespace tokenizer plus recursive descent over `execute` parts. Holders are taken as literal strings, selectors included; the simulator does not resolve selectors.
- [ ] **Step 4: Run `cargo test -p scorch-sim`.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(sim): mcfunction subset parser`.

---

### Task 4: Simulator machine, pack loading, cost counting

**Files:**
- Create: `crates/scorch-sim/src/{pack.rs,machine.rs,cost.rs}`

**Interfaces:**
- Consumes: `Cmd` and `parse_line` (Task 3); the facts in `docs/semantics.md` (Task 2).
- Produces:
  - `pack::Pack { functions: HashMap<String, Vec<Cmd>>, tags: HashMap<String, Vec<String>> }` and `pack::load_pack(dir: &Path) -> Result<Pack, SimError>`. It reads `data/<ns>/function/**/*.mcfunction` and `data/<ns>/tags/function/*.json` (`{"values":[...]}`); the key is `ns:relative/path` without the extension. It errors on any parse error, with file and line.
  - `machine::Machine::new(pack: Pack) -> Machine`, with fields `pub raw_log: Vec<String>`, `pub stubs: HashMap<String, bool>` (raw condition text → result), `pub chain_limit: u64` (default 65,536), `pub depth_limit: Option<u32>` (from Q6).
  - `Machine::call(&mut self, func: &str) -> Result<RunStats, SimError>`, `Machine::run_tag(&mut self, tag: &str) -> Result<RunStats, SimError>`, `Machine::score(&self, holder: &str, obj: &str) -> Option<i32>`, `Machine::set_score(&mut self, holder: &str, obj: &str, v: i32)`
  - `RunStats { commands: u64, max_depth: u32 }`
  - `SimError::{ChainLimit { function: String }, DepthLimit { function: String }, UnknownFunction(String), UnstubbedCondition(String), MissingObjective(String), Parse { file: PathBuf, line: usize, msg: String }}`
  - `cost.rs`: `pub fn cost_of(cmd: &Cmd) -> u64` implementing Q7. Default: 1 per executed line; a nested `run` command does not count again.
- Semantics (encode from Q1–Q8, cite the row in a comment): Div/Mod per Q1 and Q2. Ops on an objective that doesn't exist → `MissingObjective`. Reading an unset holder in `Op` behaves as the game does (look up whether it counts as 0 or fails; add a Q11 row to `docs/semantics.md` if Task 2 didn't cover it, and probe it). `Execute` with no `run` returns the condition's value, so `store result`/`store success` follow Q5. A raw command adds to `raw_log` and costs 1. A raw condition with no stub → `UnstubbedCondition`. `return run` per Q8.

- [ ] **Step 1: Write failing tests in `machine.rs`**, building packs in a `tempfile` dir with a test helper `pack_from(&[("d:main", "...lines...")])`:

```rust
#[test] fn loop_sums_squares() {   // hand-written loop from the spec
    let mut m = machine(&[("d:main", "scoreboard objectives add v dummy\nscoreboard players set $t v 0\nscoreboard players set $i v 0\nfunction d:loop"),
        ("d:loop", "scoreboard players operation $x v = $i v\nscoreboard players operation $x v *= $i v\nscoreboard players operation $t v += $x v\nscoreboard players add $i v 1\nexecute if score $i v matches ..9 run function d:loop")]);
    let s = m.call("d:main").unwrap();
    assert_eq!(m.score("$t", "v"), Some(285));
    assert_eq!(s.commands, 4 + 10 * 5);   // adjust only if Q7 says otherwise
}
#[test] fn runaway_hits_chain_limit() {
    let mut m = machine(&[("d:spin", "function d:spin")]);
    m.depth_limit = None;
    assert!(matches!(m.call("d:spin"), Err(SimError::ChainLimit { .. })));
}
#[test] fn division_matches_semantics_doc() { /* -7 /= 2 and -7 %= 2 and x /= 0, values from Q1/Q2 */ }
#[test] fn overflow_wraps() { /* 2147483647 + 1 == i32::MIN */ }
#[test] fn store_success_uses_stub() { /* stub "entity @s[tag=boss]" = true -> holder 1; missing stub -> UnstubbedCondition */ }
#[test] fn return_run_stops_caller() { /* line after `return run function d:x` must not run (per Q8) */ }
#[test] fn tags_run_in_order() { /* minecraft:load tag with two functions */ }
#[test] fn raw_commands_logged() { /* "say hi" -> raw_log == ["say hi"], costs 1 */ }
```
The runaway test must finish in under a second; the counter checks happen every command.
- [ ] **Step 2: Run `cargo test -p scorch-sim`.** Expected: FAIL.
- [ ] **Step 3: Implement.** Run functions with an explicit frame stack (`Vec<(func, pc)>`), not Rust recursion, so deep chains can't overflow the Rust stack.
- [ ] **Step 4: Run `cargo test -p scorch-sim`.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(sim): machine, pack loader, command counting`.

---

### Task 5: Spans, diagnostics, lexer

**Files:**
- Create: `crates/scorch-syntax/Cargo.toml`, `src/{lib.rs,span.rs,diag.rs,token.rs,lexer.rs}`

**Interfaces:**
- Produces:
  - `span::FileId(u32)`, `span::Span { file: FileId, start: u32, end: u32 }` (byte offsets), `span::SourceMap { add(&mut self, path: PathBuf, text: String) -> FileId, line_of(&self, span: Span) -> (String /*file name*/, u32 /*1-based line*/), path(..), text(..) }`
  - `diag::Diagnostic { code: &'static str, message: String, primary: Span, labels: Vec<(Span, String)> }`, `diag::render(diags: &[Diagnostic], map: &SourceMap) -> String` via `ariadne`, colors off when not a TTY
  - `token::{Token { kind: TokenKind, span: Span }, TokenKind}`. Kinds: `Ident(String)`, `Int(u64)`, `Str(String)` (escapes `\"` `\\` `\n`), keywords `fn export let var const if else while for in break continue return true false`, punctuation `( ) { } [ ] , ; : -> = += -= *= /= %= + - * / % == != < <= > >= && || ! .. ..= #`, `Eof`
  - `lexer::lex(file: FileId, src: &str) -> Result<Vec<Token>, Diagnostic>`. Skips `//` and nested `/* */` comments. `_` allowed in ints (`1_000`). An int literal above `u32::MAX` is an error (code `E0001`). An unterminated string is `E0002`; an unknown character is `E0003`.

- [ ] **Step 1: Write failing tests**: `lexes_function_header` (the `export fn sum_squares(n: int) -> int {` token sequence), `range_operators` (`0..n` and `0..=n` give `Int, DotDot, Ident` / `Int, DotDotEq, Ident`), `string_escapes`, `ints_with_underscores`, `nested_block_comment`, `error_codes` (asserts E0001/E0002/E0003 and the error spans).
- [ ] **Step 2: Run `cargo test -p scorch-syntax`.** Expected: FAIL.
- [ ] **Step 3: Implement** a hand-written byte-cursor lexer.
- [ ] **Step 4: Run `cargo test -p scorch-syntax`.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(syntax): spans, diagnostics, lexer`.

---

### Task 6: AST + parser

**Files:**
- Create: `crates/scorch-syntax/src/{ast.rs,parser.rs}`

**Interfaces:**
- Consumes: `Token`, `Span`, `Diagnostic` (Task 5).
- Produces (`ast.rs`):
  - `File { items: Vec<Item> }`; `Item::Fn(FnDecl) | Item::Const(ConstDecl)`
  - `FnDecl { name: Ident, export: bool, attrs: Vec<Ident> /* "tick" | "load" */, params: Vec<(Ident, TypeName)>, ret: Option<TypeName>, body: Block, span: Span }`
  - `ConstDecl { name: Ident, ty: TypeName, value: Expr, span }`; `TypeName::{Int, Bool}`; `Ident { name: String, span }`
  - `Block { stmts: Vec<Stmt>, span }`
  - `Stmt::{Let { name, mutable: bool, ty: Option<TypeName>, init: Expr }, Assign { target: Place, op: Option<BinOp>, value: Expr }, Expr(Expr), If { cond, then: Block, els: Option<Box<Stmt>> /* If or Block */ }, While { cond, body }, For { var: Ident, from: Expr, to: Expr, inclusive: bool, body }, Break, Continue, Return(Option<Expr>), Run(StrLit), Block(Block)}`, each with a span. `StrLit { value: String, span }`.
  - `Place::{Var(Ident), Score { holder: StrLit, obj: StrLit }}`
  - `Expr { id: ExprId, kind: ExprKind, span }`, where `ExprId(u32)` is unique per file parse, assigned by the parser
  - `ExprKind::{Int(u64), Bool(bool), Var(Ident), Unary(UnOp, Box<Expr>), Binary(BinOp, Box<Expr>, Box<Expr>), Call(Ident, Vec<Expr>), Score { holder: StrLit, obj: StrLit }, Test(StrLit)}`
  - `UnOp::{Neg, Not}`; `BinOp::{Add, Sub, Mul, Div, Rem, Eq, Ne, Lt, Le, Gt, Ge, And, Or}`
  - `parser::parse_file(file: FileId, tokens: &[Token], next_id: &mut u32) -> Result<File, Vec<Diagnostic>>`. `next_id` is shared across files so `ExprId`s are unique per program.
- Precedence, low to high: `||`, `&&`, comparisons (non-associative: `a < b < c` is error `E0101`), `+ -`, `* / %`, unary `- !`, call/primary. `min` and `max` parse as ordinary calls (sema resolves them as builtins). `score(...)` and `test(...)` must take string literals (`E0102` otherwise). Nesting deeper than 256 levels is error `E0103` (nesting too deep) and stops parsing that file. Attributes are `#[ident]` before `fn`. Recover at `;` and `}` and report multiple errors.

- [ ] **Step 1: Write failing tests** with `insta::assert_debug_snapshot!`: `parses_spec_example` (the whole §6 example from the spec, minus `fib`), `precedence` (`1 + 2 * 3 < 4 && !b || c`), plus assertion tests `chained_comparison_is_error` (E0101), `score_needs_literals` (E0102) and `recovers_multiple_errors` (two broken statements → two diagnostics).
- [ ] **Step 2: Run `cargo test -p scorch-syntax`.** Expected: FAIL.
- [ ] **Step 3: Implement** recursive descent for statements and Pratt parsing for expressions.
- [ ] **Step 4: Run `cargo test -p scorch-syntax`, then `cargo insta review`.** Check the snapshots by eye, then accept. Expected: PASS.
- [ ] **Step 5: Commit** `feat(syntax): AST and parser`.

---

### Task 7: Semantic analysis

**Files:**
- Create: `crates/scorch-sema/Cargo.toml`, `src/{lib.rs,check.rs,callgraph.rs}`

**Interfaces:**
- Consumes: the AST (Task 6).
- Produces:
  - `pub fn analyze(files: &[ast::File]) -> Result<Sema, Vec<Diagnostic>>`
  - `Sema { funcs: Vec<FuncInfo>, func_by_name: HashMap<String, FuncId>, consts: HashMap<String, i32 /*bool as 0/1*/>, expr_types: HashMap<ExprId, Ty>, uses: HashMap<ExprId, Binding>, decls: HashMap<Span, LocalId> /*Let, For var, params*/, callees: HashMap<ExprId, Callee> }`
  - `FuncId(u32)` is indexed in source order: files in the order given, items in file order. `FuncInfo { name, export, tick, load, params: Vec<(LocalId, Ty)>, ret: Ty, decl: (usize /*file index*/, usize /*item index*/) }`
  - `Ty::{Int, Bool, Unit}`; `LocalId(u32)` unique per function; `Binding::{Local(LocalId), Const(i32)}`; `Callee::{Func(FuncId), Min, Max}`
  - Also a `Binding` for `Place::Var` targets, keyed by the span of the place's `Ident`: `assign_targets: HashMap<Span, LocalId>`
- Rules and error codes:
  - E0201 unknown name. E0202 duplicate top-level name (labels both spans, across files). E0203 type mismatch. E0204 assignment to a `let` or `const` (or a `for` variable).
  - E0205 `break`/`continue` outside a loop. E0206 a non-unit function can fall off the end (a path-sensitive check: `if` without `else` doesn't return; `while true` without `break` counts as diverging).
  - E0207 wrong arity.
  - E0208 int literal out of range: allowed are 0..=2147483647, and 2147483648 only directly under unary `-`, folded to `i32::MIN`.
  - E0209 `export`/`tick`/`load` fn with params (milestone 1). E0210 `tick`/`load` fn with a return type.
  - E0211 recursion: lists the cycle, via SCCs in `callgraph.rs`.
  - E0212 an `export fn` name not matching `[a-z0-9_]+`.
  - E0213 a const initializer that isn't a constant expression (literals, other consts, arithmetic). Consts are evaluated with wrapping arithmetic and the Q1 division semantics.
  - E0214 a newline in a `run` or `test` string. E0215 an unknown attribute. E0216 an invalid score holder/objective, or an empty/whitespace-only `test` string.
  - Duplicate parameter names in one function are E0202 (both spans labelled). An `export fn` name matching `f[0-9]+` is reserved (E0212).
- Shadowing with `let` is allowed in inner scopes and in the same scope. `for` bounds are `int`; the loop variable is immutable.

- [ ] **Step 1: Write failing tests**, one per error code above. Each asserts the code and the primary span text. Also `resolves_spec_example` (no errors; `sum_squares` has ret `Int`; `LIMIT` → `Const(10)`), `int_min_literal` (`let x = -2147483648;` OK, `let y = 2147483648;` → E0208), `duplicate_across_files` (E0202 with 2 labels in different `FileId`s), and `unreachable_after_return_ok` (statements after `return` give no error).
- [ ] **Step 2: Run `cargo test -p scorch-sema`.** Expected: FAIL.
- [ ] **Step 3: Implement** two passes: collect top-level names, then check bodies with a scope stack. The call graph uses Tarjan's SCC algorithm; a self-loop counts as a cycle.
- [ ] **Step 4: Run `cargo test -p scorch-sema`.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(sema): name resolution, type checking, call graph`.

---

### Task 8: IR data structures, printer, verifier

**Files:**
- Create: `crates/scorch-ir/Cargo.toml`, `src/{lib.rs,ir.rs,print.rs,verify.rs}`

**Interfaces:**
- Produces (`ir.rs`):
  - `Module { funcs: Vec<Function> }`, indexed by `sema::FuncId.0`
  - `Function { name: String, export: bool, tick: bool, load: bool, ret: Ty, blocks: Vec<Block>, value_types: Vec<Ty> }`. `blocks[0]` is the entry; entry params are the function params.
  - `Block { params: Vec<Value>, insts: Vec<Inst>, term: Terminator }`; `Value(u32)` and `BlockId(u32)` index into the function
  - `Inst { result: Option<Value>, kind: InstKind, span: Span }`
  - `InstKind::{Iconst(i32), Binary(BinOp, Value, Value) /*Add Sub Mul Div Rem Min Max*/, Cmp(CmpOp, Value, Value) /*Eq Ne Lt Le Gt Ge*/, Neg(Value), Not(Value), Call(FuncId, Vec<Value>), ScoreLoad { holder: String, obj: String }, ScoreStore { holder: String, obj: String, value: Value }, RawCmd(String), RawTest(String)}`
  - `Terminator::{Jump(BlockCall), Branch { cond: Value, then: BlockCall, els: BlockCall }, Return(Option<Value>), Unreachable}`, with `BlockCall { block: BlockId, args: Vec<Value> }`
  - `print::print_function(f: &Function) -> String` (stable text form for snapshots, e.g. `b1(v3: int):` / `  v4 = mul v3, v3` / `  br v6, b2(v4), b3()`)
  - `verify::verify(m: &Module) -> Result<(), String>` checks: each value is defined exactly once; uses are dominated by their definitions; jump args match the target's params in count and type; the entry block has no predecessors; every block is reachable from the entry (the builder deletes the others); and `Cmp`/`Not`/`RawTest` produce `Bool`.

- [ ] **Step 1: Write failing tests** that build small functions by hand: `prints_loop` (snapshot), `verify_accepts_loop`, and one `verify_rejects_*` per rule (undefined use, arg count mismatch, entry with predecessor, unreachable block, use not dominated).
- [ ] **Step 2: Run `cargo test -p scorch-ir`.** Expected: FAIL.
- [ ] **Step 3: Implement.** Dominators via the Cooper–Harvey–Kennedy iterative algorithm.
- [ ] **Step 4: Run `cargo test -p scorch-ir`.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(ir): SSA IR, printer, verifier`.

---

### Task 9: AST → SSA lowering

**Files:**
- Create: `crates/scorch-ir/src/build.rs`

**Interfaces:**
- Consumes: the AST (Task 6), `Sema` (Task 7), the IR types (Task 8).
- Produces: `pub fn build_module(files: &[ast::File], sema: &Sema) -> Module`, whose output always passes `verify`.
- Approach: Braun et al. 2013, "Simple and Efficient Construction of SSA Form". Keep a `current_def: HashMap<(LocalId, BlockId), Value>` and seal each block once all its predecessors are known; incomplete phis become block params. Trivial block params (all incoming args the same value, or the param itself) are removed after building. Lowering:
  - Consts become `Iconst`. `true`/`false` become `Iconst(1/0)` with type `Bool`.
  - `&&` and `||` short-circuit into a branch to a join block with one `Bool` param.
  - `for i in a..b` evaluates `a` and `b` once and keeps the upper bound in its own value: `i < b` (or `<=` for inclusive). Note: `0..=2147483647` would never terminate. That's accepted for milestone 1, but add a test asserting the loop compiles.
  - `while` uses a header block that the entry never targets directly. The function entry block gets a fresh jump to the first real block if anything branches back to the start.
  - Statements after `return`/`break`/`continue` go into a fresh block with no predecessors, which is deleted at the end.
  - A unit function falling off the end gets `Return(None)`.
  - `score(...)` reads are `ScoreLoad` and assignments `ScoreStore` (compound ops do load, op, store). `run` becomes `RawCmd`, `test` becomes `RawTest`. Each `Inst` carries the span of its source expression or statement.

- [ ] **Step 1: Write failing snapshot tests** (`insta`, using `print_function`) for: straight-line arithmetic, if/else join with a param, while loop, for loop (exclusive and inclusive), break/continue, short-circuit `&&`/`||`, score compound assignment, call with args, and statements after `return`. Every test also calls `verify` and asserts `Ok`.
- [ ] **Step 2: Run `cargo test -p scorch-ir`.** Expected: FAIL.
- [ ] **Step 3: Implement `build_module`.**
- [ ] **Step 4: Run `cargo test -p scorch-ir`, then `cargo insta review`.** Check that loops have exactly one header param per loop-carried variable. Expected: PASS.
- [ ] **Step 5: Commit** `feat(ir): AST to SSA lowering`.

---

### Task 10: Naive codegen (IR → commands)

**Files:**
- Create: `crates/scorch-codegen/Cargo.toml`, `src/{lib.rs,names.rs,lower.rs}`, `docs/codegen.md`

**Interfaces:**
- Consumes: the IR (Task 8), `SourceMap::line_of` (Task 5).
- Produces:
  - `names::Names::new(ns: &str, m: &Module)` with `objective() -> String` (`__<ns>`), `block_fn(f: FuncId, b: BlockId) -> String`, `value(f, v) -> String`, `param(f, i) -> String`, `ret(f) -> String`
  - Naming. Block functions: an exported fn's entry block is `<ns>:<name>`, every other block is `<ns>:__/f<id>/b<id>`. Holders: values `$f<id>.v<n>`; params `$f<id>.p<i>`, except exported fns use `$<name>.p<i>`; returns `$f<id>.ret`, exported fns use `$<name>.ret`. Document all of this in `docs/codegen.md` with the reason for each.
  - `lower::lower_module(m: &Module, names: &Names, map: &SourceMap) -> BTreeMap<String /*resloc*/, Vec<String> /*lines*/>`
- Lowering rules, for `docs/codegen.md` too (`O` = objective, `$x` = holder):
  - Entry block: first copy the param holders into the entry param values (`operation $v = $p`).
  - `Iconst n` → `scoreboard players set $v O n`
  - `Binary` → `operation $v O = $a O` then `operation $v O <op>= $b O`. `Min` and `Max` use `<` and `>`.
  - `Neg` → `set $v O 0`, then `operation $v O -= $a O`
  - `Cmp` → `execute store success score $v O if score $a O <op> $b O`, where `Ne` uses `unless ... =`. `Not` → `execute store success score $v O if score $a O matches 0`
  - `RawTest s` → `execute store success score $v O if <s>`; `RawCmd s` → `s` verbatim
  - `ScoreLoad` → `operation $v O = <holder> <obj>`; `ScoreStore` → `operation <holder> <obj> = $val O`
  - `Call f(args)` → `operation $p_i = $arg_i` for each arg, `function <block_fn(f, 0)>`, then `operation $v = $ret(f)` if there's a result
  - `Jump B(args)` → copy args into B's param holders, then `function B`. If an arg is itself one of B's params in a different position, copy through temporaries `$f<id>.t<k>` to avoid parallel-copy clobbering.
  - `Branch c, T(a), E(b)` → `execute if score $c O matches 1 run return run function <T'>`, then `function <E'>`. `T'`/`E'` is the block itself when it has no args, otherwise a generated edge function `<ns>:__/f<id>/e<n>` holding the arg copies plus `function <block>`.
  - `Return(Some v)` → `operation $ret = $v`. `Return(None)` and `Unreachable` emit nothing.
  - Emit `# <file>:<line>` before an instruction whenever its line differs from the previous one in that block function.

- [ ] **Step 1: Write failing tests**: snapshot `lowers_sum_squares` (IR built from the spec's `sum_squares` through Tasks 6–9), `edge_function_for_branch_args`, `parallel_copy_swap` (a loop that swaps two vars each iteration; the snapshot shows temporaries), `exported_names` (asserts `d:main` and `$main.ret`), `line_comments` (a comment appears exactly when the line changes).
- [ ] **Step 2: Run `cargo test -p scorch-codegen`.** Expected: FAIL.
- [ ] **Step 3: Implement**, and write `docs/codegen.md`.
- [ ] **Step 4: Run `cargo test -p scorch-codegen`.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(codegen): naive -O0 lowering to commands`.

---

### Task 11: Pack emission + driver + CLI

**Files:**
- Create: `crates/scorch-codegen/src/emit.rs`, `crates/scorch-cli/Cargo.toml`, `crates/scorch-cli/src/{lib.rs,main.rs}`

**Interfaces:**
- Consumes: `lower_module` (Task 10), every earlier phase, and `Machine` (Task 4).
- Produces:
  - `emit::Datapack { files: BTreeMap<PathBuf, String> }`, `emit::build_pack(ns: &str, m: &Module, map: &SourceMap) -> Datapack`, `Datapack::write_to(&self, dir: &Path) -> io::Result<()>` (clears `data/<ns>` in `dir` first)
  - Pack contents: `pack.mcmeta` in the shape measured in Q9, with description `"Built by Scorch"`; one `.mcfunction` per lowered function; `data/<ns>/function/__/load.mcfunction` holding `scoreboard objectives add __<ns> dummy`; `data/minecraft/tags/function/load.json` listing `<ns>:__/load` first, then the `#[load]` fns' entry functions in source order; `tick.json` for the `#[tick]` fns, omitted if there are none
  - In `scorch-cli/src/lib.rs`: `pub fn compile_dir(src: &Path, ns: &str) -> Result<(Datapack, SourceMap), String /*rendered diagnostics*/>`. It reads `*.sco` in sorted filename order, runs lex → parse → sema → build → verify (panic with the IR text if verify fails: that's a compiler bug) → emit. The namespace must match `[a-z0-9_]+`, else error `E0301`.
  - `scorch build <src> -o <out> [--ns <ns>]` (default ns: the source directory name, lowercased, invalid chars → `_`). `-O0` is the only level in milestone 1; `-O1`/`-O2` print "not yet implemented" and exit 2.
  - `scorch run <src> <fn> [--ns ..] [--stub "<cond>=true|false"]...`: compiles into a temp dir, loads it with `load_pack`, runs the `minecraft:load` tag, then calls `<ns>:<fn>`. Prints `result: <n>` if `$<fn>.ret` is set, then `commands: <n>`, then any raw-log lines prefixed with `raw: `. On a `SimError`, prints it and exits 1.

- [ ] **Step 1: Write failing tests** in `scorch-cli/tests/cli.rs`: `build_writes_pack` (temp src dir with one file → `pack.mcmeta`, `data/<ns>/function/main.mcfunction`, the load tag JSON exist and parse), `bad_namespace_rejected` (E0301), `run_reports_result_and_count` (a tiny program returning 42 → stdout contains `result: 42` and a `commands:` line), `diagnostics_rendered` (a type error → stderr contains `E0203` and the file name).
- [ ] **Step 2: Run `cargo test -p scorch-cli`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run `cargo test --workspace`.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(cli): pack emission, driver, build and run commands`.

---

### Task 12: End-to-end programs + real-game agreement

**Files:**
- Create: `crates/scorch-cli/tests/e2e.rs`, `crates/scorch-cli/tests/programs/*.sco`, `examples/sum_squares/main.sco`, `crates/scorch-mc/tests/realgame.rs`, `README.md`

**Interfaces:**
- Consumes: `compile_dir` (Task 11), `Machine` (Task 4), `McServer` (Task 1).
- Produces: a data-driven test harness. Each `tests/programs/<name>.sco` starts with header lines `// call: <fn>` (one or more), `// expect: <holder> <obj> = <n>` (one or more) or `// error: <code>` or `// sim-error: chain-limit`, and optionally `// stub: <cond> = true`. The harness compiles with ns `t`, runs the load tag and the calls, and checks each expectation.

- [ ] **Step 1: Write the programs** (each with expectations worked out by hand):
  - `arith`: + − * / % min max, unary minus, `-2147483648`, wrap at `2147483647 + 1`; division values per Q1/Q2
  - `if_else`: else-if chains
  - `while_loop`, `for_loop` (exclusive + inclusive), `break_continue`
  - `short_circuit`: the right side must not run, checked with a `score` side effect
  - `calls`: nested calls with args and returns
  - `score_interop`: read/write a user objective created via `run`
  - `test_stub`: `test(...)` with a stub
  - `swap_loop`: the parallel-copy case
  - `runaway`: `while true {}` → `sim-error: chain-limit`
  - `recursion_error` → `error: E0211`
  - `examples/sum_squares/main.sco`, exactly:

```
#[load]
fn init() { run "scoreboard objectives add test dummy"; }

export fn main() { score("#result", "test") = sum_squares(10); }

fn sum_squares(n: int) -> int {
    var total = 0;
    for i in 0..n { total += i * i; }
    return total;
}
```
- [ ] **Step 2: Write `e2e.rs`** (it also runs `examples/sum_squares` and expects `#result test = 285`). Run `cargo test -p scorch-cli --test e2e`. Expected: PASS for every program. Any failure is a real bug in Tasks 5–11: fix it there, with a regression test in that crate.
- [ ] **Step 3: Write `realgame.rs`** with `#[ignore]` (it needs the server): compile `examples/sum_squares` with ns `demo`, `McServer::start`, `install_pack`, `function demo:main`, `get_score("#result", "test")`, and assert `== Some(285)` *and* equal to the simulator's value. Do the same for `tests/programs/arith.sco`, comparing every expectation line. Run `cargo test -p scorch-mc --test realgame -- --ignored`. Expected: PASS. If the game and the simulator disagree, fix the simulator, update `docs/semantics.md`, and add a probe that pins the difference.
- [ ] **Step 4: Check the command count.** `cargo run -p scorch-cli -- run examples/sum_squares main`. Expected: `commands:` is printed. Record the number in `README.md` as the `-O0` baseline that milestone 2 must beat, next to the hand-written loop's count from Task 4's test.
- [ ] **Step 5: Write `README.md`**: what Scorch is, a quick start (`build`, `run`), how to run the real-game tests (`scorch-mc setup`, the `--ignored` tests), milestone status, and the baseline numbers.
- [ ] **Step 6: Run `cargo test --workspace` and `cargo clippy --workspace -- -D warnings`.** Expected: both clean.
- [ ] **Step 7: Commit** `test: end-to-end programs, real-game agreement, README`.
