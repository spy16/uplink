# Architecture

Uplink is a board over agent sessions it does not own. Each agent is its CLI's own interactive TUI (Claude Code
or Codex) in tmux; Uplink starts it, reads what it writes, and types into it only at its prompt.

## Principles

1. **Files are truth.** A unit is `units/<slug>/README.md`. Everything under `.uplink/` is a cache or machine
   state that can be rebuilt or thrown away.
2. **Whose turn is derived, never stored.** It comes from the unit's next open task and the agent's state.
3. **The terminal is the terminal.** The stream view renders the agent's transcript beside the session; the
   session itself is untouched, and `uplink attach` is the same session from any terminal.
4. **Sessions outlive the app.** They run on Uplink's own tmux server (`tmux -L uplink`); quitting the app
   ends none of them.
5. **One screen, one question.** The board answers "what needs me"; a unit page answers "where is this".

## Crates

| Crate | Holds |
| --- | --- |
| `crates/md` | the unit file's Markdown model: frontmatter, tasks, PRs, notes; liberal in, canonical out |
| `crates/core` | workspaces, units, the board's lanes, config, sessions, agents, checkouts, GitHub polling, schedules |
| `crates/api` | the host: the one surface the CLI and the app call, and the `Plugin` trait |
| `crates/ui` | the GPUI app: shell, board, unit page, stream view, terminal, palette, appearance tokens |
| `plugins/*` | control, notes, reviews, schedules, slack, sync, todo; each a `Plugin` and, where it has pages, a `UiPlugin` |
| `apps/cli` | `uplink`, the verbs |
| `apps/app` | `Uplink.app`, the window and the background tick |

`core` is synchronous and knows nothing of GPUI. The app and the CLI both go through `api::Host`.

## Workspaces

A workspace is a folder with a `.uplink/` marker, and an environment. Everything Uplink runs for it (agents,
`git`, `gh`, schedule commands) gets that environment, so one workspace can use one Claude account and GitHub
login and another a second, with nothing shared.

- `~/.uplink/config.toml` is the base layer; `<root>/.uplink/config.toml` overrides it for that workspace.
  `workspaces`, `env`, `paths` and `slack` come only from the base layer.
- Sessions are named `uplink-<workspace>~<slug>`, so workspaces never collide on the shared socket.
- A CLI verb acts on `--workspace <name>`, then `UPLINK_WORKSPACE`, then the workspace the current directory
  is in, then the configured default.

## Units and the board

A unit's README has Uplink's frontmatter above its closing `---` and the agent's body below it
([UNIT.md](../UNIT.md)). Tasks are `` - [ ] `@who` what ``; the first open one says whose turn it is.

| Lane | Holds |
| --- | --- |
| On deck | next task `@you`, an agent asking a question or a permission, an agent that stopped with work left |
| Owed | next task on someone else by name |
| Deferred | units put down until a time |
| Pinned | standing units such as `reviews`, shown only when they ask for you |

Control is the pinned unit `control`. Its agent runs in the workspace root with `control.md` as its system
prompt, a change to which starts a new conversation, and its tmux session is `uplink~<ws>~control`.

A unit whose agent is mid-turn stays in the lane it will be in when the turn ends, last in it, with its activity
line.

## Events

Each workspace has one bus (`host.bus(ws)`). File watchers, the GitHub poll and plugins publish on it;
views and plugins subscribe with a filter.

- **GitHub** is built in. One poll per workspace, as that workspace's `gh` login, asks about the PRs units name,
  the PRs under review and what units watch: PRs and issues in one GraphQL call per 15, runs over REST at most
  every 30 s until they finish. The poll runs at most every `[github] poll_secs` (15 s by default) and widens
  so it spends at most a fifth of the hourly GraphQL points; under a fifth left, it waits for the reset.
- **Slack** publishes the messages it routes to a unit as they arrive over Socket Mode. It never polls.
- **Watches** (`uplink watch <slug> pr|issue|run|slack …`) live in `.uplink/watches.state.json`. A merge,
  close or finished run ends them; a closed unit's are not polled.
- News for a unit waits in `.uplink/feedback.state.json` until its agent is at its prompt. A unit's own PRs
  reach it only with `[reviews] feedback`; an explicit watch always does.

## Sessions

- One unit, one tmux session. Claude starts with `--session-id <id>`, then `--resume <id>`; `--settings`
  points at a per-session hook file under `.uplink/sessions/`.
- Hooks call `uplink` to flip the unit's turn: prompt submitted and tool use mean working; a permission request
  or a question means asking; stop means your turn. No hook reports an answered dialog, and a subagent's tool use
  fires them while one is up, so asking also follows the pane: it holds while a dialog is there and ends without one.
- Text is typed into a session as one bracketed paste at its prompt, never mid-turn and never onto a dialog.
- The stream view and the board's activity line read Claude's transcript
  (`<CLAUDE_CONFIG_DIR>/projects/<dir>/<id>.jsonl`), read-only.

## Plugins

A `Plugin` (`crates/api/src/plugin.rs`) can add a tick on each workspace, rows on the board, folders to watch,
long-lived work such as a socket, and skills for the agents. Its `UiPlugin` adds pages, keys and commands.
`[plugins] <id> = false` switches one off.

## The app

GPUI draws everything; the window is one shell with a sidebar of pages, a status bar and a command palette
(`⌘K`). Appearance is tokens (`crates/ui/assets/appearance/`) and themes, set in `[appearance]`, reloaded live.
[ui.md](ui.md) is the user's view of it; [ui-layout.md](ui-layout.md) is the layout spec the code follows.
