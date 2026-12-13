# Contributing

Issues and pull requests are welcome. For anything larger than a fix, open an issue first so we can agree on
the shape before you build it.

- Build and check: `cargo fmt --all && cargo clippy --workspace --all-targets --no-deps -- -D warnings && cargo test --workspace`.
- One change per PR, with a description of the problem and the fix. UI changes need a screenshot.
- Tests cover tricky logic in `crates/core` and `crates/md`; plumbing and UI need none.
- Keep code and prose short. Comments say what the code cannot: an invariant, an outside constraint, a unit.
- UI work follows the tokens in `crates/ui/assets/appearance/` and the spec in `docs/ui-layout.md`; update
  the spec in the same PR.
- No code copied from other projects. Dependencies are fine; list notable ones in `THIRD_PARTY.md`.
