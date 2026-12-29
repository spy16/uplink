---
name: uplink-todo
description: Put something on the person's todo list, move it, or tick it. Use when they say "remind me to…", "add to my todo" or "I'll do that later", and when someone on Slack asks something of them.
---

# The person's todo list

One list per workspace, of what the person themselves has to do and when. They read it on the Todo screen, sorted by time and then priority.

```sh
uplink todo ls [--all]                     # by when; ids first
uplink todo add <title…> [flags]           # prints the id
uplink todo edit <id> [title…] [flags]     # an empty time clears it: --before ""
uplink todo done <id>
uplink todo rm <id>
```

| Flag | |
| --- | --- |
| `--kind review\|answer\|do` | below |
| `--after <when>` | it cannot be done before this |
| `--before <when>` | it is late after this; a day alone means 6pm |
| `--priority high\|low` | leave out for normal |
| `--from @name` | who asked |
| `--link <url>` | the Slack message, the PR, the page |
| `--unit <slug>` | the unit it belongs to, when there is one |

`<when>` is local time: `5pm`, `tomorrow 9am`, `friday 16:00`, `2h`, `3d`, RFC 3339. Both flags together are a window: `--after 5pm --before 8pm`.

## Classify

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

- "Remind me to deploy this after 5pm" is `uplink todo add "Deploy <what>" --after 5pm --unit <slug>`. Then say in one line what you added and for when.
- `uplink todo done <id>` as soon as you know it is done: the PR is reviewed, they answered the thread, the deploy went out. `rm` is for an ask that was withdrawn.
- What a unit waits on the person for stays a `@you` task in that unit. A todo is for what they asked to be reminded of, or what others ask of them.
