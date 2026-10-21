# Reviews

Nothing is reviewed until the person hands it a PR. Each PR they hand over
gets one **review unit**: an agent that drafts a review and a write-up of the
PR's approach. The person reads it in the app, keeps or drops comments,
amends, and submits. The agent never writes to GitHub.

## Starting a review

| Where | How |
| --- | --- |
| Reviews page | `N`, then a PR link or `owner/repo#n` |
| ⌘K | paste a PR link → *Submit owner/repo#n for review* |
| CLI, control | `uplink review <PR link\|owner/repo#n>` |

One unit per PR: handing over a PR that has an open review unit opens that
unit. The unit's frontmatter carries `review: owner/repo#n` and `round: 1`;
its README lists the PR under `## PRs`, so `refresh_prs` tracks it. Review
units are kept off the board; the Reviews plugin adds one summary row.

## A round

The agent follows `uplink-review` and writes two files in its folder:

```text
units/<slug>/review.json   the draft: round, head, summary (the review body), rules, comments
units/<slug>/approach.md   what the PR does, how, and what to look at — ASD-STE100, no diagrams
```

The rules are the person's, in `<root>/review.md`. The agent judges each one
strictly; a failed rule is a blocking finding unless its line ends `(nit)`.
A PR that touches something under `## Always mine` gets `manual` set.

## The PR page

| Key | Does |
| --- | --- |
| J K · Space | move through comments · keep or drop one |
| S | submit the draft with the kept comments: `REQUEST_CHANGES` when one blocks, else `COMMENT` |
| A | approve, with the kept comments |
| M | amend: your words go to the agent, which rewrites the draft |
| T | the review unit's agent |
| O | the PR, or the highlighted comment's line, on GitHub |

Submitting records `submitted: <head>` on the unit.

## Sections

| Section | When |
| --- | --- |
| Reviewing | no draft for the unit's round yet |
| Draft ready | a draft for this round, not submitted |
| With the author | submitted; waiting for new commits |

## Re-review

Each tick, `Workspace::review_rounds` reads the PR cache:

- **Merged or closed:** the unit closes and moves to `closed/`.
- **Head moved past `submitted`, and no unresolved review threads:** `round`
  goes up by one, `submitted` is cleared, and the agent gets "Round n: …". It
  reads the compare from its last head and the thread replies, not the whole
  PR again.
- **After round 4** (the first review and 3 re-reviews): no new round. The unit
  gets a `@you` task instead.

The cache's per-PR query reads `reviewThreads { isResolved }`, plus the PR's
additions and deletions.
