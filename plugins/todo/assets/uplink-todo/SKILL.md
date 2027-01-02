---
name: uplink-todo
description: Put something on the todo list, for the person, for an agent or for a command to run at a time. Use when they say "remind me to…", "add to my todo", "check this tomorrow" or "every Friday…", when you need to come back to something later, and when someone on Slack asks something of the person.
---

# The todo list

One list per workspace of what is to be done and when. Who does it follows from the flags:

| Whose | Flag | At its time |
| --- | --- | --- |
| the person's | none | It is due, then late, and stays until it is ticked. |
| an agent's | `--tell <text>` | The agent of `--unit` gets the text as its next prompt (yours without `--unit`), and it leaves the list. |
| the system's | `--run <command>` | The command runs in a shell, and it leaves the list. One that fails stays, on the person. |

```sh
uplink todo ls                             # by when; ids first
uplink todo log                            # what was done, told and run this week
uplink todo add <title…> [flags]           # prints the id
uplink todo edit <id> [title…] [flags]     # an empty time clears it: --before ""
uplink todo done|undo|rm <id>
uplink todo run <id>                       # an agent's or a command's, now
```

| Flag | |
| --- | --- |
| `--after <when>` | when it can start; an agent's or a command's happens then |
| `--before <when>` | the person is late after this; a day alone means 6pm |
| `--every <when>` | repeats: `"friday 5pm"`, `"weekday 9:30"`, `2h`, or cron; `"3h until friday"` ends |
| `--kind review\|answer\|do` | the person's: below |
| `--priority high\|low` | leave out for normal |
| `--from @name` | who asked |
| `--link <url>` | the Slack message, the PR, the page |
| `--unit <slug>` | the unit it belongs to, when there is one |

`<when>` is local time: `5pm`, `tomorrow 9am`, `friday 16:00`, `2h`, `3d`, RFC 3339. `--after 5pm --before 8pm` is a window.

## Whose is it

- "Remind me to deploy this after 5pm" is theirs: `uplink todo add "Deploy <what>" --after 5pm --unit <slug>`.
- "Check the UAT run at 8 tomorrow" is yours: `uplink todo add "Check the UAT run" --after "tomorrow 8am" --tell "Check the UAT run: <what to look at, and what to do about it>"`. You read the text with nothing else to go on, so say all of it.
- "Slack me the digest every Friday" is a command: `--every "friday 5pm" --run "uplink slack notify '…'"`.

Then say in one line what you added and for when. A todo of a unit that is closed by its time is dropped.

## Classify what others ask of the person

| They were asked… | Kind | Title |
| --- | --- | --- |
| "please review x", "can you take a look" | `review` | Review x |
| "is this done?", "what do you think?", "which one?" | `answer` | Tell Alex if x is done |
| anything else to be done | `do` | Deploy x |

- The title is an order that makes sense on its own a week later: name the PR, service or document, never "this". 10 words at most.
- Set a time only when someone gave one, or the work has one ("after market hours", "before the release"). Never invent a deadline.
- `high` only when someone is blocked, production is affected, or they said urgent. `low` for "when you get time".
- `uplink todo ls` first. The same ask, or a nudge about it, is an `edit`, not a second todo.
- Thanks, FYIs and announcements are not todos.

## Keep it true

- `uplink todo done <id>` as soon as you know it is done: the PR is reviewed, they answered the thread, the deploy went out. `rm` is for an ask that was withdrawn.
- What a unit waits on the person for stays a `@you` task in that unit. A todo of theirs is for what they asked to be reminded of, or what others ask of them.
