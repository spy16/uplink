---
name: uplink-pr
description: Open, update and hand off a pull request for an uplink unit — draft early, record it under the unit's `## PRs` so uplink tracks its state, and leave the next task naming who acts. Use whenever you are about to run `gh pr create` or push a branch for review.
---

# Opening and handing off a PR

uplink knows a PR only because the unit names it. Named, its state and checks show on the board, and reviews, failing checks and merges come back to you as `[github · …]` messages.

## Open

1. Work in a checkout: `uplink checkout <slug> <repo>` prints its path — a worktree on branch `<slug>`, cut from a fresh fetch of the default branch. A second PR in the same repo is `uplink checkout <slug> <repo> <what>`, on `<slug>-<what>`. Never switch branches inside one.
2. Commit, push, and open a **draft** as soon as there is a reviewable shape: `gh pr create --draft --fill` (or `--title`/`--body`). Body: 2–4 lines — problem · fix · what is left.
3. Record it in the unit README, under `## PRs`, one per line:

   ```markdown
   ## PRs

   - owner/repo#123
   - owner/repo#124 after owner/repo#123
   ```

   `after` is merge order — write it whenever one PR must land before another. A bare `repo#n` works when the workspace config sets `[github] org`.
4. Point the task at it: `` - [ ] `@agent` … → repo#123 ``.

## Ready for review

Before `gh pr ready`:

- rebased on the current base, and re-tested after the rebase — the last force-push; once someone is reviewing, merge the base instead
- build, formatter and linter clean; tests for the new behaviour
- CI looked at once (`gh pr checks`) and its state said — never waited on

Then hand it off with tasks, because the next unticked task is what the board shows:

```sh
uplink task done <slug> <n>                                   # the task that produced it
uplink task add <slug> <reviewer> review repo#123       # someone else's review
uplink task add <slug> you merge repo#123               # or the person's
```

When you learn it merged before uplink says so — the person told you, or you merged it — tick the task that names it then, and uplink skips its own notice.

## Don't

- Approve or merge — that is the person's, unless they asked.
- Leave a verified PR in draft, or flip one to ready that is not.
- Put the PR's state in the README — uplink fetches it from GitHub.
