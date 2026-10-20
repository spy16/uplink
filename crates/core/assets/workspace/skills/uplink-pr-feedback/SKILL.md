---
name: uplink-pr-feedback
description: Act on a `[github · owner/repo#n] …` message uplink sent you — review comments, requested changes, failing checks, approval, new commits on a PR you are reviewing, or a merge/close. Use as soon as one arrives.
---

# A PR moved

uplink watches every PR your unit names under `## PRs` and tells you, at your prompt, when one changes. Look before acting — the message is a nudge, not the evidence.

```sh
gh pr view <n> --repo <owner/repo> --comments                       # conversation + reviews
gh api repos/<owner>/<repo>/pulls/<n>/comments --paginate \
  --jq '.[] | {id, path, line, user: .user.login, body}'            # inline threads
gh pr checks <n> --repo <owner/repo>
```

## By event

| Event | Do |
| --- | --- |
| changes requested · reviewed · new comments | Address every point. Fix what is right; reply where you disagree, with the reason. Push, then reply on each thread saying what changed (`gh api repos/<o>/<r>/pulls/<n>/comments/<id>/replies -f body=…`). A point that needs the person's call → `uplink task add <slug> --who you <the decision>` and stop. |
| checks failing | `gh run view <run-id> --log-failed` — the run id is the `/actions/runs/<id>/` part of the failing check's link. Fix it if your change caused it; if it did not (flaky, main is red), say so in one PR comment and leave it. |
| approved | Nothing to change. Make sure the next task is `@you merge repo#n` (add it if missing), then stop. |
| new commits (a PR you review) | Re-review only what changed since your review (`uplink-review`), against your earlier comments. |
| merged | Tick the task it belonged to, then carry on with the plan — or, if nothing is left, say so and stop so the person can close the unit. |
| closed unmerged | Find out why from the PR before doing anything; tell the person in one line. |

## Rules

- Replies are short and specific. No "Great catch!", no restating the comment.
- Once someone is reviewing, merge the base rather than rebase — never force-push under a reviewer.
- The message may cover several PRs — handle each.
