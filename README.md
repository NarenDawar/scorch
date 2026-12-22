# Scorch

Scorch is a small compiled language that targets Minecraft Java datapacks. It
compiles `.sco` source files into a standard datapack and ships a simulator that
executes the generated `.mcfunction` commands with the measured command semantics
of Minecraft Java 26.4.1 (see `docs/semantics.md` and `docs/codegen.md`).

## Quick start

Compile a source directory into a datapack:

```sh
cargo run -p scorch-cli -- build examples/sum_squares -o out/sum_squares
```

Compile and simulate an exported function:

```sh
cargo run -p scorch-cli -- run examples/sum_squares main
```

`run` runs the `minecraft:load` tag first, then calls the named function and
prints the result (if the function returns a value), the executed command count
and any raw commands.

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
checks it can prove unnecessary (see "Arrays" in `docs/codegen.md`).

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

The diagnostic codes are listed in `docs/errors.md`. Diagnostics include
optional note and help lines, and "did you mean" suggestions for unknown names
and functions.

## End-to-end tests

The programs under `crates/scorch-cli/tests/programs/*.sco` are data-driven tests
run by `crates/scorch-cli/tests/e2e.rs`. Each program has header comments:

- `// set: <holder> <obj> = <n>` sets a score before the next action
- `// call: <fn>` starts an exported function (one or more)
- `// check: <holder> <obj> = <n>` checks a score at that point in the actions
- `// expect: <holder> <obj> = <n>` checks a score after all actions
- `// stub: <condition> = true|false` stubs a raw `execute` condition
- `// error: <code>` expects a compile diagnostic
- `// sim-error: chain-limit` expects the simulator to hit the chain limit

Run them with:

```sh
cargo test -p scorch-cli --test e2e
```

## Optimization levels

`build`, `run`, `explain` and `bench` take `-O0`, `-O1` or `-O2` (default `-O2`).

- `-O0`: naive code generation, one register per SSA value.
- `-O1`: constant folding, algebraic simplification, CFG simplification, DCE,
  plus the optimizing back end.
- `-O2`: adds inlining, sparse conditional constant propagation, branch
  threading (removes the bool joins `&&` / `||` produce), tail duplication of
  tiny return blocks reached with constants (so `return 1` stores `1` directly),
  reuse of array elements already loaded or stored, loop rotation (a small loop header is copied onto the loop entry so
  constants fold there) and unrolling of small constant-trip loops.

The optimizing back end (`-O1`/`-O2`) does:

- register allocation with coalescing of block params and two-address
  affinities (`d = a op b` reuses `a`'s register, or `b`'s for commutative ops);
- early argument copies: a loop latch that rotates values (`x = y; y = f(x)`)
  copies into the dead param's register first, so the new value is computed in
  place;
- instruction selection by measured command cost: immediates (`add`/`remove`,
  `matches` ranges), constant holders loaded once for `*=` `/=` `%=`, conditions
  fused into `execute if score`;
- block layout with tail-paste of small blocks and loop-header duplication,
  `return run function` tail calls and if-conversion;
- arrays: range analysis removes bounds checks, one macro function serves
  neighbouring accesses, commands read elements directly, `a[i] += x` updates the
  element in place, and loops store the next index before the loop test;
- a text peephole pass: self-copy removal, swap-then-op (`x op= y` + swap
  through a temp becomes 3 commands), call forwarding, inlining a one-command
  `return run function` target, loop paste into the back-edge function, frame
  reuse between consecutive recursive calls, and deleting unreferenced
  functions.

`scorch explain <src> <fn>` prints the IR after each pass and the emitted files.

## Benchmarks

`cargo run -p scorch-cli -- bench` compiles every program in `bench/` at `-O0`
and `-O2`, runs it and its hand-written reference pack (`bench/*/ref`) in the
simulator, checks the expected scores and counts executed commands:

| bench | hand-written | -O0 | -O2 | -O2 / ref |
|---|---|---|---|---|
| collatz | 1045 | 2804 | 893 | 0.85 |
| fib_iter | 126 | 279 | 125 | 0.99 |
| fib_rec | 4182 | 9525 | 6041 | 1.44 |
| gcd | 23 | 52 | 21 | 0.91 |
| histogram | 1302 | 3646 | 1365 | 1.05 |
| insertion_sort | 737 | 3142 | 1130 | 1.53 |
| is_prime | 703 | 1677 | 702 | 1.00 |
| isqrt | 93 | 207 | 92 | 0.99 |
| macro_tp | 85 | 186 | 101 | 1.19 |
| powmod | 104 | 298 | 104 | 1.00 |
| sieve | 1342 | 3900 | 1343 | 1.00 |
| sum_squares | 65 | 167 | 66 | 1.02 |

The `+1` on sum_squares is the copy of `#n` into a compiler holder, which keeps
Scorch's "unset reads as 0" semantics (Q11): `execute if score` fails on an
unset holder, so reading `#n bench` directly in the loop test would be unsound.

The two milestone-3 benchmarks lose to hand-written packs. `fib_rec`: the
reference keeps one storage frame per call and saves the partial sum into it,
while Scorch saves whichever scores are live at each recursive call site and
routes the argument and result through the `.p0`/`.ret` holders, a few copies
per call. `macro_tp`: the reference steps `v` by 3 each iteration (strength
reduction), Scorch recomputes `i * 3 - 7` with a multiply; strength reduction
is not implemented yet.

`insertion_sort` is the array benchmark that clearly loses: about 14 commands per
shifted element against 9. The reference moves the "hole" index between two
storage slots with one storage-to-storage copy; Scorch computes `j + 1` in a score
and stores it again. The reference also compares two elements directly, while
Scorch loads `a[j]` once and jumps through one more function. `histogram` pays one
extra function call per pass in its first loop, whose body does arithmetic before
it stores the index.

## Real-game agreement tests

The ignored tests in `crates/scorch-mc/tests/realgame.rs` compare the simulator
against a real Minecraft server: `examples/sum_squares` and `arith.sco` at
`-O0`, and every end-to-end program, every benchmark at `-O2` and every
hand-written reference. They need the server under `tools/`:

```sh
cargo run -p scorch-mc -- setup
cargo test -p scorch-mc --test realgame -- --ignored --test-threads=1
```

Real-game status: **passing** on Minecraft Java 26.4.1 (2026-12-22, milestone 4: arrays included): all
expectations match both the expected values and the simulator.

## Differential tests

`crates/scorch-cli/tests/differential.rs` runs every end-to-end program and
random generated programs through the IR interpreter and the simulator at every
level and compares scores and array contents. `SCORCH_FUZZ=<n>` sets the number of random
seeds and `SCORCH_FUZZ_START=<n>` the first one, so a long run can be split over
several processes.

## Milestone status

Milestone 1 (`-O0` compiler, simulator, harness), milestone 2 (optimizer,
optimizing back end, benchmarks), milestone 3 (completeness: recursion, exported
functions with parameters, interpolation through macros, diagnostics, loop
rotation) and milestone 4 (arrays and their optimizations, loop unrolling) are
complete.

## Known limitations

- The simulator supports only the `execute` subforms Scorch emits (`if`/`unless
  score`, `store`, `run`) plus `if <stubbed condition>`, so raw `run` commands
  using e.g. `execute as/at` cannot be simulated.
- `for i in a..=2147483647` never terminates.
- `$(` inside interpolated text is not escaped.
- Arrays are top-level only: no local arrays, array parameters or nested arrays.
- Recursive calls save live values to a storage stack; they cost 4k + 2 commands
  for k saved values per call (see `docs/codegen.md`).

## License

MIT, see [LICENSE](LICENSE).
