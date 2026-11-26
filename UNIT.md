# The unit model

A unit is one piece of committed work. It is **one folder, one file, one agent session**.

```
units/candle-gap-on-resume/README.md
```

That file is the unit. There is no sidecar, no index, no database. It is committed to git and readable on GitHub.

---

## The one rule

> **Above the closing `---`, uplink owns every byte. Below it, the agent does.**

Ownership is positional, not a convention someone has to remember:

| Region | Owner | Written by |
| --- | --- | --- |
| Frontmatter | uplink | `uplink` verbs only — never an agent, never by hand |
| Body prose | the agent | freely, in whatever shape the work needs |
| Body task lines (`` - [ ] `@who` … ``) | shared | the agent writes them; `uplink task done` ticks them |

uplink regenerates frontmatter wholesale on every write. It **never** re-serialises the body — it splices single lines — so an agent's paragraphs survive byte-for-byte through any number of ticks.

---

## The file

```markdown
---
state: open
opened: 2026-09-14T03:42:00Z
session: 361f99bc-4fa3-4a34-b448-0ac8651c50ca
working: true
---

# Candle gap on resume

Candle writer drops the first bucket after a gap because the aggregator keys on
packet arrival, not exchange time. Fix: key on exchange timestamp, backfill the
gap bucket on resume. Hot path — feed only, no wire change. #feed #market-data

## Tasks

- [x] `@agent` write the candle aggregation → feed#134
- [x] `@you` merge feed#134
- [ ] `@agent` backfill the gap bucket on resume → feed#141
- [ ] `@alex` review feed#141
- [ ] `@you` set the retention config in AWS

## PRs

- feed#134
- feed#141 after feed#134

## Notes

- [candle-gap § Root cause](../../notes/market-data/candle-gap.md#root-cause)
```

**Frontmatter is machine state only**: whether the unit is open, when it was opened, which conversation is its agent's, and whether a turn is in flight. Everything a person or an agent writes — the brief, the plan, the PRs, the tags, the notes — is in the body, where GitHub renders it.

---

## Fields

### `slug`

The unit's identity. **It is the folder name**, so the filesystem enforces uniqueness for free.

| | |
| --- | --- |
| Charset | `[a-z0-9-]` only |
| Derived from | the title: lowercase, non-alphanumerics → `-`, runs collapsed, ends trimmed |
| Length | truncated to 40 characters, at a word boundary where one is near |
| Collision | append `-2`, `-3`, … |
| Chosen by | uplink. **Never** the user, never an agent |
| Mutable | no. A slug is fixed for the unit's life |

Immutable because things outside the file are named after it — the tmux session (`uplink-<slug>`), the branch, any link anyone pasted. A rename would orphan all of them, and the gain is cosmetic.

The slug is the folder name and nothing else — it is not repeated in the file.

### `state`

`open` · `deferred` · `closed`. Three, and no more.

```
      uplink new
         │
         ▼
   ┌──────────┐  defer ──────►  ┌────────────┐
   │   open   │                 │  deferred  │
   └──────────┘  ◄──── surface  └────────────┘
         │                             │
         │  close                close │
         ▼                             │
   ┌──────────┐  ◄────────────────────-┘
   │  closed  │   terminal
   └──────────┘
```

| State | Means | Data that hangs off it |
| --- | --- | --- |
| `open` | in play; appears in the queue | — |
| `deferred` | *you* chose not to do this now | `until`, `because`, `defers`, `deferred_ms` |
| `closed` | done with, working files deleted | `conclusion` |

**Why exactly three.** Everything people usually add as a state is either data on one of these or derived:

- *blocked* → derived from the next step's actor being a person. Never set.
- *in progress* → derived from `working` + a live session. Never set.
- *done* vs *abandoned* → both are `closed`; the `conclusion` says which.

**`closed` is terminal.** Reopening is a new unit; closing deleted the working files, so there is nothing to resume. A revert or a follow-up links back to the closed one from its body.

**Deferral is the only state you set by hand**, because it is the only one that means something nobody else can know: *I chose not to do this now.* `because` is required — a deferral with no reason is the thing you will not understand in a week. `until` absent means indefinite.

