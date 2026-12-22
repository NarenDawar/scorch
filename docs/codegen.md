# Scorch codegen (naive `-O0`)

This document describes how SSA IR (`scorch-ir`) becomes Minecraft function lines.
Each function's blocks become one `.mcfunction` resource location, plus generated
edge functions for branch arguments.

## Names (`names::Names`)

`O` below is the objective `__<ns>`, one shared dummy objective per datapack.

| Item | Form | Reason |
|---|---|---|
| Objective | `__<ns>` | One objective per namespace keeps all compiler scores out of the user's objectives; the `__` prefix marks compiler-owned state. |
| Exported entry block | `<ns>:<name>` | Hand-written commands and `#[tick]`/`#[load]` tags call exported functions by a stable, documented name. |
| Any other block | `<ns>:__/f<id>/b<id>` | Private names are not part of the public surface; the `__/` directory separates generated blocks from user-visible names. `f<id>` keeps names unique across functions and `b<id>` across blocks. |
| Edge function | `<ns>:__/f<id>/e<n>` | Branch arguments need a function to run the copy and then jump; numbering per function in emission order keeps names deterministic. |
| Macro function | `<ns>:__/f<id>/m<n>` | Interpolated `run`/`test` strings call one generated macro per function, numbered in emission order. |
| Value holder | `$f<id>.v<n>` | Every SSA value is a distinct fake player, so values never clobber each other. Values are always function-local, even in exported functions. |
| Parameter holder | `$f<id>.p<i>` or `$<name>.arg<i>` (exported) | Entry arguments arrive in fixed holders callable from commands; private holders carry the function id, exported ones use the documented function name. |
| Return holder | `$f<id>.ret` or `$<name>.ret` (exported) | A call reads the result from a fixed holder; exported functions expose `$<name>.ret` to hand-written commands. |
| Copy temporary | `$f<id>.t<k>` | Breaks cycles in parallel copies without touching source values already overwritten. `k` restarts at 0 for each copy sequence. |
| Array element | `$a.<name>.<i>` | Array contents are shared, persistent scores; the `$a.` prefix separates compiler-owned array slots from function-local holders. |

All holder names start with `$` so they read as fake-player compiler slots and
do not collide with real player names.

## Calling exported functions

With `O = __<ns>`, hand-written commands call an exported function in three
steps: set each argument in `$<name>.arg<i> O` (for example with
`scoreboard players set`), run `function <ns>:<name>`, and read the result from
`$<name>.ret O`. The call may overwrite the argument holders, so set them again
before the next call.

## Lowering

The output map is keyed by resource location string. Every block gets an entry,
even when its line list is empty. Edge functions are inserted as their own keys.

- **Entry block:** first copies each param holder into the corresponding entry
  param value (`scoreboard players operation $v O = $p O`), in parameter order.
- **`Iconst n`:** `scoreboard players set $v O n`.
- **`Binary`:** `operation $v O = $a O`, then `operation $v O <op>= $b O`, with
  `+= -= *= /= %=`, and `<` / `>` for `Min` / `Max`. Never emits
  `scoreboard players add`/`remove` (a negative amount is a load error in 26.4.1).
- **`Neg`:** `set $v O 0`, then `operation $v O -= $a O`.
- **`Cmp`:** `execute store success score $v O if score $a O <op> $b O`; `Ne`
  uses `unless score $a O = $b O`. `store success` yields 0/1.
- **`Not`:** `execute store success score $v O if score $a O matches 0`.
- **`RawTest s`:** `execute store success score $v O if <s>`; with run-time
  interpolated values, the macro form in "Macros".
- **`RawCmd s`:** emitted verbatim; with run-time interpolated values, the
  macro form in "Macros".
- **`ScoreLoad`:** `operation $v O = <holder> <obj>`.
- **`ScoreStore`:** `operation <holder> <obj> = $val O`.
- **`Call f(args)`:** copies each argument into `f`'s param holder, emits
  `function <entry block of f>`, and copies `$ret(f)` into the result value if
  there is one.
