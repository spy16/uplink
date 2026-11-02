# Uplink — design

One person, a crew of agents, and a board of what needs you. A native macOS app in Rust on GPUI, with the agent's own terminal at the centre.

Decisions below are taken, not proposed — veto anything you disagree with. `UNIT.md` describes the unit file byte for byte.

---

## The name

| | |
| --- | --- |
| App | `Uplink.app` |
| CLI | `uplink` |
| Workspace marker | `.uplink/` |
| Vocabulary | unchanged: workspace, unit, task, note, control, schedule, checkout |

---

## What the references settle

| | Blume | Zeron | Waku |
| --- | --- | --- | --- |
| What it is | deliveries with evidence, one approval | control plane for coding agents, multi-device | one native app for local agent CLIs |
| Stack | undisclosed, closed | Rust + GPUI, MIT | Rust + GPUI, GPL-3 |
| Agent model | plugin inside the harness | headless subprocess, transcript rendered by the app | same |
| PR review | per-delivery approval | PR board and detail over `gh api graphql` | none |
| Schedules | — | none | none |

**Taken from Blume:** the look. Calm, few controls, one decision per screen.

**Taken from Zeron, as reference:** how it puts `alacritty_terminal` in GPUI, how it reads PRs, review threads, checks and mergeability through `gh api graphql`, No code is copied from it or any other app; Uplink's own code is written fresh, and libraries (`gpui-kit`, `alacritty_terminal`) are dependencies.

**Taken from Waku, as shape:** the desktop as a client of an engine that could run as a daemon, deferred.

**Not taken, from either:** the headless agent model. Both apps drive the CLI as a subprocess over a JSON protocol and draw the transcript themselves. Uplink does not. The agent is Claude Code's own TUI, in tmux, in a terminal view. That keeps every Claude Code feature as it ships, including **remote mode**, which a headless run would lose. The transcript is read to *enhance* the UI (the activity line, the text of a question the agent is asking, a unit's last message), never to replace the terminal as the place you talk to it.

**Not done:** forking either app whole. Fork at the crate, not the app.

---

## The stack

| Decision | Choice | Why |
| --- | --- | --- |
| Language | Rust, edition 2024 | `uplink-md` and `uplink-core` are Rust and tested; one language, no FFI, no webview |
| UI | GPUI through `gpui-kit` (Longbridge, Apache-2.0), which pins a crates.io snapshot of Zed's GPUI; behaviour from its `gpui-base`, styled pieces from its `gpui-component` where they fit; Uplink's own look (glass over the backdrop) in `crates/ui` | GPU-drawn, one frame per change, native menu bar and window; the reference apps prove the feel |
| Terminal | Uplink's own GPUI element over `alacritty_terminal`, running `tmux attach` | the centre of the app; a GPUI view like any other, so no overlay and no focus hand-off |
| Agents | Claude Code's TUI in tmux, `uplink-core`'s `session.rs` and hooks | sessions outlive the app; `uplink attach` from any terminal is the same session; remote mode works |
| State | files are truth; one `Workspace` actor per workspace owns writes | the core's rule |
| GitHub | `gh` for auth, GraphQL through `gh api graphql` | agents post as that account; one credential per workspace |
| Process | one resident app, engine in-process behind an RPC-shaped boundary | a daemon is a later split, not a rewrite |
| Platform | macOS, Apple silicon | the one machine this runs on |

This replaces the Swift plan because the core does not have to be ported and the terminal does not have to cross a language boundary. The cost is controls drawn by GPUI rather than AppKit; Zeron and Waku show that is faster, not slower.

### Crates

```
uplink/
  crates/
    md/           uplink-md: the unit's markdown model
    core/         uplink-core: workspaces, units, board, config, keymap, schedules, sessions, checkouts, notes
    github/       gh runner, PR listing, threads, checks, cursors
    engine/       tokio: the tick, watchers, transcript readers, delivery, per-workspace supervision
    ui/           the GPUI app: shell, board, unit, reviews, schedules, palette, terminal view
  apps/uplink/     one binary: `uplink` opens the window, `uplink <verb>` is the CLI
  assets/         skills, CLAUDE.md
```

`core` is sync and knows no GPUI. `engine` is tokio. `ui` talks to `engine` through typed requests and a broadcast of snapshots — the boundary a daemon split would cut along.

---

## Principles, carried over

1. **The system decides; you never file, name, or organise.**
2. **Files are truth.** Every index is a rebuildable cache under `.uplink/`.
3. **Whose turn is derived, never stored.**
4. **Written from outside the app → the unit file. Written by the app for itself → `.uplink/`.**
5. **A unit records only what must outlive the session.** The transcript is the log.
6. **The terminal is the terminal.** Uplink puts things beside it, reads what it writes, and types into it only at its prompt. It never stands between you and the agent.
7. **Fewer features.** Each screen answers one question.

