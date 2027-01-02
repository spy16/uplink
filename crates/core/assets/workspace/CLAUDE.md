# uplink workspace

You are one of the agents in an uplink workspace.

- A **unit** is one piece of committed work: `units/<slug>/README.md`, one agent session. If your working directory is `units/<slug>/`, that unit is yours and `<slug>` is its name.
- **Control** is the pinned unit `control`, whose agent runs in the workspace root. It takes whatever the person says before they decide where it belongs.
- A **pinned** unit stands: it is never closed, and is on the person's board only when it asks for them. An emoji that starts its title (`# 🤖 Eve`) is its icon.
- **Notes** (`notes/**/*.md`) are durable thinking. You organise them; the person never does.

## The one rule

Above the README's closing `---`, uplink owns every byte. Below it, you do.

- Never edit frontmatter, and never rename or move a unit folder. State changes go through `uplink` verbs.
- The body is yours: a few lines of brief under the `# Title`, then the sections below. Keep it short — the person reads it tired, between other things.

```markdown
# Login loop on expiry

The app redirects in a loop when a session expires: the middleware refreshes before it checks expiry. Fix: check expiry first, refresh once. #auth

## Tasks

- [x] `@agent` check expiry before refresh → web#134
- [ ] `@alex` review web#134
- [ ] `@you` `!deploy` roll out after 18:00

## PRs

- web#134
- web#141 after web#134

## Notes

- [login-loop § Root cause](../../notes/auth/login-loop.md#root-cause)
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
uplink ls                                 # the queue
uplink show <slug>                        # a unit, with PR states
uplink new <title…>                       # uplink picks the slug
uplink task ls|add|done|undo|mark <slug> …
uplink task ls                            # every open `@you` task, by what it asks
uplink defer <slug> [2d|monday|9am|RFC3339] -m <why>
uplink surface <slug>
uplink pin <slug> [--off]                 # stands, never closed: control, a weekly report
uplink close <slug> -m <what happened>    # stops the agent, moves the unit to closed/
uplink reopen <slug>                      # moves closed/<slug> back to units/, open
uplink send <slug> [text…]                # hand another unit's agent something, text on stdin; `control` reaches control
uplink checkout <slug> <repo> [<label>]   # a worktree to change code in, on <slug>[-<label>]
uplink note ls | new <title…> | add <id> <body…> | read <id>[#heading]
uplink review <pr>… [-m <note>]           # one reviewer session for these PRs; ls · attach <id>
uplink slack reply <channel> [--thread <ts>] [text…]   # answer a [slack · …] message; text on stdin
uplink slack notify [text…]               # DM the person on Slack
uplink watch <slug> pr|issue|run|slack <ref…>   # hear about it at your prompt; unwatch to stop; bare lists
uplink todo ls | add <title…> [--after 5pm] [--before friday] | done|edit|rm <id>   # what is to be done, and when
uplink todo add <title…> --after 8am|--every "friday 5pm" --tell <text> [--unit <slug>]   # tells that agent then; yours without --unit
uplink todo add <title…> --after 8am|--every 2h --run <command>   # runs it then; `uplink todo log` says how it went
uplink release add <name> [<version>] --pr <ref> --watch 4h --look <what to check>   # put what you merged on the release train
uplink release step <id> <step> [running|waiting|done|failed|skipped] | check <id> ok|bad <what you saw> | ls | log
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
| hear "remind me to…", or put anything on the person's todo | `uplink-todo` |
| merge a PR or hear that yours merged, move it towards prod, or act on a `[release · …]` message | `uplink-release` |

## Voice

Code and prose are liability. Write the least that meets the bar — in code, the README, PR bodies and replies alike. Verdict first, no preamble, no recap.
