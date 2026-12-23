<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/wordmark-dark.svg">
    <img src="docs/assets/wordmark-light.svg" alt="Scorch: a programming language for Minecraft datapacks" width="456">
  </picture>
</h1>

<p align="center">
  <b>A programming language that compiles to Minecraft datapacks.</b><br>
  Write functions, loops and arrays. Get about as few commands as a careful hand-written pack.
</p>

<p align="center">
  <a href="https://narendawar.github.io/scorch/">Website</a> ·
  <a href="docs/language.md">Language</a> ·
  <a href="examples/arena">Example game</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="docs/development.md">Development</a>
</p>

Scorch is a small typed language and an optimizing compiler, written in Rust, for
Minecraft Java 26.4.1. It turns `.sco` source files into `.mcfunction` files, so you don't
have to write scoreboard math, `execute` chains and macros by hand.

You write this:

```rust
#[load]
fn init() { run "scoreboard objectives add test dummy"; }

export fn main() { score("#result", "test") = sum_squares(10); }

fn sum_squares(n: int) -> int {
    var total = 0;
    for i in 0..n { total += i * i; }
    return total;
}
```

`main` becomes one command, because everything in it is known at compile time:

```mcfunction
scoreboard players set #result test 285
```

## What you get

- **A real language:** typed functions, recursion, `for` and `while` loops, and arrays
  that survive restarts.
- **Raw commands where you need them:** `run "say {n}"` puts values straight into any
  command, with macros generated for you.
- **An optimizing compiler:** inlining, constant propagation, loop unrolling and register
  allocation, all measured in executed commands.
- **A simulator:** run a function and count its commands without opening the game.
- **Helpful errors:** source locations, notes and "did you mean" suggestions.

## Quick start

**Just play the example game:** put
[arena-datapack.zip](https://github.com/NarenDawar/scorch/releases/latest/download/arena-datapack.zip)
in the `datapacks` folder of a Minecraft Java 26.4.1 world, run `/reload`, and start with
`/trigger arena.play`. [Arena](examples/arena) is a ten-wave survival game written
entirely in Scorch.

**Write your own on Windows:** unpack
[scorch-windows-x64.zip](https://github.com/NarenDawar/scorch/releases/latest/download/scorch-windows-x64.zip),
open a terminal in that folder, and compile an example:

```powershell
.\scorch build examples\arena -o out\arena --ns arena
```

**Build from source** with [Rust](https://rustup.rs), on any system:

```sh
git clone https://github.com/NarenDawar/scorch
cd scorch
cargo run --release -p scorch-cli -- build examples/arena -o out/arena --ns arena
```

To try a function without the game, use `run` instead of `build`:

```sh
cargo run --release -p scorch-cli -- run examples/sum_squares main
```

## Benchmarks

Commands executed by Scorch's output and by hand-written reference packs. Lower is
better. Ten of the twelve are within 2% of the reference or beat it.

| Benchmark | Hand-written | Scorch | Ratio |
|---|--:|--:|--:|
| collatz | 1045 | 893 | 0.85 |
| fib_iter | 126 | 125 | 0.99 |
| fib_rec | 4182 | 4182 | 1.00 |
| gcd | 23 | 20 | 0.87 |
| histogram | 1302 | 1365 | 1.05 |
| insertion_sort | 737 | 848 | 1.15 |
| is_prime | 703 | 702 | 1.00 |
| isqrt | 93 | 91 | 0.98 |
| macro_tp | 85 | 86 | 1.01 |
| powmod | 104 | 104 | 1.00 |
| sieve | 1342 | 1343 | 1.00 |
| sum_squares | 65 | 66 | 1.02 |

Reproduce them with `cargo run --release -p scorch-cli -- bench`. The
[development notes](docs/development.md#benchmarks) explain the two that are behind.

## Tested against the real game

Every test program and benchmark also runs on a real Minecraft 26.4.1 server, and its
results must match the simulator. Randomly generated programs check that the optimizer
never changes what a program does.

## Questions

**Do players need a mod?** No. The output is a normal datapack for vanilla Minecraft Java.

**Which versions work?** Only Java 26.4.1 (pack format 129) is supported and tested.
Bedrock Edition has no datapacks.

**Can I still use normal commands?** Yes. `run "..."` takes any command. Selecting entities
with `as` and `at` always goes through it, because Scorch has no syntax for that yet.

**What are the alternatives?** Other languages that compile to datapacks include
[Cobble](https://github.com/deveworld/cobble) (Python-like),
[JMC](https://pypi.org/project/jmcfunction/) (JavaScript-like),
[MCFPP](https://github.com/MinecraftFunctionPlusPlus/MCFPP) (C-like, object-oriented) and
[Shulkerscript](https://docs.rs/crate/shulkerscript/latest). Scorch focuses on running few
commands, and on checking its results against the real game.

## Documentation

| Page | What is in it |
|---|---|
| [Language](docs/language.md) | Exported functions, values in commands, arrays, recursion, limitations |
| [Minecraft command facts](docs/command-facts.md) | Scoreboard rounding, command limits and costs, measured |
| [Errors](docs/errors.md) | Every diagnostic code |
| [Development](docs/development.md) | Optimization levels, benchmarks, tests |
| [Code generation](docs/codegen.md) | How programs become commands |
| [Semantics](docs/semantics.md) | The raw measurements behind the facts page |

## License

[MIT](LICENSE). Scorch is not affiliated with Mojang or Microsoft.
