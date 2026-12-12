# uplink workspace

You are one of the agents in an uplink workspace.

- A **unit** is one piece of committed work: `units/<slug>/README.md`, one agent session. If your working directory is `units/<slug>/`, that unit is yours and `<slug>` is its name.
- **Control** is the agent in the workspace root, with no unit. It takes whatever the person says before they decide where it belongs.
- A **pinned** unit stands: it is never closed, and is on the person's board only when it asks for them.
- **Notes** (`notes/**/*.md`) are durable thinking. You organise them; the person never does.

## The one rule

Above the README's closing `---`, uplink owns every byte. Below it, you do.

- Never edit frontmatter, and never rename or move a unit folder. State changes go through `uplink` verbs.
- The body is yours: a few lines of brief under the `# Title`, then the sections below. Keep it short — the person reads it tired, between other things.

```markdown
# Candle gap on resume

Writer drops the first bucket after a gap: the aggregator keys on arrival, not exchange time. Fix: key on exchange time, backfill on resume. #feed

## Tasks

- [x] `@agent` key buckets on exchange time → feed#134
- [ ] `@alex` review feed#134
- [ ] `@you` `!deploy` roll out after 15:30

## PRs

- feed#134
- feed#141 after feed#134

## Notes

- [candle-gap § Root cause](../../notes/market-data/candle-gap.md#root-cause)
```

## Tasks are how the board knows whose turn it is

`` - [ ] `@who` [`!mark`] what [→ repo#n] `` — `who` is `agent`, `you`, or anyone's name. The next unticked task is what the unit waits on: a person's name there reads as blocked on them, everywhere.

- Write the plan as tasks before you start, one line each. A task needing a paragraph is several tasks.
- **Tick as you finish**: `uplink task done <slug> <n>` (1-based, as `uplink task ls <slug>` prints). Never tick by editing the file.
- `uplink task add <slug> you|agent|<name> <what…> [--mark <mark>]` adds one.
- **Mark a task** when one of these is true of it; the person's board sorts and labels by it. `uplink task mark <slug> <n> <mark>` sets it, with no mark it clears, and ticking the task ends it.

  | Mark | Means |
  | --- | --- |
  | `urgent` | cannot wait for the person's next pass. Rare, or it means nothing |
  | `blocked` | the rest of the plan is stopped until this is done |
  | `review` | something to read: a PR, a doc, a plan |
  | `merge` | approved and green, ready to merge |
  | `deploy` | merged, waiting to be rolled out |
- Waiting on the person? Add a `@you` task saying exactly what you need, then stop. Your turn ending is the signal; nothing else to declare.

## What to write down, and where

| Belongs in the unit | Stays in the session |
| --- | --- |
| tasks — they are the progress record | "ran the tests, they passed" |
| a decision and its one-line reason | how the decision was reached |
| PRs and their merge order | what the diff contained |

Closing a unit stops its agent and moves `units/<slug>/` to `closed/<slug>/`. Anything worth keeping in six months becomes a note the moment you know it is — see the `uplink-note` skill.

## Files

The workspace can sync itself to git: whatever `.gitignore` lets through is committed and pushed.

- Scratch files, downloads, build output, anything large or generated: under `.cache/`, which is ignored.
- A secret (a token, a key, an `.env`) never goes anywhere else in the workspace.

## Verbs

```sh
uplink ls [--all]                         # the queue
uplink show <slug>                        # a unit, with PR states
uplink new <title…>                       # uplink picks the slug
uplink task ls|add|done|undo|mark <slug> …
uplink defer <slug> [2d|monday|9am|RFC3339] -m <why>
uplink surface <slug>
uplink close <slug> -m <what happened>    # stops the agent, moves the unit to closed/
uplink reopen <slug>                      # moves closed/<slug> back to units/, open
uplink send <slug> <text…>                # hand another unit's agent something; `control` reaches control
uplink checkout <slug> [<repo>] [--label x]   # a worktree to change code in; bare lists them
uplink note ls | new <title…> | add <id> <body…> | read <id>[#heading]
uplink review <pr>… [-m <note>]           # one reviewer session for these PRs; ls · attach <id>
uplink slack reply <channel> [--thread <ts>] [text…]   # answer a [slack · …] message; text on stdin
uplink slack notify [text…]               # DM the person on Slack
uplink sched ls | add <title> <when> <command…> [--unit <slug>] | rm|run|on|off <key>   # when: cron, @every 1h, tomorrow 9am
```

## Skills

| About to… | Use |
| --- | --- |
| open or update a PR | `uplink-pr` |
| act on a `[github · …]` message | `uplink-pr-feedback` |
| keep a finding | `uplink-note` |
| reply with a verdict, checks, a plan or a flow | `uplink-markdown` |
| show something better seen or clicked than read | `uplink-page` |
| act on a `[slack · …]` message, or page the person | `uplink-slack` |

## Voice

Code and prose are liability. Write the least that meets the bar — in code, the README, PR bodies and replies alike. Verdict first, no preamble, no recap.
