# How Minecraft commands really behave

Answers to common datapack questions about scoreboard math, command limits and command
cost. Every answer was measured on a vanilla Minecraft Java 26.4.1 server in December
2026, while building the Scorch compiler. Other versions may differ. The raw results
are in the [measurement table](semantics.md).

## How does scoreboard division round negative numbers?

Down, toward negative infinity. `scoreboard players operation` with `/=` turns -7 / 2
into **-4**, not -3. `%=` matches it: -7 % 2 is **1**, and 7 % -2 is **-1**.

## What happens when you divide a score by zero?

The score keeps its old value and the command fails. The same goes for `%=` with zero.

## What happens when a score gets too big?

It wraps around. Scores are 32-bit integers, so 2147483647 + 1 becomes -2147483648.

## Does an unset score count as 0?

It depends on the command. In `scoreboard players operation`, an unset source counts as
0. In `execute if score`, a comparison with an unset score fails. To be safe, run
`scoreboard players add <holder> <objective> 0` first: it creates the score at 0 and
leaves an existing value alone.

## Can you use a negative number in `scoreboard players add`?

No. `scoreboard players add x obj -1` is a syntax error, and one such line stops the
**whole function** from loading. Use `scoreboard players remove x obj 1`.

## How deep can functions call each other?

There is no separate depth limit. A function calling itself ran 5,000,000 levels deep.
What stops recursion is the limit on commands per run.

## What is the command limit called?

`max_command_sequence_length`. The old camelCase game rule names are rejected. The limit
on `execute` forks is `max_command_forks`.

## What counts toward the command limit?

| Line | Cost |
|---|---|
| A plain command | 1 |
| A comment or blank line | 0 |
| `function f` | 1, plus the body of `f` |
| `return run <command>` | only the cost of the command |
| `execute if … run <command>`, condition true | 1, plus the cost of the command |
| `execute if … run <command>`, condition false | 1 |
| Each further `if` or `unless` in the same `execute` | 1 more, even if an earlier one failed |
| `execute store success … if …` without `run` | 2 |
| `execute store … run <command>` | 1, plus the cost of the command |

The function you start also counts as 1.

## Are macro functions more expensive?

Not in command count. A `$` line costs 1 like any other, and
`function f with storage …` costs 1 plus the body of `f`. This counts commands, not
milliseconds.

## Does a macro see storage changes made while it runs?

No. `$(i)` keeps the value it had when the function was called.

## Does `return run function` stop the current function?

Yes. The called function runs, and the lines after it do not.

## How do you count entities into a score?

Use `execute store result score <holder> <objective> if entity <selector>`. It stores the
number of matches. With `store success` you get only 1 or 0.

## Which pack format does Minecraft Java 26.4.1 use?

Data pack format **129**. This `pack.mcmeta` loads on that version:

```json
{"pack":{"description":"My pack","min_format":129,"max_format":129}}
```

## Let a compiler take care of it

[Scorch](https://github.com/NarenDawar/scorch) is a small programming language that
compiles to datapacks. It uses these measured costs to choose the commands it writes.
