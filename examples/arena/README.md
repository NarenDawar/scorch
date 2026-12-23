# Arena

A small wave-survival game for Minecraft Java 26.4.1, written in Scorch. Survive ten
waves around the spot where you start. Waves get bigger and tougher, waves 5 and 10
bring a ravager, and a cleared wave gives XP, food and healing.

## Play

Download [arena-datapack.zip](https://github.com/NarenDawar/scorch/releases/latest/download/arena-datapack.zip),
or build it yourself:

```sh
cargo run --release -p scorch-cli -- build examples/arena -o out/arena --ns arena
```

Copy the zip or the `out/arena` folder into your world's `datapacks` folder and run `/reload`.
Stand on open, fairly flat ground, not in Peaceful, with your gear on.

- `/trigger arena.play` starts a fight. It works without cheats. Everybody within 16
  blocks joins. `/function arena:start` does the same.
- `/function arena:stop` ends it.
- You are out when you die or go more than 40 blocks away. The fight is lost when
  nobody is left.

The numbers to tune are the constants at the top of `main.sco`, `load` (prices and
first waves of the mobs) and `fill_queue` (the size of a wave).

## Test

`crates/scorch-mc/tests/arena.rs` plays all ten waves, a win and a loss on the real
server, with a villager as the fighter:

```sh
cargo test -p scorch-mc --test arena -- --ignored
```

It does not cover what only a player sees or does: titles, sounds, rewards, the
trigger, leaving the arena, and whether the waves are fun and fair.

## What the language was missing

Most important first:

1. **Entity context.** There is no way to run Scorch code `as` or `at` an entity, so
   every such line is a raw string, and the selector of the center marker is written
   out again and again. Calling Scorch code that way needs an exported function and
   the pack's own namespace inside a string (`run function arena:start`).
2. **Command results as values.** Counting mobs or getting a random number takes a raw
   `execute store result score` into a helper score and then a `score(...)` read.
3. **Global variables.** The game's state lives in five one-element arrays. They cost
   nothing extra, but `phase[0]` reads badly.
4. **Text constants.** Four nearly identical `summon` lines cannot share their common
   parts, and there are no arrays of names.
5. **Checked commands.** A typo in a raw command only shows on the server, and one in a
   line with inserted values does not show at all.
