# Review rules

One rule per line; the words before the dash are its name, as the app shows it.
The reviewer checks every PR against each rule. A PR that passes all of them,
and touches nothing under "Always mine", is ready for you to approve.

## Rules

- Small — under 80 changed lines outside tests, generated code and lockfiles.
- Scoped — one change; nothing unrelated rides along.
- Tested — a behaviour change comes with a test that fails without it.
- Checks green — CI present and passing; no CI is not green.
- Comments — say what the code can't show; none narrate the code.

## Always mine

Whatever the rules say, I review these myself: migrations, auth or permissions,
deploy manifests, infra defaults.
