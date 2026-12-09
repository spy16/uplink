# Uplink

One person, a crew of agents, and a board of what needs you. A native macOS app in Rust on GPUI, and a CLI that runs anywhere tmux does.

[DESIGN.md](DESIGN.md) is the design, [PLAN.md](PLAN.md) the build plan, [UNIT.md](UNIT.md) the unit file, [docs/HANDOFF.md](docs/HANDOFF.md) how it got here.

## Setup

```sh
xcode-select --install                                  # once
curl https://sh.rustup.rs -sSf | sh                     # Rust stable
brew install tmux gh
gh auth login                                           # and `claude` (or `codex`) signed in
git clone https://github.com/spy16/uplink && cd uplink
scripts/bundle.sh                                       # target/Uplink.app, both binaries, ad-hoc signed
cp -R target/Uplink.app /Applications/
ln -sf /Applications/Uplink.app/Contents/MacOS/uplink ~/.local/bin/uplink   # any dir on PATH
uplink init ~/uplink/work
```

Name the workspace in `~/.uplink/config.toml` (below), then open Uplink. To update: `git pull`, `scripts/bundle.sh`, quit
the app, copy it over again. Agent sessions live on their own tmux server, so quitting never ends them.

While working on Uplink itself: `cargo run -p uplink-app`, `cargo run -p uplink-cli -- ls`. The CLI alone needs only
Rust and tmux.

## Workspaces

```sh
uplink init ~/uplink/work
```

then name it in `~/.uplink/config.toml`, so the app finds it from anywhere:

```toml
workspace = "~/uplink/work"            # the default

[workspaces.work]
root = "~/uplink/work"
env = { GH_CONFIG_DIR = "~/.config/gh-work" }

[workspaces.home]
root = "~/uplink/home"
env = { CLAUDE_CONFIG_DIR = "~/.claude-home" }   # another Claude account

[plugins]                              # all on unless switched off
reviews = true
schedules = true
notes = true
control = true
slack = false                          # off unless switched on: docs/slack.md
```

Everything a workspace runs (its agents, `git`, `gh`, schedule commands) gets its `env`. Agents run on Uplink's own tmux server: `tmux -L uplink ls`.

The agent is Claude Code unless a workspace's `.uplink/config.toml` (or the base file) says otherwise:

```toml
[agent]
kind = "codex"                         # claude (default) or codex
command = "/opt/homebrew/bin/codex"    # optional: else the kind's name on PATH
args = ["--search"]                    # optional: before anything uplink adds
stream = false                         # terminal only; on by default: sessions open as a stream, ⌘T flips
```

A Codex workspace gets `AGENTS.md` and `.agents/skills/`, and its account comes from `CODEX_HOME` in `env`. Codex runs with `sandbox_mode = "workspace-write"` so a unit's checkouts are writable; `-s …` in `args` overrides it. On the first session Codex asks you to trust the workspace folder and uplink's hooks — once per Codex account, as every session's hook commands are the same.

## The CLI

```sh
uplink                           # the board
uplink new Candle gap on resume  # prints the slug
uplink task add <slug> agent Reproduce the gap
uplink start <slug>              # the agent, resuming its conversation
uplink attach <slug>             # into its tmux session
uplink send <slug> text…         # at its prompt
uplink defer <slug> 2d -m why    # surface, close, peek, kill, checkout, note…
uplink --help
```

## Layout

| | |
| --- | --- |
| `crates/md` | the unit file's Markdown |
| `crates/core` | units, tasks, sessions, the store |
| `crates/api` | the host's backend: workspaces, the core API (`units`), the plugin trait, the runtime threads |
| `crates/ui` | the window shell, the core's screens, widgets plugins share |
| `plugins/*` | control, reviews, schedules, notes: each a backend (`api.rs`) and screens (`ui.rs`, behind the `ui` feature); slack, a backend only |
| `apps/cli`, `apps/app` | the two binaries |