- **`Jump B(args)`:** parallel-copies the arguments into `B`'s parameter value
  holders, then `function <B>`.
- **`Branch c, T(a), E(b)`:** emits
  `execute if score $c O matches 1 run return run function <T'>`, then
  `function <E'>`. `T'` / `E'` is the block function itself when the edge has no
  arguments; otherwise it is a generated edge function holding the argument
  copies followed by `function <block>`.
- **`Return(Some v)`:** `operation $ret O = $v O`. `Return(None)` and
  `Unreachable` emit nothing.

## Arrays

With `O = __<ns>`, an array element is the score `$a.<name>.<i>`.

- **Load function:** directly after `scoreboard objectives add O dummy`, for
  every declared array in declaration order and every index in ascending order,
  emit `scoreboard players add $a.<name>.<i> O 0`. This happens at every
  optimization level, even for unused arrays. New elements start at 0 and
  existing contents survive reloads and restarts (Q21).
- **Constant index:** when the index is an `Iconst` and in range, a load is
  `scoreboard players operation <d> O = $a.<name>.<c> O` and a store is
  `scoreboard players set $a.<name>.<c> O <const>` for a constant value or
  `scoreboard players operation $a.<name>.<c> O = <v> O` otherwise. A constant
  index out of range (possible after inlining) makes a load
  `scoreboard players set <d> O 0` and makes a store emit nothing.
- **Run-time index at `-O0`:** each access emits one macro function through
  `macros::emit_macro_call` with the index holder as `v0`. The load template is
  `scoreboard players operation <d> O = $a.<name>.$(v0) O`. The store template
  is
  `execute if score <index holder> O matches 0..<N-1> run scoreboard players operation $a.<name>.$(v0) O = <v> O`,
  or `... run scoreboard players set $a.<name>.$(v0) O <const>` for a constant
  value; when `in_bounds` is true the `execute if score ... run ` prefix is
  omitted. A run-time read through `operation =` of an out-of-range element
  reads an unset holder as 0 (Q11); the guard makes a run-time write out of
  range do nothing.
- **Run-time index at `-O1`/`-O2` (marked lines):** each access emits one plain
  line with the index register between two U+0001 characters, meaning the
  element selected by the register's value when that line runs. A load is
  `scoreboard players operation <d> O = $a.<name>.\u{1}<ri>\u{1} O`; a store
  uses the store template above (guard included, `set` for constant values)
  with `$a.<name>.\u{1}<ri>\u{1}` in its place. `macroize::marked_element`
  builds the marked holder and `macroize::has_marker` tests for a marker.
- **Splitting (`macroize.rs`):** after the first peephole and only when the
  module declares arrays, each file with a marked line is split into shared
  macro functions `<ns>:__/a<n>` (`n` from 0 in file key order). From the first
  marked line `p`, lines are scanned forward while collecting the set of
  holders written so far; a line with a marker whose register is already in
  that set ends the chunk at `q`. The written holders of a line are recognised
  for `scoreboard players set|add|remove|operation|reset H ...`,
  `execute ... store result|success score H ...`, and the same rule after any
  ` run `; a plain `function X` or `function X with storage ...` writes nothing.
  The captured index registers become `execute store result storage S m.v<k>
  int 1 run scoreboard players get <reg> O` lines (first-use order, `S =
  lower::storage_id(O)`), followed by `function <ns>:__/a<n> with storage S m`
  in the caller. The new body is the old `p..` text with every marker in
  `p..q` replaced by `$(v<k>)` and lines that held a marker given a leading
  `$`; lines from `q` on keep their markers and are split again into a nested
  macro. Comment lines just before `p` stay in the caller. After macroize, the
  peephole's `finish` repeats tail paste, forwarding and dead-file removal;
  this final tail paste may paste a target that contains ` with storage `
  lines (never one with a line starting with `$`), keeping the same size
  limits. Before macroize, tail paste refuses targets with marked lines and the
  swap rewrites refuse a window containing a marker; layout if-conversion
  refuses when a condition with a marker or `$a.` element and a command writing
  that array's element could alias, and with two commands when the first writes
  a register in the condition or one of its markers.
