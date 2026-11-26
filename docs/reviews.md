# Reviews

Nothing is reviewed until you hand over PRs. The PRs you hand over together,
often one feature split into several, are one review: one Claude session,
which reads them all and drafts a review of each: the review body, line
comments, and a summary of what the PR changes, with type badges (feature,
fix, performance…). You read the drafts in the app, keep, drop or edit
comments, talk to the session, and submit. The agent never writes to GitHub.

## Handing over PRs

| Where | How |
| --- | --- |
| Reviews page | `N`: PR links or `owner/repo#n` on the first line, a note for the reviewer under it |
| ⌘K | paste one PR link or several → *Review N PRs together* |
| CLI, control | `uplink review <pr>… [-m <note>]` |
| Slack | DM the bot "review api#1253"; control runs the line above |

The session starts at once. PRs that are all in one review find it; a PR
already in another review is refused.

## State

| Fact | Lives in |
| --- | --- |
| A review: its id, your note, its PRs, each one's round and draft, which comments you dropped, and when a new draft was asked for | `.uplink/reviews/<id>.json` (gitignored), `<id>` like `web-934` |
| Its conversation | the agent's own transcript, resumed when the session restarts |
| Title, author, head, checks, open threads, size | the PR cache, `.uplink/prs.state.json` |
| What you submitted | GitHub: the cache's `mine`, your latest review's state and commit |

## The session

A tmux session, `uplink~<workspace>~review~<id>`, in the workspace root,
with no unit behind it, like control's. Its instructions are the app's fixed
contract (publish nothing; drafts GitHub accepts; how to hand one over)
followed by `review.md`, which holds everything else and is yours to edit.
It opens with the PRs and your note.

The agent hands over each draft, and again whenever it changes:

```sh
uplink review draft <id> <owner/repo#n> < draft.json
```

`review::parse` refuses a draft with no head or summary, unknown kinds, no
`merge` verdict (`blind`, `skim` or `careful`, with a one-line `merge_why`),
or a comment without a path, line, body and severity, and says why.

With `[plugins] slack = true`, each draft also DMs you a summary. The last
line names the PR, so control knows what a reply in that thread is about:

```
api#1253 · fix, config · +120 −30 · checks passing
Merge blindly: no, a skim will do. Touches the retry path only.
Moves token refresh into the gateway.
1 blocking · 3 nits · round 1
acme/api#1253 · review api-1253
```

## From the CLI or Slack

What the review page does, for control acting on a reply:

```sh
uplink review show <pr>                  # the draft, comments numbered, dropped ones marked
uplink review submit <pr> [--drop 2,5]   # as S, after dropping comments 2 and 5
uplink review submit --all <review|pr>   # as ⇧S
uplink review approve <pr> [--drop 2,5]  # as A
uplink review again <pr>                 # as R
uplink review amend <pr> <how…>          # as M
```

## The review page

One page per review. On top, a row per PR: its state, kinds, `+a −d`,
checks, merge verdict and how many comments you kept. Under it, the Summary
tab holds your note and every PR's review body and overview; the Comments
tab holds every PR's comments, a heading per PR. On the right, the focused
PR's verdict and buttons, each named for the PR it acts on. On a review of
several PRs every comment carries its PR. A drop is saved on the draft until
a new draft replaces it.

S, ⇧S and A show a spinner on their button, on the PR's row and in the
toolbar until GitHub answers; the other buttons wait. A failure stays over
the buttons until the next action. M, R and a re-review mark the draft
(`redraft`, the time it was asked): the PR reads **Redrafting** until the
session hands over a new draft or you submit the old one. The app cannot see
the session think; a redraft that never lands stays, with how long ago it
was asked.

| Key | Does |
| --- | --- |
| 1 2 3 · ⌃1 ⌃2 ⌃3 | the Summary, Comments and Session tabs; the ⌃ keys work inside the terminal |
| T | the Session tab: the review's terminal, started if it is down |
| [ ] | focus the previous or next PR, and scroll to it |
| J K · Space | move through comments, across PRs · keep or drop one |
| E | edit the highlighted comment (Comments), else the focused PR's review body |
| S | submit the focused PR's draft with the kept comments: `REQUEST_CHANGES` when the PR fails or one blocks, else `COMMENT` |
| ⇧S | submit every PR with a draft you have not submitted, each as S would |
| A | approve the focused PR, with the kept comments and no body |
| M | amend: your words, typed into the session |
| R | review the focused PR again: asks the session for a new draft |
| X | stop watching the focused PR; a review with no PR left goes, and its session |
| O | the highlighted comment's line, else the focused PR, on GitHub |

## Re-review and the end

Each tick (30 s), `Workspace::review_rounds` reads what the GitHub loop last
fetched. That loop is one thread for every workspace: it polls at most every
`[github] poll_secs` (15 s), widened so polls spend at most a fifth of the
account's hourly GraphQL points, waits for the reset under a fifth left, and
backs off while GitHub fails.

- **Merged or closed:** the PR leaves its review. A review with no PR left
  goes, and its session stops.
- **`review::needs_round`:** a re-review is asked when you have a review on
  GitHub that is not an approval, the head has moved past it and past the
  draft, no thread is unresolved, it was not asked at this head before, and
  the round is below 4 (the first review and 3 re-reviews). The ask is typed
  into the session, which starts if it is down.

Nothing is asked while the app is closed.
