# Review instructions

What the reviewer holds every PR to. A breach is a blocking comment; end a
line with `(nit)` to make it a nit.

## Rules

- Small — under 80 changed lines outside tests, generated code and lockfiles. (nit)
- Scoped — one change; nothing unrelated rides along.
- Tested — a behaviour change comes with a test that fails without it.
- Comments — say what the code can't show; none narrate the code.

## Always mine

The reviewer says so first when a PR touches these: migrations, auth or
permissions, deploy manifests, infra defaults.
