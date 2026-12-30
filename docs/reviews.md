# Reviews

Nothing is reviewed until you hand over PRs. The PRs you hand over together,
often one feature split into several, are one review: one Claude session,
which reads them all and drafts a review of each: a card of what the PR
changes for the system, its diff split into chunks with pseudocode, line
comments and the review body. You read the drafts in the app, keep, drop or edit
comments, talk to the session, and submit. The agent never writes to
GitHub; the app posts. The review loop can also pick up PRs by rule and post
its drafts on its own, unless a draft raises you.

## Handing over PRs

| Where | How |
| --- | --- |
| Reviews page | `N`: PR links or `owner/repo#n` on the first line, a note for the reviewer under it |
| ⌘K | paste one PR link or several → *Review N PRs together* |
| CLI, control | `uplink review <pr>… [-m <note>]` |
| Slack | DM the bot "review api#1253"; control runs the line above |
| The review loop | picks up PRs by rule: [The review loop](#the-review-loop) |

The session starts at once. PRs that are all in one review find it; a PR
already in another review is refused.

## State

| Fact | Lives in |
| --- | --- |
| A review: its id, your note, whether the loop picked it up, its PRs, each one's round and draft, which comments you dropped, when a new draft was asked for, when the draft was submitted and how many threads were resolved then | `.uplink/reviews/<id>.json` (gitignored), `<id>` like `web-934` |
| Its conversation | the agent's own transcript, resumed when the session restarts |
| Title, author, head, checks, open and resolved threads, size | the PR cache, `.uplink/prs.state.json` |
| The diff a draft was read at | `.uplink/diffs/<owner>.<repo>.<n>/<head>.json` (gitignored), until the PR leaves its review |
| What you submitted | GitHub: the cache's `mine`, your latest review's state and commit |

## The session

A tmux session, `uplink~<workspace>~review~<id>`, in the workspace root,
with no unit behind it, like control's. Its instructions are the app's fixed
contract (publish nothing; drafts GitHub accepts; how to hand one over;
what `ask` does; the card and the chunks) followed by `review.md`, which holds everything else and is
yours to edit. It opens with the PRs and your note. It starts without Remote
Control; `/remote-control` in the session turns it on.

The agent hands over each draft, and again whenever it changes:

```sh
uplink review draft <id> <owner/repo#n> < draft.json
```

`review::parse` refuses a draft with no head or summary, unknown kinds, no
`merge` verdict (`blind`, `skim` or `careful`, with a one-line `merge_why`),
or a comment without a path, line, body and severity, and says why.

## The card and the chunks

[`card.md`](../crates/core/assets/card.md) is what the agent is told. The
card holds 2 to 7 facts (`2×` calls to inventory, `+3` endpoints), each
counted from the lines or marked an estimate, how far the change reaches, how
hard it is to undo and what proves it. A chunk is a part of the diff that does
one thing, to `read`, `glance` at or `skip`, with its pseudocode.

The agent can be wrong, so the app holds every draft to the diff GitHub gives
for its head (`review::check`), and hands back one where:

- a fact, a chunk, a line of pseudocode or a comment names lines the diff does
  not have;
- a fact has no lines, or is too long to read at a glance.

Lines no chunk holds are not a refusal: they are a chunk of their own at the
top, **Left out**. Nothing in the diff goes unsaid. What a fact claims about
its lines is the agent's word: the lines are one click away. When GitHub does not give the diff, the
draft is taken unchecked, and the log says so.

A draft's `ask` raises you: one line saying what you must decide. The agent
sets it as `review.md`'s `Raise` section says. With no heading starting
"Raise" in `review.md`, every auto draft is raised. A raised
draft is never posted on its own. It is a row of its own in On deck, in
Now, reading `needs you: <ask>`, and the review page says the same over the
buttons.

With `[plugins] slack = true`, a raised draft also DMs you a card (off
with `[reviews] slack = false`): a header
naming the PR, the ask, then repo, author, kinds and the blocking and nit
counts, with a red side bar when something blocks, else amber.
`uplink slack pr <pr>` sends the same card for any PR under review.
Its fallback text ends with the PR's key, so control knows what a reply in
that thread is about.

## From the CLI or Slack

What the review page does, for control acting on a reply:

```sh
uplink review show <pr>                  # the draft, comments numbered, dropped ones marked
uplink review submit <pr> [--drop 2,5]   # as S, after dropping comments 2 and 5
uplink review submit --all <review|pr>   # as ⇧S
uplink review approve <pr> [--drop 2,5]  # as A
uplink review again <pr> [--force]       # as R; --force as ⇧R
uplink review amend <pr> <how…>          # as M
```

## The reviews page

A table, one row per PR, under Needs you, Reviewing and With authors: PR,
title (and the ask, when raised), author, type, blocking and nit counts,
round, checks, size and how long it has stood there. Under With authors, the
title says what the author did since your review and when that earns a
re-review: `pushed · 2 threads open · re-review in 7h`, `re-review due`,
`re-review asked`. G groups the rows by review instead, one section per batch
you handed over. The sidebar's Reviews
shows a live dot while a session drafts and a badge with the drafts waiting
on you; the status bar says the same on every screen. `/` searches by
repo, number, title, author or type; each word fuzzy, whole-word matches
first. Esc clears it.

## The review page

One page per review. On the left, the focused PR's card, and under it what
the draft would send and the buttons. On the right, its chunks, one open at a
time, pseudocode beside code; the whole diff; the session. A comment sits on
its code in both. A review of several PRs has a row per PR on top. A drop is
saved on the draft until a new draft replaces it. A draft from before the
cards shows its summary and comments; R asks for one with a card.

S, ⇧S and A show a spinner on their button, on the PR's row and in the
toolbar until GitHub answers; the other buttons wait. A failure stays over
the buttons until the next action. A submit whose answer is lost (a timeout,
a 5xx) is looked for on the PR before it is sent again, and sent again only
when it is not there. The draft records when it was submitted, and is not
posted twice: only an approval may follow a review GitHub shows as not one.
A new draft clears the record. M, R and a re-review mark the draft
(`redraft`, the time it was asked): the PR reads **Redrafting** until the
session hands over a new draft or you submit the old one. The app cannot see
the session think; a redraft that never lands stays, with how long ago it
was asked.

| Key | Does |
| --- | --- |
| ⌃1 ⌃2 ⌃3 | the Chunks, Diff and Session tabs, also inside the terminal |
| T | the Session tab: the review's terminal, started if it is down |
| [ ] | the previous or next PR |
| J K · Space | the next or previous chunk or comment, on into the next PR · keep or drop the comment |
| Q | ask the session about the open chunk; the answer comes in the Session tab |
| E | edit the highlighted comment, else the focused PR's review body |
| S | submit the focused PR's draft with the kept comments: `REQUEST_CHANGES` when the PR fails or one blocks, else `COMMENT` |
| ⇧S | submit every PR with a draft you have not submitted, each as S would |
| A | approve the focused PR, with the kept comments and no body |
| M | amend: your words, typed into the session |
| R | review the focused PR again: asks the session for a new draft. Checks GitHub first, and refuses when the draft read the PR's head |
| ⇧R | review it again even then |
| P | pause or resume the review's auto re-reviews; R still asks one (also on the list) |
| X | stop watching the focused PR; a review with no PR left goes, and its session |
| O | the highlighted comment's line, else the focused PR, on GitHub |

## Re-review and the end

Each tick (30 s), `Workspace::review_rounds` reads what the GitHub loop last
fetched. That loop is one thread for every workspace: it polls at most every
`[github] poll_secs` (15 s), widened so polls spend at most a fifth of the
account's hourly GraphQL points, waits for the reset under a fifth left, and
backs off while GitHub fails. It asks over HTTPS, 15 PRs a call, retrying a
timeout or a 502–504 twice; a call that still fails keeps its PRs as they
were. The token is the `GH_TOKEN` or `GITHUB_TOKEN` that `gh` would see,
else `gh auth token`.

- **Merged or closed:** the PR leaves its review. A review with no PR left
  goes, and its session stops.
- **`review::next`:** a re-review is asked when you have a review on GitHub
  that is not an approval, the round is below `[reviews] max_rounds`
  (default 4: the first review and 3 re-reviews), the author pushed past your
  review and the draft or resolved more threads since your submit, and either
  no thread is open or the push is 12 hours past your review, and the review
  is not paused (P). It is asked once per head and resolved count. The ask is typed into the session, which
  starts if it is down.

Nothing is asked while the app is closed.

## The review loop

Off until the workspace's `.uplink/config.toml` has the section:

```toml
[reviews.auto]
approve = true     # may approve a clean PR on its own; false = approvals wait for A
max_live = 3       # auto reviews waiting on a first draft or a redraft at once (default 3)
max_backlog = 5    # drafts waiting on you at which intake stops (default: no limit)
search_secs = 300  # the least time between two searches (default 300)
since = "2026-12-07"  # a PR last updated before this day is never picked up (default: none)
bots = false       # pick up PRs bots open (default false)
[[reviews.auto.rule]]
repos = ["feed", "web", "api"]
[[reviews.auto.rule]]
repos = ["feed", "web", "protobuf"]
authors = ["alex", "bob"]
paths = ["proto/**", "migrations/*.sql"]   # globs over the PR's changed files
[[reviews.auto.rule]]
repos = ["api"]
requested = true   # only PRs that ask you for a review by name
```

A rule matches a PR when every field it sets matches. A bare repo is under
`[github] org`; `owner/repo` also works. A rule with no `repos` covers the
org's repos only.

**Intake**, from the reviews plugin's tick, at most every `search_secs`, while
the app is open: a GitHub search for open PRs that are not drafts, not
yours and updated since `since`, a repo at a time (an author at a time in the org for a rule with no
repos). It skips bots unless `bots = true`, PRs already in a review, and PRs where your latest
review is at the head or is an approval. For a rule with `paths` it reads
the candidates' files. Each PR it takes becomes its own review, marked auto,
with a note naming the rule; oldest-updated first, while fewer than
`max_live` auto reviews wait on a draft. Nothing queues: the next pass
searches again. Once `max_backlog` drafts you have not sent wait on you, intake
stops until you send or drop some; the Reviews icon turns red and the Reviews
page says so.

**Posting.** When an auto review's draft is handed over, the app posts it as
the S and A keys would: `APPROVE` with the summary and kept comments when
`approve = true`, nothing fails and no comment blocks; else
`REQUEST_CHANGES` when the PR fails or a comment blocks, else `COMMENT`. It
never posts a raised draft, nor one at `max_rounds`: that one is raised as
the last round. A posted review stops its session; a re-review or anything you
type starts it again, resuming the conversation. Re-reviews of auto reviews
post by the same rules. A post that fails leaves the draft for you.

