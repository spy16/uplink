# Uplink

One person, a crew of agents, and a board of what needs you. A native macOS app in Rust on GPUI.

[DESIGN.md](DESIGN.md) is the design, [PLAN.md](PLAN.md) the build plan, [UNIT.md](UNIT.md) the unit file, [docs/HANDOFF.md](docs/HANDOFF.md) how it got here.

```sh
cargo test
cargo run -p uplink          # the window
scripts/bundle.sh            # target/Uplink.app, ad-hoc signed
```

Needs Rust stable, Xcode command line tools, `tmux`, `gh`, `claude`.
