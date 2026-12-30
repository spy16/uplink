## The changes

The person decides on a PR from `changes`, not from the diff: the few things
it makes different, each approved or declined on its own, with its code one
key away. They may be tired, and they have not read the PR. Write for them:
plain words, short sentences, what happens rather than what was edited.

```json
"changes": [
  {
    "title": "Unpaid orders now close after 24 hours",
    "text": "Before, an unpaid order kept its stock until someone closed it by hand.",
    "at": ["orders/expiry.go", "orders/service.go:88-121", "migrations/0042.sql", "orders/expiry_test.go"],
    "steps": [
      {"op": "", "text": "every 5 minutes, take the unpaid orders", "at": ["orders/expiry.go:20-31"]},
      {"op": "-", "text": "  leave them open", "at": ["orders/service.go:90-94:old"]},
      {"op": "+", "text": "  older than 24 hours: close it, give the stock back", "at": ["orders/service.go:97-110"]}
    ]
  }
],
"rest": "Renamed imports and the generated client.",
"facts": [
  {"name": "<a row of the card>", "value": "+1 query every 5 minutes", "risk": "watch", "at": ["orders/expiry.go:20-31"]}
]
```

- `changes`: 1 to 8, the one that matters most first. Each is one thing a
  person can say yes or no to. Split two decisions; join edits that only make
  sense together, whatever files they are in.
- `title`: what is different now, 10 words at most. Not "refactor X" or
  "update Y": say what X does now that it did not.
- `text`: one sentence, 25 words at most: how it was before, or what it
  causes. Names of functions and files stay out unless the person needs them.
- `at`: every place that does it, across files, its tests last. `path` is the
  whole file; `path:42` or `path:42-50` are lines of the new file;
  `path:42-50:old` are removed lines by their old numbers.
- `steps`: only for a change that holds a rule: a condition, a loop, an order
  of things, a formula. 2 to 10 lines that read like a recipe, 12 words each
  at most, indented two spaces per level. `op` is `+` for what is new, `-` for
  what is gone, empty for what stays. No code. Any other change has no
  `steps`.
- `rest`: one line on what the changed lines in no change's `at` are:
  imports, renames, formatting, generated code. The app counts those lines and
  shows them to the person. Something they would want to decide on is a
  change, never `rest`.
- A `blocking` comment sits on a line in some change's `at`. The person reads
  it as your note on that change, and may overrule it: so the `summary` never
  lists or counts the findings. The comments say them.
- `facts`: the card. Every row named below, by its exact name, in that order,
  and no other. `value` is the answer in 8 words at most, a number where there
  is one; empty when the PR changes nothing there. `risk` is `none`, `watch`
  or `bad`. `at` is the lines behind it, when there are any.
