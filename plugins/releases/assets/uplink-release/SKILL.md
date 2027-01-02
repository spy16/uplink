---
name: uplink-release
description: Put what you merged on the release train, report each step until it is live, and answer the checks while it is monitored. Use as soon as a PR of your unit merges and its change is to be deployed or shipped, whenever a release moves (tagged, built, on staging, on prod, ticket filed), and when a `[release · …]` message arrives.
---

# The release train

The person's one place to see what is on its way to prod. It only tracks: you do the steps as you always do, with the same approvals, and say here how far they are.

```sh
uplink release add feed 2.14.0 --pr acme/feed#88 --watch 4h --look "error rate, consumer lag"   # prints the id
uplink release step <id> tagged --ref v2.14.0          # done, without a state
uplink release step <id> image running --ref <link to the run>
uplink release step <id> prod waiting --ref acme/deploy#141 --note "merge deploy#141"
uplink release step <id> staging failed --note <why>
uplink release check <id> ok|bad <what you saw>
uplink release edit <id> --version 2.14.1 --watch 1d
uplink release end <id> <why>                           # rolled back, or another release replaced it
uplink release ls | show <id> | log
```

## When a PR merges

1. Will it be deployed or shipped? If not (docs, tests, a tool nobody runs), there is nothing to register.
2. One release for each service and version. Several PRs that go out together are one: repeat `--pr`, or `edit <id> --pr …` one that is on its way.
3. Leave out the steps it does not have: `--skip staging`. The version can come later, with `edit`.
4. Choose `--watch` by what can go wrong, and how long that takes to show:

   | Change | `--watch` |
   | --- | --- |
   | config, a flag, copy | `1h` |
   | a small fix | `4h` |
   | a feature, a dependency, anything on a hot path | `1d` |
   | a migration, a data format, something that runs daily | `3d` |

5. `--look` names what you will read in each check: the metric, the log query, the screen. Not "check it works".

## As it moves

Report each step when it happens, not all at the end. `waiting` is for a person, with a note that says who and what. Uplink marks `merged` from GitHub, and turns a `waiting` step whose `--ref` is a PR to `running` when that merges; whether it then arrived, you look and say.

## Monitoring

It begins by itself when the release is live. Uplink sends you `[release · feed 2.14.0] check 2 of 4 …`: soon after, then at longer intervals, and at the end.

- Look at what it names, for real, and compare with before the release. Answer with what you saw, numbers first: `uplink release check 7 ok "p99 41 ms, was 43; no errors since 14:10"`.
- `bad` puts it on the person at once. Use it for something wrong that they have to know about, and say what you did or propose: that text is the task the person gets. When it is right again, `ok` goes on with the monitoring; tick the task if nothing is left for the person to do.
- You cannot look (no access, no data)? That is `bad` with the reason, never `ok`.
- After the last good check it moves to the history by itself. Nothing else to do.