- **Store before the loop test:** as the last step, a jump back
  `execute C run return run function H`, where `H` only stores one or two indexes
  and calls the loop body macro, becomes the stores followed by
  `execute C run return run function <body> with storage S m`. This saves the
  call of `H` in every iteration and wastes the stores when the loop ends.
- **Known elements (`forward.rs`, `-O2`):** a load of an element whose value is
  known from an earlier load or store is dropped, also across blocks that have
  exactly one way in.
- **Operand fusion (`fuse.rs`, `-O1`/`-O2`):** a load with exactly one use, in
  the same block, with no possible change of the element in between (a store
  that may alias, `run`, `test`, a call to an impure function) gets no
  register. It moves to just before its user, which reads the element:
  `x op= a[i]`, conditions, `score(..) = a[i]`, `b[j] = a[i]`. Conditions and
  min/max need an index proven in range, since conditions fail on unset
  holders. The destination of `d = x; d op= a[i]` must not share a register
  with `i`. A load, an operation and a store on the same element become one
  command on the element, with the bounds guard when the index is not proven.
- A load whose result has no register (unused at `-O1`/`-O2`) emits nothing.
  Interpolated `run`/`test` macro files (`macros::emit_macro_call`) are
  unchanged and protected from layout and peephole; the marked-line macro pass
  runs after the first peephole.

### Range facts

At `-O1`/`-O2`, `mark_in_bounds` runs once after the optimization pass loop finishes. Per function it computes an i64 interval for every SSA value (`TOP` whenever an i32 overflow is possible, `(0, 1)` for bools), joins block parameters over incoming edges narrowed by each edge's branch condition, widens moving bounds through the function's `Iconst` thresholds, then runs two intersection narrowing passes. Dominating single-entry conditions and safe `x + c` / `x - c` origins narrow values as well. An `ArrayLoad` or `ArrayStore` index is marked `in_bounds` when its interval at the access block proves `0 <= index < len`; the flag is never cleared.

## Parallel copies

A jump or branch argument list is a parallel copy: all sources are read before
any destination is written. Copies where source and destination are the same
holder are skipped. If a copy's source holder is a destination written by an
earlier copy, each such conflicting source is first copied into a temporary
(`$f<id>.t<k>`, `k` from 0 per copy sequence), then the copies read from the
temporary. This makes cycles such as swapping two loop variables work without
extra liveness analysis.

## Recursion

`scorch_ir::callgraph::scc_ids` is computed once per module. A
`Call(callee, args)` is recursive when caller and callee share a cyclic SCC
(`is_recursive_call`). Non-recursive calls emit the same lines as before.

A recursive call saves its live values because the callee reuses the same
function-local holders. The save set at block `b`, instruction `i` is
`Liveness::live_after(b, i)` minus the call's own result. `-O0` maps each value
to `names.value(f, v)`; `-O1`/`-O2` maps each value to its allocator register
and skips values without a register (immediates and branch-fused values). The
holder texts are deduplicated and sorted lexicographically, so the stack keys
are `h0`, `h1`, ... in that save order.

With `O = __<ns>`, `S = <ns>:__`, and `k` saved holders, a recursive call emits:

- when `k > 0`:
  `data modify storage S s append value {}`, then for each holder `h_j`:
  `execute store result storage S s[-1].h<j> int 1 run scoreboard players get <holder_j> O`
- the argument copies into the callee's parameter holders, as a parallel copy
  (`emit_parallel_copy`, so a source holder written by another copy is read first)
- `function <callee entry block>`
- the result copy from the callee's return holder when the call result is used
- when `k > 0`: for each holder `h_j`:
  `execute store result score <holder_j> O run data get storage S s[-1].h<j>`,
  then `data remove storage S s[-1]`

