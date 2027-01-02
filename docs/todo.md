# Todo

One list per workspace of what is to be done and when, in `.uplink/todo/todo.toml`. Each todo is somebody's:

| | At its time | Then |
| --- | --- | --- |
| **Yours** | it is due; after its deadline, or the day it was for, it is overdue | it stays until you tick it |
| **An agent's** | its unit's agent gets a message | it leaves the list |
| **The system's** | a shell command runs | it leaves the list |

One that repeats moves on to its next time instead of leaving. A message or a command that **fails** stays in red, on
the Todo screen and the board, until you run it again or tick it away.

Agents' and the system's happen while the app is open. One that was missed happens once when it opens again. When
its unit is closed by then, it is dropped.

## Where they come from

- **You**, on the Todo screen or with ⌘K → *Add todo…*.
- **Agents.** Tell a unit "remind me to deploy this after 5pm", or "check the run at 8 tomorrow".
- **Slack.** With a [Slack unit](slack.md), "please review x" or "is this done?" under a tag of you becomes a todo with who asked and a link. It is ticked once you have answered in the thread. The agent never answers for you.

On one line:

| Type | For |
| --- | --- |
| `Deploy billing after 5pm by 8pm !high` | you, in a window |
| `Send the report every friday 5pm` | you, each Friday |
| `@billing check the run tomorrow 8am` | the agent of the unit `billing` |
| `Digest every weekday 9:30 $ uplink slack notify 'Good morning'` | the system: what follows the `$` runs |
| `@billing check the queue every 3h until friday` | a repeat that ends; a day alone is all of it |

## The units' tasks

Under the todos for now, the list has every open `@you` task of every open unit, by what it asks: to decide, to merge,
to review, to ship, the rest. One that someone else's step comes before is folded away at the end. They stay in their
unit's README; the timeline leaves them out, since they have no time.

Answer one where it stands. `decide the store: Postgres or SQLite` takes `1` or `2`; what a yes settles takes `Y` or
`N`; `R` takes your own words. That ticks the task and tells the unit's agent, starting it if it is down. Words that end
with a `?` only ask, and leave it open. `Space` ticks it, and the agent hears of it when the next step is its own. An
answer is held for 5 seconds: `⌘Z` takes it back.

## On the screen

Todo in the sidebar. A checkbox is yours, a unit's creature is its agent's, a terminal is the system's.

| key | does |
|---|---|
| `J` `K` | move |
| `Space` | tick yours, or dismiss one that failed |
| `A` | add, in one line |
| `T` | when, and how often: `after 5pm by 8pm`, `every friday 5pm`, `clear` |
| `P` | priority |
| `R` | do an agent's or the system's now; on a unit's task, answer in your own words |
| `1`–`9` · `Y` `N` | answer a unit's task |
| `⌘Z` | take back an answer, for 5 seconds |
| `↵` · `O` | its unit · its link, or the PR a task names |
| `⌘⌫` | delete |
| `M` | only mine |
| `V` · `−` `+` | list or timeline · the timeline's range |
| `L` | the week's log; there `Space` puts back one done or deleted |

## From the CLI

```sh
uplink todo ls
uplink todo log                                                # the last week
uplink todo add Deploy billing --after 5pm --before 8pm --priority high
uplink todo add Check the run --after "tomorrow 8am" --unit billing --tell "Check the UAT run"
uplink todo add Digest --every "weekday 9:30" --run "uplink slack notify 'Good morning'"
uplink todo edit 4 --before "friday 6pm"                       # an empty time clears it
uplink todo done|undo|rm|run 4
uplink task ls                                                 # the units' open tasks for you
```

Times are local: `5pm`, `tomorrow 9am`, `friday 16:00`, `2h`, `3d`, or RFC 3339. A deadline that is only a day means
6pm. A repeat is `day`, `weekday`, `weekend`, `friday` or `mon,thu` with a time, `2h`, or cron, and `until` a time if it
ends: `--every "3h until friday"`.

The log is this machine's own, in `.uplink/todo.state.json`, and goes back 7 days. Schedules of builds before this
one are taken over once; `.uplink/schedules.toml.old` keeps the file.
