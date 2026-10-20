---
name: uplink-review
description: Pre-review someone else's pull request for the person — read the diff in context, leave one pending review with inline findings for them to edit and submit, and hand the verdict back. Never submits a review itself. Use when asked to review owner/repo#n, and from uplink-reviewer.
---

# Pre-review a PR

1. `gh pr view <n> --repo <o/r>` (why, how) and `gh pr diff <n> --repo <o/r>`. Check out the branch when you need the surrounding code: `gh pr checkout <n>` inside a clone, never in the workspace.
2. Read in order, and stop at the first hard failure — but always write the review:
   1. **Shape** — one change, reviewable in one sitting? If not, ask for a split, say how, and go no further.
   2. **Correctness** — wrong branches, unhandled empty/zero/unexpected values from outside, error handling that swallows, leaks, races, off-by-ones, broken wire or config compatibility.
   3. **Security** — injection, secrets in code or logs, missing authorisation, unvalidated input reaching a sink.
   4. **Fit** — duplication of something that exists, comments that narrate or argue with history, naming that drifts from the codebase.
3. Leave **one pending review** — inline comments and a summary together, with no `event`, so it stays a draft only the person sees. You post as their account; submitting would clear their review request and speak for them before they have read it.

   ```sh
   gh api repos/<o>/<r>/pulls/<n>/reviews -X POST --input - <<'EOF'
   {"body": "<summary>",
    "comments": [{"path": "src/x.rs", "line": 42, "body": "…"}]}
   EOF
   ```

   Summary opens with a verdict — **Looks good** · **Needs changes** · **Split this** — and one sentence of why. A table only if there are several findings. Mark each inline comment `blocking` or `nit`.
4. Hand back the verdict. As the reviews unit, go on with `uplink-reviewer`. Otherwise give the person a task carrying it, e.g. `@you submit the pending review on repo#n — looks good, one nit`. If a pending review of yours already exists GitHub refuses a second; add to it in the PR's Files tab instead and say so.

## Voice

Terse. A one-line comment is complete ("why is this needed?", "this exists in `pkg/x`"). Depth only where a mistake is expensive. No praise padding; never the word "approved".