**A deferred unit has no running agent.** Deferring stops its session; the conversation's id stays in `session`. When the deferral ends — its `until` passes or you surface it — the unit is back on the board and on you, its agent still stopped. Starting the agent, or talking to it, resumes that same conversation; doing either while the unit is deferred also ends the deferral. A unit past its `until` is on the board the moment it is due; the tick only tidies the file.

**`pinned: true` makes a unit standing** — never closed, and in the queue only when it asks for you: a `@you` task next, or its agent on a dialog. The rest of the time it is listed apart, under *Pinned*. uplink sets it on the units it makes to stand, like `reviews`; nothing else does.

`defers` and `deferred_ms` accumulate across deferrals and are never reset. They are the model's only commentary on your own behaviour: a unit at `defers: 5 · 14d` is telling you to close it rather than push it again.

### `opened`

RFC3339, written once by `uplink new` and never touched again.

The only fact about a unit that nothing else can reconstruct. A file's birth time does not survive a clone, and git only knows when the unit was *committed*, which is not when it was started. Age is the one thing the queue cannot derive from the body, so it is stored.

Units created before this field existed simply have no `opened`; everything that reads it treats absence as unknown and shows nothing.

### `working`

`true` while an agent turn is in flight. The **only** live-ness signal in the system.

| Event | Written by |
| --- | --- |
| Turn starts, or a tool runs | `UserPromptSubmit` · `PreToolUse` · `PostToolUse` → `uplink turn <slug> agent` |
| A dialog waits for an answer | `PermissionRequest` · `Notification` (permission, question) → `uplink turn <slug> asking` |
| Turn ends | `Stop` · `StopFailure` · `Notification` (idle) → `uplink turn <slug> you` |

`asking: true` sits beside it while a dialog is up, and `starting: true` from a session's spawn until its first hook (`SessionStart`) — its prompt may not be drawn yet. The board reads it as yours, like any turn's end; what it adds is that nothing is typed into the session — Enter on a permission prompt would answer it. A phase the file already holds is not written again, so a tool call costs a hook, not a reload.

**Why it lives in the file and not in `.uplink/`.** This was got wrong once and reverted. Runtime state is gitignored, and the app's filesystem watcher doesn't watch it — so the UI learned about a turn starting up to 3 seconds late, via a poll, with a read-modify-write race that could drop the flag entirely. Writing `README.md` makes the watcher fire and the UI flip at once.

The general rule that falls out:

> **Written from outside the app (a hook, the CLI) → the unit file. Written by the app for itself → `.uplink/`.**

**`working: true` is never trusted alone.** A crashed session leaves it stuck true forever. It counts only when a live session with that id actually exists; otherwise the unit reads as yours. A crash can never wedge a unit.

### `session`

The id of the unit's one agent conversation. **One unit, one session** — not a list.

uplink picks it: the first start names the conversation with `--session-id`, and every later start `--resume`s it, so a session stopped and started again — by hand or by a deferral — carries on rather than beginning again. The transcript is where "what happened" lives, so the unit never narrates it; the board reads its tail to show what the agent is doing.

### Tags — in the body

`#word` anywhere in the prose. The only grouping mechanism — there is no folder tree, no project, no parent. A tag inside a code span or a link target is not one, and an all-digit run is a ref.

### PRs — in the body

```markdown
## PRs

- feed#134
- feed#141 after feed#134
```

