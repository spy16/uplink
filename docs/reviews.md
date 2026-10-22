# Reviews

Nothing is reviewed until you hand over a PR. Each PR you hand over gets one
record, and each round is one headless agent run that returns a draft: the
review body, line comments, and a summary of what the PR changes, with type
badges (feature, fix, performance…). You read it
in the app, keep or drop comments, amend, and submit. The agent never writes
to GitHub.

## Handing over a PR

| Where | How |
| --- | --- |
| Reviews page | `N`, then a PR link or `owner/repo#n` |
| ⌘K | paste a PR link → *Submit owner/repo#n for review* |
| CLI, control | `uplink review <PR link\|owner/repo#n>` (the app runs it on its next tick) |

A PR with a record is not handed over again.

## State

| Fact | Lives in |
| --- | --- |
| Which PRs are under review | `.uplink/reviews/<owner>--<repo>--<n>.json` exists (gitignored) |
| Round, draft, last run's cost and turns, a failed run's error | that record |
| Title, author, head, checks, open threads, size | the PR cache, `.uplink/prs.state.json` |
| What you submitted | GitHub: the cache's `mine`, your latest review's state and commit |
| A run going | in memory, in the app; a quit mid-run runs the round again |

## A round

`review::run` starts the agent in print mode in the workspace root. Its
instructions are the app's fixed contract (publish nothing; a draft GitHub
accepts) followed by `review.md`, which holds everything else and is yours to
edit:

```sh
claude -p --output-format stream-json --verbose --no-session-persistence --json-schema <draft schema> \
  --permission-prompts none --max-budget-usd <budget> --append-system-prompt <contract + review.md> \
  --allowedTools <read-only gh, Read, Grep, Glob> [--model <model>] -- "<prompt>"
```

Each tool call in the stream becomes a step, kept in memory while the run
goes: the PR page shows them as Activity and the list shows the latest. The
draft comes back as `structured_output` in the final `result` event. No conversation is kept, so a
re-review or an amend is a new run, and its prompt carries the last draft. A
run is stopped after 20 minutes.

```toml
[reviews]
model = "opus"        # the account's default when unset
budget_usd = 2.0      # per run
```

## Sections

| Section | When |
| --- | --- |
| Reviewing | a run is going, or no run has produced a draft yet (a failure shows here, with its error) |
| Draft ready | a draft you have not submitted |
| With the author | your latest review on GitHub is at the draft's head |

## The PR page

| Key | Does |
| --- | --- |
| 1 2 3 | the Summary, Comments and (while a run goes) Activity tabs |
| J K · Space | move through comments · keep or drop one |
| S | submit the draft with the kept comments: `REQUEST_CHANGES` when one blocks, else `COMMENT` |
| A | approve, with the kept comments |
| M | amend: a new run applies your words to the draft |
| R | review again now |
| X | stop watching: the record goes |
| O | the PR, or the highlighted comment's line, on GitHub |

## Re-review and the end

Each tick (30 s; GitHub is asked every `poll_secs`), for every record:

- **Merged or closed:** the record goes.
- **`review::needs_round`:** the next round runs when you have a review on
  GitHub that is not an approval, the head has moved past it and past the
  draft, no thread is unresolved, the head has not failed before, and the
  round is below 4 (the first review and 3 re-reviews). The run reads the
  compare from your review's commit and the thread replies.

Nothing runs while the app is closed.
