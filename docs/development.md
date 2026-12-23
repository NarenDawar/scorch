# Working on Scorch

Before finishing a change, run the tests and the linter:

```sh
cargo test --workspace
cargo clippy --workspace -- -D warnings
```

## Optimization levels

`build`, `run`, `explain` and `bench` take `-O0`, `-O1` or `-O2` (default `-O2`).

- `-O0`: naive code generation, one register per SSA value.
- `-O1`: constant folding, algebraic simplification, CFG simplification, DCE,
  plus the optimizing back end.
- `-O2`: adds inlining, sparse conditional constant propagation, branch
  threading (removes the bool joins `&&` / `||` produce), tail duplication of
  tiny return blocks reached with constants (so `return 1` stores `1` directly),
  reuse of array elements already loaded or stored, stepping values such as
  `i * 3 - 7` by a constant instead of recomputing them, loop rotation (a small loop header is copied onto the loop
  entry so constants fold there) and unrolling of small constant-trip loops.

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
- copy merging across parameters and results, so a recursive call updates its
  argument in place, and macro arguments copied inside storage when their value is
  already there;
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
| fib_rec | 4182 | 9525 | 4182 | 1.00 |
| gcd | 23 | 52 | 20 | 0.87 |
| histogram | 1302 | 3646 | 1365 | 1.05 |
| insertion_sort | 737 | 3142 | 848 | 1.15 |
| is_prime | 703 | 1677 | 702 | 1.00 |
| isqrt | 93 | 207 | 91 | 0.98 |
| macro_tp | 85 | 186 | 86 | 1.01 |
| powmod | 104 | 298 | 104 | 1.00 |
| sieve | 1342 | 3900 | 1343 | 1.00 |
| sum_squares | 65 | 167 | 66 | 1.02 |

The `+1` on sum_squares is the copy of `#n` into a compiler holder, which keeps
Scorch's "unset reads as 0" semantics (Q11): `execute if score` fails on an
unset holder, so reading `#n bench` directly in the loop test would be unsound.

`insertion_sort` has the same 9 commands per shifted element as the reference; the
rest is spent around each insertion. The reference leaves the loop from inside when
it reaches index 0, while Scorch copies the final index to the slot the last store
uses and enters the loop through one more function. `histogram` pays one extra
function call per pass in its first loop, whose body does arithmetic before it
stores the index.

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

## Differential tests

`crates/scorch-cli/tests/differential.rs` runs every end-to-end program and
random generated programs through the IR interpreter and the simulator at every
level and compares scores and array contents. `SCORCH_FUZZ=<n>` sets the number of random
seeds and `SCORCH_FUZZ_START=<n>` the first one, so a long run can be split over
several processes.

## Real-game agreement tests

The ignored tests in `crates/scorch-mc/tests/realgame.rs` compare the simulator
against a real Minecraft server: `examples/sum_squares` and `arith.sco` at
`-O0`, and every end-to-end program, every benchmark at `-O2` and every
hand-written reference. They need the server under `tools/`:

```sh
cargo run -p scorch-mc -- setup
cargo test -p scorch-mc --test realgame -- --ignored --test-threads=1
```

Status: **passing** on Minecraft Java 26.4.1 (2026-12-22). All expectations match both the
expected values and the simulator.

## Making a release

Set the version in `crates/scorch-cli/Cargo.toml`, then on Windows with Python 3 run:

```sh
python scripts/release.py
```

It writes the two release downloads to `target/release-files`. Keep their names: the
README links to them.

## Website

`python scripts/site.py` builds the website from `site/` and the Markdown docs into
`target/site` (it needs `pip install markdown-it-py`). GitHub publishes it on every push
to master that changes one of those files. A new docs page needs an entry in `PAGES`.
