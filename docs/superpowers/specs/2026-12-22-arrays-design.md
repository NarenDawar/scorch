# Scorch milestone 4: arrays

*Design, 2026-12-22. Status: approved 2026-12-22. Extends `2026-12-18-scorch-design.md`; game facts (Q numbers) are in `docs/semantics.md`.*

## Intent

Scorch cannot express a sieve, a sort, a grid or a queue. Milestone 4 adds fixed-size arrays and keeps the project's claim: at `-O2`, no more executed commands than a careful hand-written pack.

## The language

```
const N: int = 100;
var composite: [bool; N];        // top level only
var count: [int; 8];

export fn sieve() {
    for i in 0..N { composite[i] = false; }
    for i in 2..N {
        if !composite[i] {
            var j = i * i;
            while j < N { composite[j] = true; j += i; }
        }
    }
}
```

- **Declaration:** `var name: [int; SIZE];` or `[bool; SIZE]`, at top level. `SIZE` is a constant expression, at least 1. All arrays in a pack together hold at most 16,384 elements.
- **Use:** `a[i]` is an expression; `a[i] = v` and `a[i] += v` (and the other compound forms, `int` only) are statements. The index is an `int`, evaluated once, before the right-hand side.
- **Lifetime:** contents persist across calls, ticks, `/reload` and server restarts. Elements start at `0` / `false`. Code that wants a fresh array clears it.
- **Out of range:** a constant index out of range is a compile error. At run time, a read gives `0` / `false` and a write does nothing.
- **Recursion:** arrays are shared by all calls and never saved to the recursion stack.
- **From commands:** element `i` is the score `$a.<name>.<i>` in `__<ns>`, documented like `$<fn>.arg<i>`.

**Not in this milestone:** local arrays, arrays as parameters or return values, array literals, `a[i]` inside `{...}` interpolation (use a `let`), nested arrays (write `g[y * W + x]`), global scalars, structs.

## Approaches

**Element storage**
- **One score per element (chosen):** a constant index is an ordinary score, so it costs no more than a local. A run-time index needs a macro.
- NBT list in storage: every access crosses between storage and scores (2 commands even at a constant index), and run-time indexes still need a macro.

**Run-time indexing**
- **Macro functions (chosen):** 4 commands for one access: store the index (2), call (1), macro line (1).
- Branch tree over elements: by the measured cost rules it only wins at one or two elements. Not built.

**Scope**
- **Top level only (chosen):** fits persistent game state. Local arrays would pay one command per element to clear on every call, and would need stack frames under recursion.

**Out-of-range writes**
- **Ignored (chosen):** adds one guard command to a run-time write unless the compiler proves the index in range. Behavior is the same at every optimization level.
- Unspecified: saves the guard, but lets optimization levels disagree, which the project's anti-goals forbid.

## How it compiles

**IR.** `ArrayLoad { array, index }` and `ArrayStore { array, index, value }`; the module lists its arrays. The interpreter implements the semantics above and remains the reference.

**Load function.** `scoreboard players add <element> <obj> 0` for each element: creates missing elements at 0 and keeps existing values. Every element is therefore always set, so conditions may read it directly. Out-of-range holders are never created, so reading one through `operation =` gives 0 (Q11) without a guard.

**`-O0`.** One macro call per run-time access; every run-time write is guarded.

**`-O1` / `-O2`:**
1. *Constant indexes* become plain scores, used directly as operands and conditions.
2. *Shared macro bodies.* From the first run-time access onward, the rest of the block (its branch included) moves into one macro function. Each index is stored once and further accesses cost only their own line. An index computed after the split starts another macro.
3. *Operand fusion.* `s += a[i]`, `a[i] += x` and `if a[i] < a[j]` use the element directly, not through a register, when no intervening write can change it and the index is proven in range (an out-of-range holder is unset, which fails conditions).
4. *Range facts.* Prove `0 <= index < SIZE` from constant loop bounds and dominating comparisons, to drop guards and allow fusion. Unproven means guarded.

**`-O2` only:**
5. *Unrolling.* Fully unroll loops with a constant trip count of at most 16, under a size budget. Their indexes become constants.
6. *Load/store forwarding* within a block. Two accesses may alias unless both indexes are known and different. `run`, `test` and calls to functions that touch arrays are barriers.

`ArrayStore` is a side effect; a function touching arrays is not pure. Dead code elimination may drop an unused `ArrayLoad`.

## Verified against the game first

New probes, recorded in `docs/semantics.md` before codegen starts:
- `add <unset> 0` creates the holder at 0 and leaves an existing value alone.
- A macro line may contain `$a.grid.$(i)`: a literal `$` not followed by `(`. If not, holders get another prefix.
- Cost and `return` behavior of a multi-line macro function that ends in a branch.

If a probe contradicts this design, the design changes before any code is written.

## Testing and done

- Unit and snapshot tests per layer; end-to-end programs including out-of-range reads and writes, aliasing (`a[i]`, `a[j]` with `i == j`), arrays under recursion, and arrays touched by an export called from `run`.
- The random program generator produces array code, in and out of range. 3,000 seeds agree across the interpreter and `-O0/1/2`.
- Three new benchmarks with hand-written references: `sieve`, `insertion_sort`, `histogram`. Existing benchmarks do not get worse.
- The real-game suite passes on 26.4.1.
- **Done** when all of that holds and each new benchmark is at or below 1.00x its reference, or the README explains why not. `fib_rec` and `macro_tp` are not targets here.

## Left to the builder

File layout, error code numbers and wording, the unroll budget, the order of passes, benchmark inputs.
