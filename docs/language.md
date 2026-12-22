# The Scorch language

Scorch looks like Rust with only integers and booleans. All `.sco` files in a source
directory form one program. This page covers what is specific to Minecraft; see
[examples](../examples) for whole programs.

## Calling exported functions from commands

With a pack namespace `demo`, hand-written commands call an exported function by
setting its argument holders in the `__demo` objective, running the function,
then reading `$<name>.ret __demo`:

```mcfunction
scoreboard players set $add.arg0 __demo 30
scoreboard players set $add.arg1 __demo 12
function demo:add
scoreboard players get $add.ret __demo
```

The call may overwrite the argument holders, so set them again before the next
call.

## Interpolating values into commands

Inside a `run` or `test` string, `{name}` where `name` is an `int` local,
parameter or top-level `const` interpolates its decimal value. Any other brace
text (such as JSON `{"text":"hi"}` or NBT `{Count:1b}`) stays literal:

```sco
const W: int = 7;

export fn main() {
    for i in 0..3 {
        let v = i * i - 5;
        run "scoreboard players set #p{i} res {v}";
    }
    run "say {W}";
}
```

A value known at compile time (a `const`, or a local defined by a constant
expression at `-O1`/`-O2`) is spliced directly into the command text, so
`run "say {W}"` emits `say 7` and no macro function. When at least one value is
only known at run time, Scorch stores the values in storage `<ns>:__ m.v0`,
`m.v1`, ... and calls a generated macro function
`<ns>:__/f<F>/m<n> with storage <ns>:__ m`; the macro file holds the command
with `$(v0)`, `$(v1)`, ... placeholders. An interpolated `test("... {n} ...")`
becomes a macro returning 1 or 0, stored with
`execute store result score ... run function ... with storage`. Literal text
containing `$(` is not escaped in a macro template: it is treated as a macro
placeholder when the macro runs.

## Arrays

Top-level arrays of `int` or `bool` have a constant size and are shared by all
functions:

```sco
const N: int = 16;
var seen: [bool; N];
var count: [int; 4];

export fn main() {
    for i in 0..N {
        if !seen[i] {
            count[i % 4] += 1;
            seen[i] = true;
        }
    }
}
```

- Elements start at 0 / `false` when the pack is first loaded and **keep their
  values** across calls, `/reload` and server restarts. Clear an array yourself
  if every run must start fresh.
- Reading outside the array gives 0 / `false` and writing outside it does
  nothing. A constant index outside the array is a compile error.
- All arrays of a pack together may have at most 16384 elements.
- Element `i` is the score holder `$a.<name>.<i>` in the objective `__<ns>`, so
  other commands can read it.

An index known at compile time costs nothing extra. A run-time index needs a macro
function; the optimizer shares one between neighbouring accesses and drops bounds
checks it can prove unnecessary (see "Arrays" in [codegen.md](codegen.md)).

## Recursion

Recursion and mutual recursion work. Only recursive call sites whose caller and
callee are in the same call-graph cycle save the caller's live scores to
`storage <ns>:__ s`; every other call keeps static score holders.

```sco
fn fib(n: int) -> int {
    if n < 2 {
        return n;
    }
    return fib(n - 1) + fib(n - 2);
}
```

## Errors

The diagnostic codes are listed in [errors.md](errors.md). Diagnostics include
optional note and help lines, and "did you mean" suggestions for unknown names
and functions.

## Known limitations

- The simulator supports only the `execute` subforms Scorch emits (`if`/`unless
  score`, `store`, `run`) plus `if <stubbed condition>`, so raw `run` commands
  using e.g. `execute as/at` cannot be simulated.
- `for i in a..=2147483647` never terminates.
- `$(` inside interpolated text is not escaped.
- Arrays are top-level only: no local arrays, array parameters or nested arrays.
- Recursive calls save live values to a storage stack; they cost 4k + 2 commands
  for k saved values per call (see [codegen.md](codegen.md)).