A PR is a link, `owner/repo#n`, or a bare `repo#n` under `[github] org`. `after` is merge order — real knowledge that exists nowhere else, since git cannot tell you the consumer PR must land after the contract PR. Its **state is GitHub's**: fetched through `gh`, cached in `.uplink/prs.state.json`, and never written into the file. What happens on it after that — reviews, comments, failing checks, a merge — is delivered to the unit's agent (see the README's *Reviews*).

### What is *not* a field

Each of these was considered and cut. They are listed so they don't get re-added by reflex:

| Not a field | Why |
| --- | --- |
| `priority` | every priority field decays into everything being high. What cannot wait is a mark on one step, and it ends when the step is ticked (see below) |
| `assignee` | the next open step already names who acts. A unit-level owner would contradict it half the time |
| `parent` / arcs | nesting is structure you have to maintain. Units that belong together share a label or point at the same note |
| `source` | where a unit came from is a sentence in the body, not a taxonomy |
| `checkouts` | git already knows. `git worktree list` is the truth; storing it creates a second one that drifts |
| `notes: [...]` | the body's `## Notes` links are the single source of truth. Duplicating them as ids in frontmatter means two copies that drift |
| `blocked` | derived from the next step's actor (see below) |
| `labels`, `prs`, `kind` in frontmatter | all body content or unused — tags and PRs live where they are written |
| per-step timestamps | a checkbox cannot carry a date without smuggling an HTML comment, and nothing in the queue uses them. git has when anything moved |
| a journal / log section | the session transcript already has it. Writing it twice costs tokens on every future read |

---

## Steps

The plan is a list of steps in the body, each with an actor. This is the core of the model and the thing the queue reads.

```
- [ ] `@<who>` [`!<mark>`] <what> [→ <repo>#<number>]
```

| Part | Rule |
| --- | --- |
| `[ ]` / `[x]` | unticked / ticked |
| `<who>` | `you`, `agent`, or **any name** — as a code span. Looser spellings (`@name`, `**name**`, `name:`) are read and rewritten this way |
| `!<mark>` | optional, as a code span: `urgent`, `blocked`, `review`, `merge` or `deploy`. Set with `uplink task mark`; any other word is part of `<what>` |
| `<what>` | one line. A step needing a paragraph is several steps |
| `→ <repo>#<n>` | optional; the PR this step is about |

Anything not matching this grammar is prose, and uplink leaves it alone.

**Who ticks.** The agent, as it works, via `uplink task done <slug> <n>`. The list is read-only in the UI — you never tick anything, because being asked to maintain a checklist is the chore this tool exists to remove. Ticking a step you did yourself is `uplink task done` too, usually said to the agent rather than typed.

**The third actor is the point.** `you` and `agent` are obvious; a **person's name** is what makes blocking work without a blocked state, a park, or a reason-note:

- You never write "waiting on Alex" anywhere.
- You write the step `` - [ ] `@alex` review feed#141 ``.
- Until it is ticked, the unit reads as owed-by-Alex everywhere it appears, with his name and the step visible without opening anything.

Names are free text, autocompleted from names already used. There is no roster to curate, because curating one is exactly the upkeep being avoided.

---

## Turn — derived, never stored

Who needs to act. Computed on read, in this order; the first match wins:

| # | Condition | Turn | Reads as |
| --- | --- | --- | --- |
| 1 | `state = closed` | `Done` | — |
| 2 | `state = deferred`, `until` not yet passed | `Clock` | back on <date>, or indefinitely |
| 3 | `working = true` **and** session alive | `Agent` | an agent is on it — needs nothing from you |
| 4 | no open steps | `You` | close it, or say what is next |
| 5 | next open step is `agent` | `You` | nobody is actually running — dispatch it |
| 6 | next open step is `you` | `You` | on you, now |
| 7 | next open step is a person | `Waiting(name)` | **owed by <name>**, with the step |

Rules 3 and 5 together are why a crashed session cannot wedge a unit: the claim only counts while something is behind it.

The queue is these turns, grouped, each group ordered by **how long you have ignored it** — the last time you looked, not when it was created. That ordering lives in `.uplink/`, because it is per-machine and it churns every time you hop.

What is on you has two groups ahead of that order. First, what cannot wait: an agent on a dialog, then a next step marked `urgent`, then one marked `blocked`. Second, what you have not opened since it became yours. Both list the longest-waiting first. The mark is on the step because the step is the thing to do: a list of steps across units reads the same mark, and nothing is left to clear when the step is done. `queue::order` is the one place this is decided.

---

## Invariants core enforces

- A slug matches `^[a-z0-9][a-z0-9-]{0,39}$` and equals its folder name.
- Frontmatter is regenerated wholesale on write; body prose is never re-serialised.
- Every write re-reads first, so an agent's `uplink done` and the app's edit cannot clobber each other.
- `because` is present whenever `state = deferred`.
- `until` and `because` are absent unless deferred; `defers` and `deferred_ms` persist.
- `conclusion` is present whenever `state = closed`.
- A step line that does not match the grammar is left untouched.
- `working`, `asking` and `starting` are only ever written by `uplink turn` — and `starting` by a spawn.