---

## The model

### Workspaces

A workspace is a root and an environment. Everything Uplink spawns for it — agent sessions, control, schedule commands, `git`, `gh` — runs with that environment, so one workspace can be your own Claude account and GitHub login and another your employer's, with nothing shared.

```toml
# ~/.uplink/config.toml — machine-local, never committed
workspace = "work"                        # the one `uplink` acts on when not standing inside one

[workspaces.work]
root = "~/uplink/work"
env = { CLAUDE_CONFIG_DIR = "~/.claude-work", GH_CONFIG_DIR = "~/.config/gh-work", AWS_PROFILE = "work" }

[workspaces.home]
root = "~/uplink/home"
env = { CLAUDE_CONFIG_DIR = "~/.claude-home" }
```

| Rule | |
| --- | --- |
| `env` is applied to every child process of that workspace, on top of the login shell's environment | the one place isolation is enforced; nothing else reads it |
| tmux sessions are `uplink-<ws>~<slug>` and `uplink~<ws>~control` on one private socket `-L uplink` | no two workspaces can collide and `tmux -L uplink ls` is readable |
| Claude's transcripts are read from that workspace's `CLAUDE_CONFIG_DIR` | the activity line is per workspace |
| the tick, control and the watchers run for **every** configured workspace while the app is up | a deferral in `home` comes back while you are looking at `work` |
| a window shows one workspace; `⌘⇧W` switches, the palette lists them, the status item counts across all | one board at a time, all boards awake |
| `.uplink/config.toml` inside a root is the committed layer; `workspaces`, `env` and `paths` can only come from the base layer | a tracked file is a bad place to learn someone committed an account |

Which workspace a CLI verb acts on: `--workspace <name>` → `UPLINK_WORKSPACE` → walking up from the current directory → the configured default.

### The board

The home screen. Everything that can want you is one `Item`, in five lanes:

| Lane | Holds | Ordered by |
| --- | --- | --- |
| **Your turn** | a unit whose next task is `@you`, or `@agent` with no live session · an agent on a question or a permission dialog · a PR the reviewer handed back · a schedule that failed | longest-ignored first |
| **Working** | units whose agent is mid-turn, with its activity line · PRs the reviewer is on | last-seen |
| **Owed** | units whose next task is a person's name | last-seen |
| **Deferred** | units put down, by return date | `until` |
| **Pinned** | `control` and standing units idle at their prompt | fixed |

```rust
pub trait Item: Send + Sync {
    fn id(&self) -> ItemId;                       // unit:candle-gap · pr:acme/feed#141 · sched:standup
    fn lane(&self) -> Lane;
    fn title(&self) -> &str;
    fn context(&self) -> &str;                    // slug · activity · "3 new comments by alex"
    fn who(&self) -> Option<&Actor>;
    fn progress(&self) -> Option<(u32, u32)>;
    fn since(&self) -> Option<Timestamp>;
    fn open(&self) -> Route;                      // ↵
    fn commands(&self, ws: &Workspace) -> Vec<Command>;
}
```

`⌘⇧J` opens the top of *Your turn*, whichever module owns it.

### Units — unchanged

