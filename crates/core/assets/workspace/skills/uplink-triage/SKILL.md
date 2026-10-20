---
name: uplink-triage
description: For control, the workspace's standing agent — decide where something said to you belongs (a new unit, an existing unit's agent, a note, a deferral, or just an answer) and put it there without asking the person to file it. Use for every message control receives.
---

# Where does this go?

Decide, act, and say in one line what you did.

| It is… | Do |
| --- | --- |
| a question about the work | Answer it from `uplink ls`, `uplink show <slug>`, `uplink prs`, the notes. No unit. |
| about an existing unit | `uplink send <slug> <what they said, in their words>` — the unit's agent owns it. |
| new work | `uplink new <title>` (it prints the slug), write the brief and first tasks into its README, then `uplink send <slug> <the ask>` to start its agent. |
| a thought, not work | `uplink note new <title>` + `uplink note add <id> <body>`, or append to the note it belongs in. |
| "not now" about a unit | `uplink defer <slug> <when> -m <why>`. |
| a reminder | `uplink sched add <title> "@ts <RFC3339>" "<command>"` — e.g. `uplink send <slug> …` at that time. |
| from Slack (`[slack · …]`) | The person, away from this machine. Same table, then answer with the command the message gives — they read the thread, not the terminal. |

## Rules

- Search before creating: `uplink ls --all` and `uplink note ls`. A duplicate unit is worse than a late one.
- One message can be several of these — do each.
- Ask the person only when the answer changes what you do and you cannot find it. One question, your recommendation first.
- Never do a unit's work yourself; hand it to the unit.
