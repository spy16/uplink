# Reviews

Nothing is reviewed until you hand over PRs. The PRs you hand over together,
often one feature split into several, are one review: one Claude session,
which reads them all and drafts a review of each: the review body, line
comments, and a summary of what the PR changes, with type badges (feature,
fix, performance…). You read the drafts in the app, keep, drop or edit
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
| A review: its id, your note, whether the loop picked it up, its PRs, each one's round and draft, your answer to each change, which comments you dropped, when a new draft was asked for, when the draft was submitted and how many threads were resolved then | `.uplink/reviews/<id>.json` (gitignored), `<id>` like `web-934` |
| Its conversation | the agent's own transcript, resumed when the session restarts |
| Title, author, head, checks, open and resolved threads, size | the PR cache, `.uplink/prs.state.json` |
| The diff a draft read | `.uplink/diffs/<owner>.<repo>.<n>/<head>.json` (gitignored), one head per PR, gone with the PR |
| The card's rows | `review-card.md`, in the workspace root |
| What you submitted | GitHub: the cache's `mine`, your latest review's state and commit |

## The session

A tmux session, `uplink~<workspace>~review~<id>`, in the workspace root,
with no unit behind it, like control's. Its instructions are the app's fixed
contract (publish nothing; drafts GitHub accepts; how to hand one over;
what `ask` does; what a change and the card are) followed by `review.md`, which holds everything else and is
yours to edit. It opens with the PRs and your note. It starts without Remote
Control; `/remote-control` in the session turns it on.

The agent hands over each draft, and again whenever it changes:

```sh
uplink review draft <id> <owner/repo#n> < draft.json
```

`review::parse` refuses a draft with no head or summary, unknown kinds, no
`merge` verdict (`blind`, `skim` or `careful`, with a one-line `merge_why`),
a comment without a path, line, body and severity, no `changes`, or a card
with other rows than yours, and says why. `review::check` then holds it to the
diff: every place it points at is there, a blocking comment sits in a change,
and `rest` says what the changed lines in no change are. When GitHub does not
give the diff, the draft is taken unchecked.

**The changes** are what you decide on: 1 to 8 things the PR makes different,
each a title, one sentence, the lines that do it across files, and its rule as
pseudocode when it has one. The app counts the lines no change holds and shows
them under Everything else, so nothing is left out unseen.

**The card** is the same rows for every PR, in the same order. You name them in
`review-card.md`, one per line, `- Name: what to say there`; "Edit the rows" on
the card opens it. An edit is in force from the next draft; a running session
hears of it when its next draft is refused. No rows, no card.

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

For control acting on a reply. These take the draft whole, as the reviewer
wrote it, whatever you answered on the page:

```sh
uplink review show <pr>                  # the card, the changes with your answers, the comments numbered
uplink review submit <pr> [--drop 2,5]   # the reviewer's verdict, after dropping comments 2 and 5
uplink review submit --all <review|pr>   # the same for every PR with a draft waiting
uplink review approve <pr> [--drop 2,5]  # approve, with the comments that are left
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

One page per review. What the focused PR changes is on the left, a card per
change, the ones the reviewer has a note on first. On the right are the PR's
card and the one button that sends your answers. A review of several PRs has a
row for each on top.

You answer each change:

- **Approve** drops the reviewer's blocking comments on it.
- **Decline** asks why, starting from the reviewer's note. Your words become
  the comment on the change's line: the reviewer's comment reworded, or a new
  one. A change with no line GitHub can show gets them in the review body.
- **Review code** opens the change's lines in place, from every file it is in.
  Long removals are folded, and a long change shows more when asked. A step of
  the pseudocode, a row of the card and a note each mark their lines.

What it comes to is `Draft::verdict`: approve once you approved every change;
request changes as soon as you declined one, or when the PR fails; until then
the button counts your answers, and S goes to the next change with none. A
comment that blocks nothing goes along either way; drop it under its line. An
approval goes without the review body. Overruling the reviewer replaces the
body, which may speak of what you dropped, with a plain sentence; E edits it.

An answer is saved on the draft as you give it, and a new draft clears them
all. A draft from before there were changes shows its overview, its comments
and all its code, and S sends the reviewer's verdict.

S and an approval of a whole PR show a spinner on their button, on the PR's
row and in the toolbar until GitHub answers. A failure stays over the button
until the next action. A submit whose answer is lost (a timeout, a 5xx) is
looked for on the PR before it is sent again, and sent again only when it is
not there. The draft records when it was submitted, and is not posted twice:
only an approval may follow a review GitHub shows as not one. A new draft
clears the record. M, R and a re-review mark the draft (`redraft`, the time it
was asked): the PR reads **Redrafting** until the session hands over a new
draft or you submit the old one. The app cannot see the session think; a
redraft that never lands stays, with how long ago it was asked.

| Key | Does |
| --- | --- |
| J K | the next or previous change |
| A · D · U | approve it · decline it · take the answer back |
| ⇧A | approve every change the reviewer has no note on; the PR itself once it is sent, or when its draft has no changes |
| Enter · Esc | show · hide its code |
| ← → | the previous or next step of its pseudocode, its lines marked |
| S | send what your answers come to; the next unanswered change while they come to nothing |
| E | edit the review body |
| Q | ask the session about the change; the answer comes there |
| T · ⌃2 · ⌃1 | the session, started if it is down · the same, also from inside it · back to the changes |
| [ ] | the previous or next PR |
| M | amend: your words, typed into the session |
| R | review the focused PR again: asks the session for a new draft. Checks GitHub first, and refuses when the draft read the PR's head |
| ⇧R | review it again even then |
| P | pause or resume the review's auto re-reviews; R still asks one (also on the list) |
| X | stop watching the focused PR; a review with no PR left goes, and its session |
| O | the change's first line, else the PR, on GitHub |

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

