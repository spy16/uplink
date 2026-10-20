# Uplink — build plan

For a new repository holding `DESIGN.md` and `UNIT.md`. Phases ship something usable each and never rework the last. Sizes: S a day or two, M a week, L two or more.

Sources, by commit, so provenance is in git:

| From | What | Licence |
| --- | --- | --- |
| the old Tauri app | its markdown and core crates, skills, `CLAUDE.md`, `UNIT.md` | yours |
| `zeronsh/zeron` | reference only: its terminal view, `gh` GraphQL plumbing and PR page | MIT |
| `longbridge/gpui-kit` | `gpui-kit`: GPUI (a pinned snapshot of Zed's), `gpui-base` behaviour, `gpui-component` widgets | Apache-2.0 |

No code is copied from another app; Zeron and Waku are read for reference only, and Uplink's code is written fresh. `THIRD_PARTY.md` lists the pinned dependencies.

---

## 0. Scaffold (S)

```
uplink/
  Cargo.toml                 workspace; edition 2024; gpui pinned to a Zed release
  crates/md/                 uplink-md, moved from the old app
  crates/core/               uplink-core, moved from the old app
  crates/github/             new
  crates/engine/             new, tokio
  crates/ui/                 new, GPUI
  apps/uplink/                the binary
  assets/                    skills, CLAUDE.md
  scripts/                   bundle.sh, smoke.sh
  DESIGN.md UNIT.md THIRD_PARTY.md README.md .gitignore rustfmt.toml
```

- **CI** on `macos-14`: `cargo build`, `cargo test`, `cargo fmt --check`, `cargo clippy -D warnings`. No signing on CI.
- **Bundle**: `scripts/bundle.sh` makes `Uplink.app` with the binary, `Info.plist`, icon, ad-hoc signed for local runs.

**Done when** `cargo test` passes with uplink-md's and uplink-core's tests green under the new names and `Uplink.app` opens an empty GPUI window with the native menu bar.

---

## 1. Spikes (S, in parallel, throwaway)

1. **Claude Code in the terminal view.** A GPUI element over `alacritty_terminal`, in a GPUI split beside a list, running `tmux -L uplink attach -t =x` where `x` is a session running `claude`. Verify: the TUI draws correctly (alternate screen, colours, cursor, mouse off), resizing the split resizes the pane, `⌘K` reaches the app while `j`, arrows and escape reach Claude, scrolling works on the alternate screen and in copy-mode (the old app's `scroll_pane` logic), closing the view leaves the session alive, and **remote mode** on that session works from the phone while the view is attached. Nothing else starts until it passes.
2. **The list.** A list of 500 rows with group headers, re-rendered from a diffed snapshot ten times a second: no flicker, selection kept, `j`/`k`/type-ahead working.
3. **The watchers.** `notify` on two workspaces' `units/` and on their `CLAUDE_CONFIG_DIR/projects/` with the 120 ms and 1 s settles; a write by another process shows in the window inside one settle.

4. **Mirror mode.** Can a native view stand in for the TUI on an interactive session, with Remote Control still on? Start `claude --remote-control` in a tmux session nobody looks at, then build the unit page from three documented seams and one undocumented one:
   - the transcript JSONL, tailed and rendered (undocumented schema; the docs say it changes between releases — measure how much and how late it lags);
   - a `PermissionRequest` hook whose command talks to Uplink over a local socket, shows a native dialog, and returns `{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}`; **verify the TUI's own dialog closes** when the hook decides, and what happens if the phone answers first;
   - a `PreToolUse` hook on `AskUserQuestion` returning `updatedInput.answers` from a native question panel; **verify it works in an interactive session**, since the docs only show it for `-p`;
   - typing into the pty for messages, Esc for interrupt, as the old app does.
   Pass only if all four hold and the view stays within a second of the TUI. Record every dialog the TUI shows that the mirror cannot (plan approval, `/resume`, login, elicitation URLs): those are the escape hatches the terminal must stay one key away for.
5. **Background sessions instead of tmux.** `claude --bg` with `claude agents --json`, `claude attach`, `claude logs`: do they give session survival across app restarts without tmux, does `--remote-control` combine with `--bg`, and does the attach work in the GPUI terminal view? `agents --json` is the documented way to read session state from outside; the socket under `~/.claude/jobs/` is documented as unstable, so nothing may depend on it directly.

**Done when** each has a paragraph in `docs/spikes.md`: what worked, what the shipped code does differently. Spikes 4 and 5 decide options, not the plan: the terminal path in phase 4 ships either way, and a passing spike 4 adds mirror mode as a per-unit toggle in phase 4, with the terminal still one key away.

---

## 1b. Adopt gpui-kit (S)

Replace the Zed git pin with `gpui-kit`, which re-exports a pinned GPUI. Port the terminal element and the spike apps; swap `crates/ui/src/list.rs` for `gpui-kit`'s virtual list if it keeps selection by id and section headers (spike 2's two rules), else keep ours on `gpui-base`.

**Done when** the terminal and list spikes pass again on `gpui-kit`.

---

## 2. Core and CLI (M)

`uplink-core` is most of this; the work is workspaces and the new fields.

1. **Workspaces** — `[workspaces.<name>] root, env`; `Space` grows an `env: BTreeMap`; one place, `core::spawn`, builds every child `Command` with the login shell's environment plus the workspace's `env`, and every call site uses it (tmux, git, gh, schedule commands). `--workspace`, `UPLINK_WORKSPACE`, discovery by walking up, the configured default.
2. `uplink-core` as moved: `Unit`, `Queue`, `keymap`, `schedule`, `checkout`, `note`, `config`, `time`, `when`, `session`, `control`, `transcript`. Add `[reviews] auto`, `[hooks]`, the `run` kinds in `schedule` (`shell`, `say`), `Item` as the board's row type with the unit implementation, and in `transcript` the two new reads: the current question or permission text, and the last assistant message.
3. `uplink` CLI (clap): every verb of the old CLI, plus `migrate`, `items`, `--workspace`. Output ported from its `out.rs`.
4. `uplink migrate`: the old app's state folder → `.uplink/`, skill folders and verbs rewritten, `CLAUDE.md` rewritten only where it is the old template verbatim.

**Done when** `uplink ls` on a migrated copy of your workspace prints what the old CLI's `ls` prints, two configured workspaces with different `CLAUDE_CONFIG_DIR`s start sessions as different accounts, and every `UNIT.md` invariant has a test.

---

## 3. Engine (M)

New crate, tokio. Everything the tick does, for every workspace at once.

1. **Supervisor** — one task per configured workspace: its watcher, its tick, its control kept up, its transcript tails; a `Snapshot` per workspace and one combined for the status item.
2. **Sessions** — `uplink-core`'s `session.rs` behind an async facade: `start`, `send`, `kill`, `alive`, `capture`; hooks written per session pointing at the absolute `uplink` path; the `Agent` config block.
3. **Attention** — `uplink turn` from hooks writes the unit file; the watcher reads it back; the engine attaches the transcript's question text and last message to the unit's item.
4. **The tick** — schedules due, deferrals due (resume the same conversation), control up, PR poll, feedback delivery, provider polls; `uplink sched tick` runs one pass.
5. **Delivery** — `uplink-core`'s outbox: feedback and `say` schedules typed in at the prompt, or the session started with the text as its opening prompt when the events ask for work; never mid-turn, never on a dialog.
6. **Boundary** — `engine` exposes `Request`/`Response` enums and a `watch` of `Snapshot`; `ui` uses only those.

**Done when** `scripts/smoke.sh` on a clean machine starts a unit's agent, sees `working` flip through the hooks, sends text at the prompt, captures the pane, kills it, and resumes the same conversation; and a deferral past its time resumes its agent in the right workspace.

---

## 4. The app (L) — retires the Tauri app

1. **Shell** — window, workspace switcher at the top of the sidebar, sidebar built from `Module::pages()`, rail collapse, toolbar with title and turn chip, hint bar from the keymap, native menu built from the keymap's actions.
2. **Keys** — one resolver over `uplink-core`'s keymap contexts; GPUI key contexts per view (`Board`, `Unit`, `Terminal`, `Side`, `Palette`, `Reviews`, `Schedules`); the terminal view keeps everything but ⌘ chords the keymap names.
3. **Board** — the list from spike 2 with lane headers, rows per `Item`, `j k ↵ d t c x ⌘⇧J`.
4. **Unit page** — the terminal view from spike 1 in the centre, focused on arrival, attached only to a live session, with the start/resume screen when there is none; the strip (progress, next task, PR chips, checkouts, the question when asking); the side pane with the brief (rendered Markdown, PR chips, note links), the session tail, and a shell in the unit's checkout.
5. **Dialogs** — new unit (shows the slug it will pick), defer, close, add task.
6. **Palette** — scoped commands, then global, then units, PRs and workspaces; *Send to control* and *New unit* last; ranking ported from the old app's `rank.ts`.
7. **Notifications and menu bar item** — `UNUserNotificationCenter` through `objc2`, click opens the item and focuses its terminal; the status item with the count across workspaces and the top five.
8. **Resident** — close hides, `⌘Q` quits, login item via `SMAppService`, a first-run sheet that says so.
9. **Workspace switching** — `⌘⇧W` and the palette swap the window's workspace; every workspace's supervisor keeps running underneath.

**Done when** a full day happens in Uplink with the Tauri app closed: hop the queue, work with an agent in its own terminal, answer its dialogs there, defer, add tasks, close a unit, switch workspaces, all from the keyboard, with no visible redraw and no focus glitch.

---

## 5. Reviews (M)

1. `uplink-github` — the `gh` runner in the workspace's environment, one GraphQL query for every PR the units name plus `user-review-requested:@me`, per-PR cursors, the versioned cache, `uplink-core`'s events; review threads and a PR's files.
2. **Feedback** — `uplink-core`'s outbox and `compose()`, delivered through the engine.
3. **Reviewer** — the pinned `reviews` unit, the `uplink-reviewer` and `uplink-review` skills, verdict parsing from its ledger, `review` hand-off, `[reviews] auto`.
4. **Items** — a `pr:` item per waiting PR, lane from the verdict; the unit row's PR chips.
5. **PR page** — header, checks, mergeability, the reviewer's summary, findings as rows with their hunk, `a` approve, `r` request changes, `o` open; both through `gh api` on the pending review.
6. **Reviews page** — every waiting PR with verdict, `/` search, `space` select, `r` hand to the reviewer.
7. **CLI** — `prs`, `review`, `review --approve`.

**Done when** a PR assigned to you is on the board within one poll, the reviewer's verdict moves it to the right lane, and approving it from the PR page submits the pending review and clears it on the next poll.

---

## 6. Schedules (S)

1. The two `run` kinds; `say` through delivery.
2. Failures as `sched:` items until looked at.
3. The Schedules page: next, last, status, output; `space` toggles, `r` runs now.
4. Resident behaviour verified with the window closed and across a logout.
5. **CLI** — `sched add --shell | --say`.

**Done when** the two examples in `DESIGN.md` fire on time with the window closed, a failing one lands on the board, and `uplink sched tick` runs the same pass by hand.

---

## 7. Providers and hooks (S)

1. `uplink-<name> items` on `PATH`, polled on the tick, validated against the item JSON, failures shown once.
2. `[hooks]`: `unit.closed`, `unit.deferred`, `pr.approved`, `pr.needs_you`, `schedule.failed`, `agent.asking`; the event as JSON on stdin; non-zero exit logged.

**Done when** a ten-line script puts a row on the board and a hook posts to a webhook on `unit.closed`.

---

## 8. Later, as the need appears

- **Daemon** — `uplink engine` hosted by a LaunchAgent; the app connects over a local socket. The boundary from phase 3 is the cut.
- **Diff pane** — a hunk view outside the PR page, if wanted.
- **Second window per workspace**, **notes reader**, **Slack module**.

---

## Testing

- `uplink-md` and `uplink-core` keep their tests; every parser bug fixed gets a fixture.
- tmux and git code tests run for real behind an environment variable; `scripts/smoke.sh` is the gate on a new machine.
- The UI is not unit tested. Each phase's **done when** is a script in `docs/checks.md`, run before tagging.

## Risks

| Risk | Mitigation |
| --- | --- |
| The GPUI terminal view does not render Claude's TUI faithfully | spike 1 first, against the real thing, with remote mode on; `alacritty_terminal` is what Zed ships, so a failure would be in the view code, which is small |
| GPUI's pin drifts and breaks the build | depend on `gpui-kit` alone, which pins its GPUI; update it deliberately |
| GPUI key handling fights the keymap inside the terminal | spike 1; the terminal's key context lists only ⌘ chords from the keymap |
| A workspace's `env` leaks or is missed by one spawn path | one `core::spawn`; a test that greps for `Command::new` outside it fails the build |
| `gh` auth or rate limits stall the tick | never on the main path; failures stamp and retry next pass, as the core's do |
| Resident app surprises you | first-run sheet, `⌘Q` quits for real, login item is a toggle |
