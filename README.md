<p align="center">
  <img src="crates/ui/assets/icon/app.svg" width="128" alt="">
</p>

<h1 align="center">Uplink</h1>

<p align="center"><b>Mission control for a crew of coding agents.</b></p>

<p align="center">
  <a href="https://github.com/spy16/uplink/actions/workflows/ci.yml"><img src="https://github.com/spy16/uplink/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/macOS-14%2B%20·%20Apple%20silicon-black?logo=apple" alt="macOS 14+, Apple silicon">
  <img src="https://img.shields.io/badge/agents-Claude%20Code%20%7C%20Codex-8A63D2" alt="Agents: Claude Code, Codex">
  <img src="https://img.shields.io/badge/slopware-d97757" alt="slopware">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="License: MIT"></a>
</p>

You run five agents at once and lose track of which one is waiting on you. Uplink gives each piece of work a
**unit**: one Markdown file, one agent session. A board sorts every unit by whose turn it is: yours, the agent's,
or someone else's. Each agent is its CLI's own TUI in tmux, so every feature works as shipped, sessions survive
quitting the app, and `uplink attach` opens the same session from any terminal.

- **Board.** Focus, on deck, owed, deferred; each unit is a **blip**, a googly-eyed creature that hops while its agent works. Pin up to five units to Focus for the week; a preview shows the unit's summary,
  PRs and next tasks.
- **Stream view.** A Claude session as a readable conversation, with its terminal one key (`⌘T`) away.
- **PRs.** Each unit's PRs, with state and checks from `gh`. Hand PRs to a reviewer agent, keep or drop its draft
  comments, submit.
- **Release train.** What merged and is on its way to prod: each unit registers its release, reports every step, and
  checks it while it is monitored.
- **Control, todos, notes, Slack.** A front-desk agent for what has no unit yet, one timed list of what you, your
  agents and uplink itself have to do, durable notes the agents keep, and a Slack bot that hands messages to your agents.

<p align="center"><img src="docs/images/stream.png" alt="A unit's agent in the stream view: its reply with a status card, folded steps, and the composer"></p>

