<p align="center">
  <img src="crates/ui/assets/icon/app.svg" width="128" alt="">
</p>

<h1 align="center">Uplink</h1>

<p align="center"><b>One person, a crew of agents, and a board of what needs you.</b></p>

<p align="center">
  <a href="https://github.com/spy16/uplink/actions/workflows/ci.yml"><img src="https://github.com/spy16/uplink/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/rust-1.89%2B-orange?logo=rust" alt="Rust 1.89+">
  <img src="https://img.shields.io/badge/macOS-14%2B-black?logo=apple" alt="macOS 14+">
  <img src="https://img.shields.io/badge/agents-Claude%20Code%20%7C%20Codex-8A63D2" alt="Agents">
  <img src="https://img.shields.io/badge/slopware-d97757" alt="slopware">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="License: MIT"></a>
</p>

A native macOS app in Rust on
[GPUI](https://www.gpui.rs), and a CLI that runs anywhere tmux does.

- **Units**: one piece of work, one agent session, one Markdown file. The board shows whose turn each one is.
- **Stream view**: a Claude session as a rendered conversation (Markdown, diagrams, images, questions), with
  its terminal one key away.
- **Reviews**: hand over PRs, read the agent's drafts, keep or drop comments, submit. [docs/reviews.md](docs/reviews.md)
- **Control, schedules, notes, Slack**: a front desk agent, timed commands, durable notes, and a bot that
  hands Slack messages to your agents. [docs/slack.md](docs/slack.md)

## Setup

### Install

Needs macOS 14+, Rust 1.89+, the Xcode command line tools, `tmux`, `gh`, and `claude` or `codex` signed in.

```sh
xcode-select --install
curl https://sh.rustup.rs -sSf | sh
brew install tmux gh && gh auth login

git clone https://github.com/spy16/uplink && cd uplink
scripts/bundle.sh                                  # target/Uplink.app, ad-hoc signed
cp -R target/Uplink.app /Applications/
ln -sf /Applications/Uplink.app/Contents/MacOS/uplink ~/.local/bin/uplink   # any directory on PATH
```

To update: `git pull && scripts/bundle.sh`, quit Uplink, copy the app over again. Agent sessions run on
Uplink's own tmux server (`tmux -L uplink ls`), so quitting the app never ends them.

### Workspaces

```sh
uplink init ~/uplink/work
```

Then name it in `~/.uplink/config.toml`:

```toml
workspace = "~/uplink/work"            # the default

[workspaces.work]
root = "~/uplink/work"
env = { GH_CONFIG_DIR = "~/.config/gh-work" }

[workspaces.home]
root = "~/uplink/home"
env = { CLAUDE_CONFIG_DIR = "~/.claude-home" }   # another Claude account

[github]
org = "acme"                           # bare repo names (`api#12`) are under it

[plugins]                              # all on unless switched off
reviews = true
schedules = true
notes = true
control = true
slack = false                          # off unless switched on
sync = true
```

Everything a workspace runs (its agents, `git`, `gh`, schedule commands) gets its `env`. A workspace's own
`.uplink/config.toml` overrides the base file for that workspace; `[plugins] reviews = false` there switches a
plugin off in that workspace only.

A workspace that is a git clone can sync itself: set `[git] sync = "15m"` in its `.uplink/config.toml` and the app
commits what `.gitignore` lets through, rebases on the upstream and pushes, on that interval. The status bar shows the
last sync; click it to sync now. A rebase that conflicts is undone and the status turns red until you reconcile it by
hand. `.cache/` is ignored, for anything that must not be committed.

### Agent

Claude Code unless the config says otherwise:

```toml
[agent]
kind = "codex"                         # claude (default) or codex
command = "/opt/homebrew/bin/codex"    # optional: else the kind's name on PATH
args = ["--search"]                    # optional: before anything uplink adds
stream = false                         # terminal only; on by default, ⌘T flips
```

A Codex workspace gets `AGENTS.md` and `.agents/skills/`, and its account comes from `CODEX_HOME` in `env`. Codex
runs with `sandbox_mode = "workspace-write"` so a unit's checkouts are writable; `-s …` in `args` overrides it.

### Reviews

**Manual.** Nothing to set up beyond `gh auth login`. Hand over PRs and a Claude session drafts a review of each;
you keep, drop or edit comments and submit from the app:

- Reviews page: `N`, then PR links or `owner/repo#n`, a note for the reviewer under them
- ⌘K: paste one or more PR links → *Review N PRs together*
- `uplink review <pr>… [-m <note>]`, or DM the Slack bot "review api#12"

**Auto.** The review loop picks up PRs by rule and posts its drafts on its own, unless a draft raises you. Off
until a workspace's `.uplink/config.toml` has:

```toml
[reviews.auto]
approve = false                        # true: may approve a clean PR on its own
since = "2026-12-01"                   # never picks up a PR last updated before this day

[[reviews.auto.rule]]
repos = ["api", "web"]
requested = true                       # only PRs that ask you for a review by name

[[reviews.auto.rule]]
repos = ["proto"]
authors = ["alex"]
paths = ["proto/**"]                   # globs over the PR's changed files
```

Every field and how posting decides: [docs/reviews.md](docs/reviews.md#the-review-loop).

### Slack

Tag the bot in a channel or DM it, and control gets the message; agents answer in the thread as the bot.

1. Create an app at <https://api.slack.com/apps> → *From a manifest*, with the manifest in
   [docs/slack.md](docs/slack.md#set-up).
2. *Basic Information* → *App-Level Tokens*: make one with `connections:write` (the `xapp-` token).
3. Install the app to your Slack workspace; *OAuth & Permissions* gives the `xoxb-` bot token.
4. Copy your member ID: your Slack profile → ⋯ → *Copy member ID*.
5. Add to `~/.uplink/config.toml` (only the base file may set `[slack]`), then restart Uplink:

   ```toml
   [slack]
   bot_token = "xoxb-…"
   app_token = "xapp-…"
   user_id = "U…"                      # only you get through

   [plugins]
   slack = true
   ```

6. `/invite @uplink` in each channel you tag it in.

### Schedules

Shell commands on a timer, run while the app is open. In a workspace's `.uplink/schedules.toml`:

```toml
[[schedule]]
title = "standup"
crontab = "30 9 * * 1-5"
command = "uplink send standup 'Post the standup summary'"
enabled = true
```

Or `uplink sched add <title> <when> <command…>`, where `when` is a crontab, `@every 1h` or `tomorrow 9am`.

### Control and notes

Nothing to set up. Control is the workspace's standing agent: it takes what you say before you decide where it
belongs, and Slack messages land there. Notes are the workspace's `notes/**/*.md`, which agents keep through
`uplink note`.

### Look

Twelve themes (Tokyo Night, Catppuccin, Nord, Dracula, Gruvbox, Rosé Pine, One Dark, Solarized, GitHub, Uplink
Dark and Light) or your own, backdrops, frames and terminal font: [docs/ui.md](docs/ui.md#themes).

```toml
[appearance]
theme = "tokyo-night"
```

## Development

```sh
cargo run -p uplink-app                # the app
cargo run -p uplink-cli -- ls          # the CLI
cargo fmt --all && cargo clippy --workspace --all-targets --no-deps -- -D warnings && cargo test --workspace
```

[DESIGN.md](DESIGN.md) is the design, [UNIT.md](UNIT.md) the unit file, [PLAN.md](PLAN.md) the build plan.
Third-party notices: [THIRD_PARTY.md](THIRD_PARTY.md).

## License

[MIT](LICENSE).
