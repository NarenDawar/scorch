# Scorch: notes for implementers

- Rust workspace (edition 2024, Rust 1.93). Crates live in `crates/<name>/`.
- Allowed dependencies: `clap` 4 (derive), `ariadne`, `insta` (dev), `tempfile` (dev). Add no others.
- The design spec is `docs/superpowers/specs/2026-12-18-scorch-design.md`. The current build plan is `docs/superpowers/plans/2026-12-22-scorch-milestone-4.md` (arrays design: `docs/superpowers/specs/2026-12-22-arrays-design.md`). Measured game facts: `docs/semantics.md` (binding).
- Tests first: write the failing test, run it, then implement.
- Before finishing, run `cargo test --workspace` and `cargo clippy --workspace -- -D warnings`. Both must be clean.
- Never edit files under `tools/`, and never read or run anything outside this folder.
- Do not weaken or delete existing tests.
- Keep files focused; follow the file layout the task gives.