`units/<slug>/README.md`, frontmatter Uplink's, body the agent's, tasks as `` - [ ] `@who` what [→ repo#n] ``, states `open · deferred · closed`, turn derived in `UNIT.md`'s order. `uplink-core`'s `Unit`, `Queue`, `Workspace` as they are.

### Sessions — the agent's own terminal

As `uplink-core` does it:

- **One unit, one tmux session**, named from the workspace and slug, started with `claude --session-id <id>` the first time and `--resume <id>` after, `--settings` pointing at a hook file, `--add-dir` at the unit's checkouts, `--remote-control` named after the session, in the workspace's environment. `/clear` and `/resume` move the agent to a new conversation; its SessionStart hook writes that id to `session:`, so a restart resumes the conversation it was on. Control keeps its id the same way, in `control.state.json`.
- **Hooks keep the file honest.** `UserPromptSubmit`, `PreToolUse`, `PostToolUse` → `uplink turn <slug> agent`; `PermissionRequest` and the permission and question notifications → `asking`; `Stop`, idle → `you`. The file changes, the watcher fires, the board flips. `working: true` counts only while the session is live.
- **Typing into it happens only at its prompt**: PR feedback, a `say` schedule, `uplink send`, a palette message — one bracketed paste, Enter after, never mid-turn and never onto a dialog.
- **Attach from anywhere.** `uplink attach <slug>` is the same session the app shows. Remote mode is Claude's own and works because the process is Claude's own.

**What the transcript adds, read-only.** Claude writes every session to `<CLAUDE_CONFIG_DIR>/projects/<dir>/<id>.jsonl`. Uplink tails it for:

| Shown | From |
| --- | --- |
| the activity line on the board — `Bash · cargo test`, `Thinking…` | the last assistant entry |
| the question or permission the agent is waiting on, as text in the unit strip and in the notification | the `AskUserQuestion` or tool-use entry current when `asking` flipped |
| the agent's last message, in the unit strip when it is your turn | the last assistant text |
| *Session* in the unit page's side pane: the last few exchanges as rendered Markdown, for catching up without scrolling the pane | the tail |

None of it is interactive. Answering, steering, stopping — all of it is keys in the terminal, which focus jumps to when you open the unit.

**Mirror mode, if its spike passes.** A unit can show a native view instead of the TUI while the session stays an interactive `claude --remote-control` process in a hidden pty: the transcript rendered from Claude's own log, permission prompts answered in a native dialog through a `PermissionRequest` hook, questions through a `PreToolUse` hook on `AskUserQuestion`, messages typed into the pty. Remote mode keeps working because the process is unchanged. The terminal stays one key away for every dialog the mirror cannot draw. It is a per-unit toggle, off until the spike proves the hook decisions close the TUI's dialogs and the transcript keeps up. Headless `-p` or the Agent SDK is not an option for this: Remote Control is documented only for interactive sessions, and third-party products may not use claude.ai login at all.

**The agent is configuration.** `[agent] command = "claude"` with its flags, as `uplink-core`'s `Agent`; a second CLI is a config block, and a unit can name one in its frontmatter when created.

**Control** is the same kind of session in the workspace root, with `control.md` as its instructions, always up.

### Reviews — the PR loop

**PRs that want you.** One GraphQL call per poll lists every PR waiting on your review. Each is a `pr:` item. The reviewer — the pinned `reviews` unit, following the `uplink-reviewer` skill in its own terminal — pre-reviews what you hand it (or everything, with `[reviews] auto = true`), leaves a **pending** review only you can see, and writes a verdict in its ledger.

| Verdict | Lane | ↵ opens |
| --- | --- | --- |
| `reviewing` | Working | the reviewer's terminal |
| `approved — <why>` | gone; it approved under its skill's bar | — |
| `needs you — <the one thing>` | Your turn | the PR page |
| `skipped — <why>` | hidden; the Reviews page shows it | — |

**The PR page** shows: title, author, checks, mergeability, the reviewer's summary, its findings as rows walked with `j`/`k`, the hunk each points at. `a` submits the pending review as an approval, `r` as changes requested, `o` opens it on GitHub to edit first.

**PRs your units own.** Every PR under a unit's `## PRs` is watched; a review, comment, failing check, approval or merge becomes one message typed into the unit's session at its next prompt — `uplink-core`'s outbox and `compose()`, unchanged.

### Schedules — AI or shell, one entry

`.uplink/schedules.toml`, committed. Cron, `@every`, `@ts`, local time, catch-up at most once, one-shots stamp `fired_at` — `uplink-core`'s `schedule.rs`. The command gets a kind, and there are two:

```toml
[[schedule]]
title = "Morning sweep"
when = "45 8 * * 1-5"
run = { say = "control", text = "Triage overnight PR feedback and tell me what needs me." }

[[schedule]]
title = "Sync workspace"
when = "@every 30m"
run = { shell = "uplink sync" }
```

| `run` | Does |
| --- | --- |
| `shell` | `/bin/sh -c` in the workspace's environment, output captured, `UPLINK_SCHEDULED_AT` set |
| `say` | types `text` into a unit's session or control at its prompt, starting it if it is down |

No headless kind. An AI job is a message to a session you can open and watch. A failed `shell` run is a *Your turn* item until looked at. The app is resident — close hides, the menu bar item stays, login item by default — so timers fire whenever you are logged in; `uplink sched tick` runs one pass by hand.

## What is cut

| Cut | Why |
| --- | --- |
| Headless agent runs, a composer, a rendered transcript as the primary surface | the terminal is the primary surface; the transcript is read, not driven |
| Notes page | notes stay files the agents keep; the palette opens one in your editor |
| Slack | a module for later; nothing in core knows it |
| Multi-device, sync, accounts | one machine; workspaces are the isolation |
| Voice, browser, file tree, image preview | other products |
| Diff pane | v1 shows changed files per checkout; hunks exist only on the PR page |
| Themes | system light and dark |

---

## Plugins

**Modules** — compiled in, the real seam. Units, Reviews, Schedules and Control are four modules in one array; the sidebar, board, palette and CLI are built from what the array returns and name none of them.

```rust
pub trait Module: Send + Sync {
    fn id(&self) -> &'static str;
    async fn start(&self, ctx: ModuleContext);              // watchers, pollers, the tick's share
    async fn items(&self, ws: &Workspace) -> Vec<Box<dyn Item>>;
    fn commands(&self, scope: Scope, ws: &Workspace) -> Vec<Command>;
    fn pages(&self) -> Vec<Page>;
    async fn handle(&self, event: Event);                    // UnitChanged · Turn · Pr · ScheduleFired · Activity
    fn cli(&self) -> Vec<clap::Command>;
}
```

**Agents** — `[agent]` config blocks, as `uplink-core`'s `Agent`: command, flags for settings, resume, session id, added directories and Remote Control. A CLI that lacks a flag loses the feature that needs it, and is still a terminal.

**Providers** — any executable. `uplink-<name> items` on `PATH` prints JSON items polled on the tick; `[hooks]` in config runs a command on an event with the event as JSON on stdin.

---

## The app

```
┌──────────┬─────────────────────────────────────────────┬────────────────┐
│ work ▾   │ Candle gap on resume            ● asking    │ Brief          │
│ ⌘1 Board │ 5/6 · next @agent backfill · feed#141 ✓      │ # Candle gap…  │
│ ⌘2 Revs  │ ? Allow Bash: cargo test --workspace        │ ## Tasks       │
│ ⌘3 Sched ├─────────────────────────────────────────────┤ - [x] @agent … │
│          │                                             │ - [ ] @agent … │
│ Pinned   │   the agent's tmux pane, as it is           ├────────────────┤
│  control │   (Claude Code's own TUI)                   │ Session        │
│  reviews │                                             │ > ran tests…   │
│          │                                             │ Shell  $ _     │
├──────────┴─────────────────────────────────────────────┴────────────────┤
│ ⌘] side pane · d defer · t task · ⌘⇧J next on you · ⌘/ keys              │
└─────────────────────────────────────────────────────────────────────────┘
```

- **Four screens.** Board, Unit, Reviews with the PR page, Schedules. Settings is a sheet.
- **Unit page.** The agent's terminal fills the centre and has focus on arrival. The side pane (`⌘]` toggles, `⌘⇧]` cycles its tabs) holds the brief, the session tail, and a shell in the unit's checkout. The strip above shows progress, the next task, PR chips, checkouts and, when the agent is asking, the question itself.
- **Keys in the terminal.** Everything goes to the pty except ⌘ chords the keymap names, which the terminal view hands to the same resolver as every other view. No token, no second table.
- **Lists** are a `gpui-kit` virtual list styled in `crates/ui`: `j`/`k`/`g`/`G`, type-ahead, a header per lane, selection kept by id as rows change.
- **Menu bar item** with the *Your turn* count across workspaces and the top five. Notifications for a turn ending, a question or permission (with its text), a deferral back, a verdict, a failed schedule; clicking opens the item and focuses the terminal.
- **Palette** (`⌘K`): the open screen's commands first, then global, then units, PRs and workspaces; *Send to control* (`⌘↵`) and *New unit* with what you typed, always last.
- **Keys** are `uplink-core`'s keymap — actions, contexts, chord spelling, `[keys]` layering — loaded from core and installed as the native menu too. Defaults: `⌘K` palette · `⌘N` new unit · `⌘0` control · `⌘1`–`⌘3` screens · `⌘⇧W` workspace · `⌘⇧J` next on you · `⌘]` side pane · `j k ↵ d t c x` move, open, defer, task, close, tick · `a r o` on a PR · `space r /` on lists · `⌘/` every key here.
- **Speed.** Cold start reads config and scans every workspace's `units/`, then draws; GitHub is never on the start path. Every write goes through a `Workspace` actor; the UI renders a `Snapshot` published after each write and each watch settle (120 ms); transcript tails on a 1 s settle.

---

## The CLI

The old app's CLI README applies with the binary named `uplink`, plus `--workspace <name>` on every verb and:

```sh
uplink migrate <root>                 # an old app's workspace becomes an Uplink one
uplink items                          # the board as JSON — what a provider prints too
uplink review <pr>… [--approve]       # hand to the reviewer; --approve submits a pending review as yours
uplink sched add <title> <when> --shell <cmd> | --say <unit> <text>
uplink attach <slug> | control        # the same tmux session the app shows
```

One binary; `uplink` with no verb opens the window. Hooks are written pointing at its absolute path.

**Migration:** `uplink migrate` renames the old app's state folder to `.uplink/`, rewrites its skills and verbs, and touches no unit file. A running session finishes on the old app; the next start is Uplink's.

---

## Open

- Whether the brief is editable in the app. Default **no**.
- Whether the engine moves into a daemon. Default **not until a timer has to fire with nobody logged in**; the boundary is drawn so it can.
- Whether a second window may show a second workspace. Default **yes once one window is not enough**; nothing in the model prevents it.

---