Storage stack commands are barriers for peephole rewrites: no rewrite moves
scoreboard lines across them except the frame-reuse rule, which removes a
`data remove storage S s[-1]` and a later `data modify storage S s append value
{}` pair when no command between them touches `storage S s` or contains
`return`. Calls in between push and pop in balanced pairs, so the old frame at
`s[-1]` can be reused: later stores overwrite its keys before later loads read
them. A branch whose `run return run function X` target has a single command
`C` (not starting with `$` or `function`) is rewritten to
`<prefix> run return run C`, saving the `function` call into `X`.

By Q17 the save/restore pair costs `4k + 2` commands (push `1 + 2k`, restore
`2k + pop 1`). When a module has at least one recursive call, `__/load` ends
with `data modify storage S s set value []` after the objective and
constant-holder lines, initializing the stack.

## Macros

A `run` or `test` string is a list of literal and value parts. A value whose
defining instruction in the same function is `Iconst(n)` is spliced as the
decimal text of `n`. If no value remains, the string lowers exactly like a
plain literal: `RawCmd` is emitted verbatim and `RawTest` uses the existing
condition forms, including fusion into branches at `-O1`/`-O2`. A `const`
always lowers to an `Iconst`, so `const W: int = 7; run "say {W}";` emits
`say 7` and no macro file.

