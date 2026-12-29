# Todo

What you have to do yourself, and when you can do it. One list per workspace,
in `.uplink/todo/todo.toml`.

It fills from three places:

- **You**, on the Todo screen or with ⌘K → *Add todo…*.
- **Agents.** Tell a unit "remind me to deploy this after 5pm" and it adds the todo with that time.
- **Slack.** With a [Slack unit](slack.md), "please review x" or "is this done?" under a tag of you becomes a todo with who asked and a link. It is ticked once you have answered in the thread. The agent never answers for you.

A todo has a kind (`review`, `answer` or `do`), a priority, and up to two times:

| | |
| --- | --- |
| `after` | it cannot be done before this |
| `before` | it is late after this |
| both | the window to do it in |

The list runs Overdue, Now, Later today, Tomorrow, This week, Later. Within
Now, what is due today comes first, then high priority, then the nearest
deadline. A done todo leaves the file after 30 days.

## On the screen

The list groups them; `V` flips to the timeline, where each todo sits on a bar from `after` to `before` around a now line.

| | |
| --- | --- |
| `J` `K` | move |
| `Space` | done, or not done |
| `A` | add, on one line: `Deploy billing after 5pm by 8pm !high` |
| `T` | when: `after 5pm by 8pm`, `by friday`, `clear` |
| `P` | priority: normal, high, low |
| `↵` | go to its unit |
| `O` | open its link |
| `⌘⌫` | delete |
| `V` | list or timeline |
| `−` `+` | timeline: a longer or shorter range, 12 hours to 30 days |
| `D` | list: show or fold Done |

There are no notifications. For one, add a schedule:
`uplink sched add "Deploy" "5pm" uplink slack notify "Deploy billing"`.

## From the CLI

```sh
uplink todo ls [--all]
uplink todo add Deploy billing --after 5pm --before 8pm --priority high
uplink todo edit 4 --before "friday 6pm"      # an empty time clears it
uplink todo done|undo|rm 4
```

Times are local: `5pm`, `tomorrow 9am`, `friday 16:00`, `2h`, `3d`, or RFC 3339.
A deadline that is only a day means 6pm.
