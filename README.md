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

## End-to-end tests

The programs under `crates/scorch-cli/tests/programs/*.sco` are data-driven tests
run by `crates/scorch-cli/tests/e2e.rs`. Each program has header comments:

- `// call: <fn>` starts an exported function (one or more)
- `// expect: <holder> <obj> = <n>` checks a score
- `// stub: <condition> = true|false` stubs a raw `execute` condition
- `// error: <code>` expects a compile diagnostic
- `// sim-error: chain-limit` expects the simulator to hit the chain limit

Run them with:

```sh
cargo test -p scorch-cli --test e2e
```

## Real-game agreement tests

The ignored tests in `crates/scorch-mc/tests/realgame.rs` compare the simulator
against a real Minecraft server for `examples/sum_squares` and
`tests/programs/arith.sco`. They need the server under `tools/`:

```sh
cargo run -p scorch-mc -- setup
cargo test -p scorch-mc --test realgame -- --ignored
```

Real-game status: **passing** on Minecraft Java 26.4.1 (2026-12-18): `sum_squares`
and every `arith` expectation match both the expected values and the simulator.

## Milestone status

Milestone 1 (`-O0`): lexer, parser, semantic analysis, SSA IR, naive codegen,
simulator, end-to-end programs and harness are complete. Optimizations (`-O1`,
`-O2`) are not yet implemented.

## Known limitations (milestone 1)

- The simulator supports only the `execute` subforms Scorch emits (`if`/`unless
  score`, `store`, `run`) plus `if <stubbed condition>`, so raw `run` commands
  using e.g. `execute as/at` cannot be simulated.
- `for i in a..=2147483647` never terminates.
- Recursion is rejected (`E0211`).
- Exported functions take no parameters.

## Baseline (`-O0`)

`cargo run -p scorch-cli -- run examples/sum_squares main` executes **167**
commands. That is the `-O0` baseline milestone 2 must beat (the hand-written
minimum for `sum_squares(10)` in the simulator's `loop_sums_squares` test is
**64** commands).