Otherwise the distinct remaining values are `v0, v1, ...` in first-use order,
with `h_k` the holder codegen uses for `v_k` (`$f<id>.v<id>` at `-O0`, the
value's register at `-O1`/`-O2`), `S = <ns>:__`, `O = __<ns>`, and macro
function `<ns>:__/f<F>/m<n>` (`n` numbered per function from 0 in emission
order):

- for each `k`:
  `execute store result storage S m.v<k> int 1 run scoreboard players get h_k O`
- `RawCmd`: `function <ns>:__/f<F>/m<n> with storage S m`
- `RawTest` with result holder `d`:
  `execute store result score d O run function <ns>:__/f<F>/m<n> with storage S m`

The extra file `<ns>:__/f<F>/m<n>` holds exactly one line: `$` followed by the
text with each `v_k` written `$(v<k>)`; for `RawTest` it is
`$return run execute if ` followed by the condition text. The same value used
twice gets one `m.v` slot. A `RawTest` that needs a macro never fuses into a
branch: its 0/1 result is stored in a register and the branch tests that
register. Constants spliced into raw text need no register
(`is_immediate_only` agrees).

Macro files survive layout and peephole untouched: they are in the peephole's
protected set, references through `function <loc> with storage ...` count for
`delete_unreferenced`, and no peephole rule pastes, edits or deletes `$` lines
or `function ... with storage` lines (`exact_function_call` rejects lines with
extra tokens).

Literal text containing `$(` is not escaped. In a string that still has a
run-time value, the literal `$(` reaches the macro template and the game treats
it as a macro substitution when the macro runs; only a string with no
remaining values is emitted verbatim.

## Line comments

`# <file>:<line>` (from `SourceMap::line_of`, using the file name and 1-based
line) is emitted before an instruction when its source line differs from the
last comment emitted in that block function. Comments reset for each block
function and are never emitted in edge functions. Terminators carry no span in
the IR, so a terminator uses the line of the block's last instruction.

## Optimizing back end (-O1/-O2)

At `-O1`/`-O2` the IR is optimized after verification and then lowered with
register allocation and instruction selection.

### Naive layout

- Emit only functions reachable through `Call`s from `export`, `tick` or
  `load` functions. Within a function emit only blocks in `reverse_postorder`.
- Each emitted block is one function named by `Names::block_fn`. Values are
  held in `$f<id>.r<k>` registers from `Alloc`; constants used as operation
  operands live in `$c.<n>` / `$c.m<|n|>` holders initialized in `__/load`.
- Entry blocks (exported functions included) copy each parameter holder into
  its parameter register.
- Edge functions hold branch argument copies and are created only when the
  copies are nonempty after dropping `d == s` pairs.

### Instruction selection

| IR | Emitted lines |
|---|---|
| `Iconst c` | `scoreboard players set r(d) O c` when the result has a register. |
| `Binary(Add/Mul/Min/Max, a, b)` | Swap if `a` is a constant and `b` is not. |
| `Binary(op, a, b)` | Copy `r(a)` to `r(d)` if different. Nonconstant `b`: `operation r(d) O <op>= r(b) O` (`+= -= *= /= %= < >`). Add/Sub with constant: `add`/`remove` by sign, `0` emits nothing, `i32::MIN` uses the `$c.m2147483648` holder. Other ops with constant `c`: `operation r(d) O <op>= <const_holder(c)> O`. Both constants: `a` has a register. |
| `Neg(a)` | `set r(d) O 0`, then `operation r(d) O -= r(a) O`. |
| Fused `Cmp`/`Not`/`RawTest` | Emit nothing; the branch uses the condition directly (a `RawTest` needing a macro is never fused). |
| Materialized `Cmp`/`Not`/`RawTest` | `execute store success score r(d) O <cond>`; a `RawTest` needing a macro uses the macro form in "Macros". |
| `Call(g, args)` | Copy each `r(arg)` into param holder `g`, `function block_fn(g, 0)`, copy `ret(g)` into `r(d)` when it has a register. |
| `ScoreLoad` | `operation r(d) O = holder t`. |
| `ScoreStore` | Constant value: `set holder t c`; else `operation holder t = r(value) O`. |
| `RawCmd(s)` | Verbatim; macro form for run-time interpolation. |
| `Return(Some(v))` | Constant: `set ret O c`; else `operation ret O = r(v) O`. |

### Conditions

- Fused `Cmp(op, a, b)`: swap and mirror when `a` is constant and `b` is not.
  With constant `c`: `Lt` → `if score r(a) O matches ..<c-1>`, `Le` →
  `matches ..c`, `Gt` → `matches <c+1>..`, `Ge` → `matches c..`, `Eq` →
  `if ... matches c`, `Ne` → `unless ... matches c`. If `c-1` or `c+1`
  overflows, compare against `const_holder(c)` instead. Without constants:
  `if score r(a) O < <= > >= = r(b) O`; `Ne` is `unless ... =`.
- Fused `Not(x)`: `if score r(x) O matches 0`.
- Fused `RawTest(s)`: `if s` (only when no macro is needed).
- Any other branch value: `if score r(v) O matches 1`.
- Constant holders used by selection are added to `__/load` in ascending order.

## Layout and peephole

At `-O1`/`-O2` the optimizing back end replaces the naive one-function-per-block
layout with block layout and a peephole pass over the emitted files.

### Block layout

For each reachable block, incoming edges are counted per `BlockCall` slot.

- A block is **inline** when it is not the entry block, has exactly one incoming
  edge, and that edge is a `Jump` or the else side of a `Branch`. All other
  reachable blocks are **functions** named by `Names::block_fn`, each in its own
  file.
- A `Jump` to an inline block appends that block's emitted lines; a `Jump` to a
  function emits `function <block_fn>`. Copies for the jump are emitted first.
- A `Branch` keeps its then side as a function (or an edge function holding the
  copies followed by `function <block_fn>`), and emits
  `execute <cond> run return run function <then>`. The else-side copies are
  emitted directly in the current block, followed by the inline block's lines
  or `function <block_fn>` for a function.
- If-conversion: a `Branch` whose then block `T` is distinct from its else
  block `E`, has exactly one incoming edge, carries no copies on either edge
  (after dropping `d == s` pairs), has 1 or 2 selected commands and terminates
  in a no-copy `Jump` to `E` is converted instead of emitting the branch.
  `T`'s commands must not start with `execute`, `function`, or `return`, must
  not contain ` run `, and must not write a score that `<cond>` reads. A
  command `scoreboard players <set|add|remove|operation|reset> H O …` writes
  `(H, O)`, `<cond>` reads the `(H, O)` pairs of its `score H O` parts, and any
  command not starting with `scoreboard players` counts as writing everything.
  The converted branch emits `execute <cond> run <cmd>` for each command of `T`
  in order, emits no file for `T`, and continues with `E` as if `P` jumped to
  it (so `E` is inline when its incoming edges were exactly `P→E` and `T→E`).
- Entry-parameter copies and source-line comments are emitted as before.

### Peephole

The peephole runs on the whole file map after layout and repeats until the map
stops changing, for at most 32 rounds. A "command" is a non-comment, non-blank
line. Protected files are exported entries (`<ns>:<name>`), the entry block of
every `#[load]`/`#[tick]` function, and `<ns>:__/load`.

1. Drop self-copies: `scoreboard players operation X O = X O`.
2. Frame reuse: in one file, a line `data remove storage S s[-1]` followed later
   by `data modify storage S s append value {}` for the same storage id `S` is
   deleted together with that append, provided every command strictly between
   them contains neither the text `storage S s` nor the token `return` (comment
   lines don't matter). Repeat until no pair matches. The old frame is reused
   because calls in between push and pop in balanced pairs and later stores
   overwrite its keys before later loads read them.
3. Inline one-command return target: a line `<prefix> run return run function X`
   (prefix `execute …`, `X` not the current file) where `X` has exactly one
   command `C` (comments ignored) that does not start with `$` or `function`
   becomes `<prefix> run return run C`. Results go through `$…ret` holders, so
   running `C` directly after the conditional return is equivalent and saves the
   `function` command; `X` is deleted later if nothing else references it.
4. Commutative swap: the four consecutive lines
   `scoreboard players operation X O <op> Y O`,
   `scoreboard players operation T O = X O`,
   `scoreboard players operation X O = Y O`,
   `scoreboard players operation Y O = T O`, with `<op>` one of `+=`, `*=`,
   `<`, `>` and `T` matching `$f<digits>.t<digits>`, become
   `scoreboard players operation T O = X O`,
   `scoreboard players operation X O = Y O`, and
   `scoreboard players operation Y O <op> T O`.
5. Tail paste: if a file's last command is `function X`, `X` is a different file
   in the map, and `X` has at most 6 commands, replace that line with all of
   `X`'s lines. Targets in a call cycle are pasted too (loop-header
   duplication: the entry test is copied into the caller).
6. Forwarding: if a line is `function X`, `run function X`, or
   `run return run function X`, and `X`'s only command is `function Y`, replace
   `X` by `Y` in that line.
7. Delete every unprotected file that no other file references through a
   `function <name>` token.
8. Collapse each run of consecutive `#` comment lines into the last line of the
   run and drop comment lines after the last command of a file.

### Loop variables

- **Stepped values (`strength.rs`, `-O2`, after range analysis):** for a loop
  variable `i` that moves by a constant `c`, a value `k*i + b` computed in every
  iteration becomes its own loop variable that moves by `k*c`. `i - c` used as an
  array index becomes "the previous `i`", which needs no arithmetic at all. A block
  after the loop that recomputes such an index takes the existing value when every
  way in has it.
- **Early copies (`early_copy.rs`):** when a loop passes `y` on as the next `x`, `y`
  is copied right after the last use of the old `x`, so the next `y` can be computed
  in place.
- **Fall-through (`layout.rs`):** if one side of a branch stays in the loop and the
  other leaves it, the side that stays follows directly and the other one jumps. The
  condition is negated for that, which is only done for a single score test.

### Copies and macro arguments

After the peephole these passes repeat until nothing changes (at most 8 rounds).
They only touch private holders: `$f<n>.r<m>`, `.t<m>`, `.p<m>` and `.ret`.
`textflow.rs` computes which of them are read later, across files. Any command that
could run an unknown function makes them forget what they know.

- **`copies.rs`:** reads the original instead of its copy. For `T = R` where `R` is
  not read later, computes the value in `T` directly; `R += T`, `T = R` becomes
  `T += R` (also `*=`, `<`, `>`).
- **`slots.rs`:** knows which registers each macro argument `m.v<k>` equals. A store
  of a value the slot already holds is dropped, and one whose value is in another
  slot becomes `data modify storage S m.v<k> set from storage S m.v<j>` (1 command
  instead of 2).
- Writes of private holders nobody reads are removed.
