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
| Value holder | `$f<id>.v<n>` | Every SSA value is a distinct fake player, so values never clobber each other. Values are always function-local, even in exported functions. |
| Parameter holder | `$f<id>.p<i>` or `$<name>.p<i>` (exported) | Entry arguments arrive in fixed holders callable from commands; private holders carry the function id, exported ones use the documented function name. |
| Return holder | `$f<id>.ret` or `$<name>.ret` (exported) | A call reads the result from a fixed holder; exported functions expose `$<name>.ret` to hand-written commands. |
| Copy temporary | `$f<id>.t<k>` | Breaks cycles in parallel copies without touching source values already overwritten. `k` restarts at 0 for each copy sequence. |

All holder names start with `$` so they read as fake-player compiler slots and
do not collide with real player names.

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
- **`RawTest s`:** `execute store success score $v O if <s>`.
- **`RawCmd s`:** emitted verbatim.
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

## Parallel copies

A jump or branch argument list is a parallel copy: all sources are read before
any destination is written. Copies where source and destination are the same
holder are skipped. If a copy's source holder is a destination written by an
earlier copy, each such conflicting source is first copied into a temporary
(`$f<id>.t<k>`, `k` from 0 per copy sequence), then the copies read from the
temporary. This makes cycles such as swapping two loop variables work without
extra liveness analysis.

## Line comments

`# <file>:<line>` (from `SourceMap::line_of`, using the file name and 1-based
line) is emitted before an instruction when its source line differs from the
last comment emitted in that block function. Comments reset for each block
function and are never emitted in edge functions. Terminators carry no span in
the IR, so a terminator uses the line of the block's last instruction.