Native macOS, Rust on [GPUI](https://www.gpui.rs). Built mostly by agents working inside Uplink, and reviewed
before it merges; that is the badge.

## Install

Needs macOS 14+ on Apple silicon, `tmux`, `gh`, and [Claude Code](https://docs.claude.com/en/docs/claude-code)
or [Codex](https://github.com/openai/codex), signed in.

```sh
brew install tmux gh && gh auth login
npm install -g @anthropic-ai/claude-code && claude    # sign in once
```

**From a release.** Download `Uplink-<version>-arm64.zip` from
[Releases](https://github.com/spy16/uplink/releases/latest), unzip it into `/Applications`. The build is not
notarized, so clear the quarantine flag once:

```sh
xattr -dr com.apple.quarantine /Applications/Uplink.app
```

**From source** (Rust 1.89+, Xcode command line tools):

```sh
git clone https://github.com/spy16/uplink && cd uplink
scripts/bundle.sh                     # target/Uplink.app, signed by $UPLINK_SIGN (default uplink-dev) or ad-hoc
cp -R target/Uplink.app /Applications/
```

Then put the CLI on your PATH. Agents call `uplink` to update their units, so this step is required:

```sh
mkdir -p ~/.local/bin
ln -sf /Applications/Uplink.app/Contents/MacOS/uplink ~/.local/bin/uplink   # or any directory on PATH
```

## First unit

```sh
uplink doctor                         # what is missing on this Mac, and how to get it
uplink init ~/uplink                  # a workspace; the first time, also ~/.uplink/config.toml
open -a Uplink
uplink new "Try Uplink"               # prints the slug: try-uplink
uplink send try-uplink "Plan a weekend trip to the coast: three options, one table."
```

The unit's blip hops and glows while the agent runs and settles when it stops. `↵` on the board opens
it: the agent's stream, its tasks and its PRs. `uplink attach try-uplink` is the same session in your
own terminal. To look around first, `uplink init --sample ~/uplink-sample` makes a workspace full of made-up work.

| Key | Does |
| --- | --- |
| `⌘K` | command palette: every action, every unit |
| `⌘N` | new unit |
| `j` `k` `↵` | move on the board, open a unit |
| `⌘⇧J` | the next unit on you; in focus mode, the next focus unit |
| `⇧F` | focus mode: the board shows only the Focus units |
| `⌘T` | stream ↔ terminal |
| `⌘↵` | start the unit's agent; allow what it asks permission for (`⌘.` denies) |
| `⌘[` `⌘]` | back, forward |
| `⌘⇧.` `⌘⇧,` | wider or narrower text; or drag its edge |
| `d` `t` `x` `p` | defer, add a task, close, add to Focus |

## How it works

- A **workspace** is a folder: `units/<slug>/README.md` per unit, `notes/`, and `.uplink/` for state.
- A unit's tasks say whose turn it is: `` - [ ] `@agent` … ``, `` `@you` ``, or a person's name. The agent writes
  the plan as tasks and ticks them through `uplink task done`; hooks tell Uplink when it is working, asking or
  done. [UNIT.md](UNIT.md) is the file format.
- Sessions run on Uplink's own tmux server (`tmux -L uplink ls`). Quitting the app ends none of them.
- `uplink --help` lists the verbs; agents get the same list in the workspace's `CLAUDE.md`.

More: [architecture](docs/architecture.md) · [the look and themes](docs/ui.md) · [reviews](docs/reviews.md) ·
[Slack](docs/slack.md).

## What it does on its own

| Runs by default | Off until you set it |
| --- | --- |
| **Control**, the workspace's standing agent and a pinned unit, starts with the app and is restarted if it stops (`[plugins] control = false` turns it off) | **PR feedback**: reviews, failing checks and merges on a unit's PRs typed into its agent (`[reviews] feedback = true`). A PR comment is untrusted text the agent will read |
| **Hooks** in each session's settings call `uplink` to update the unit's turn | **Auto review**: picks up PRs by rule and may post reviews (`[reviews.auto]`) |
| **Polling** GitHub through `gh` for the PRs units name | **Git sync**: commits the workspace, and pushes it when it has a remote (`[git] sync`) |
| | **Slack** (`[plugins] slack = true`) and **Remote Control** (`[agent] remote_control = true`) |

Uplink sets no permission mode: each agent asks for permissions as its own settings say. Codex runs with
`sandbox_mode = "workspace-write"`. Uplink stops only sessions on its own tmux socket.

## Configure

`~/.uplink/config.toml` is the base; a workspace's `.uplink/config.toml` overrides it for that workspace. A
mistake in either is reported on stderr and that file is ignored.

```toml
workspace = "~/uplink"                 # the default when a command is not run inside one

[workspaces.work]                      # more workspaces, each with its own environment
root = "~/uplink/work"
env = { GH_CONFIG_DIR = "~/.config/gh-work", CLAUDE_CONFIG_DIR = "~/.claude-work" }

[agent]
kind = "claude"                        # or "codex"
args = []                              # before anything uplink adds
stream = true                          # false: terminal only
remote_control = false                 # true: reach sessions from claude.ai and the Claude app

[github]
org = "acme"                           # bare `api#12` refs are acme/api#12

[reviews]
feedback = false
slack = true                           # DM a card for each draft raised to you

[plugins]                              # each on by default unless noted
control = true
reviews = true
notes = true
slack = false                          # off by default
sync = true                            # needs [git] sync too
todo = true
releases = true

[releases]                             # usually in the workspace's .uplink/config.toml
steps = ["merged", "tagged", "image", "staging", "prod", "ticket"]

[appearance]
theme = "tokyo-night"                  # twelve themes, or your own: docs/ui.md
```

- **Reviews**: hand PRs over from the Reviews page (`N`), from `⌘K` by pasting links, or
  `uplink review <pr>…`. Auto review rules: [docs/reviews.md](docs/reviews.md#the-review-loop).
- **Slack**: a Socket Mode app, five steps: [docs/slack.md](docs/slack.md#set-up).
- **Todos**: `A` on the Todo screen, or `uplink todo add`. Yours wait for you to tick them; an agent's
  (`--tell`) and a command (`--run`) happen at their time while the app is open: [docs/todo.md](docs/todo.md).
- **Release train**: agents put releases there with `uplink release add`; the steps and the hours in which prod is shut
  are yours to set: [docs/releases.md](docs/releases.md).
- **Git sync**: a workspace that is a git repository, with `[git] sync = "15m"` in its `.uplink/config.toml`, commits
  what `.gitignore` lets through on that interval, and rebases and pushes when there is a remote. Put scratch files
  under `.cache/`. Without it, the status bar says so once changes have waited for 3 days.

## Limits

- macOS 14+ on Apple silicon only. The CLI is plain Rust over tmux, but only macOS is built and tested.
- The stream view reads Claude Code transcripts; a Codex unit shows its terminal.
- Release builds are not notarized yet.

## Develop

```sh
cargo run -p uplink-app                # the app
cargo run -p uplink-cli -- ls          # the CLI
cargo fmt --all && cargo clippy --workspace --all-targets --no-deps -- -D warnings && cargo test --workspace
```

[CONTRIBUTING.md](CONTRIBUTING.md) · [SECURITY.md](SECURITY.md) · [THIRD_PARTY.md](THIRD_PARTY.md) ·
[MIT](LICENSE)
