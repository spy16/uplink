## The card and the chunks

The person cannot read every PR. Each draft carries a `card`, which says what
is different once the PR is live, and `chunks`, which split the diff by what
it does. Uplink checks both against the real diff and refuses a draft that
points at lines the diff does not have or leaves a changed line out.

```json
"card": {
  "headline": "Checkout holds the stock for 15 minutes before it takes payment, so two buyers cannot pay for the last item.",
  "facts": [
    {"delta": "2×", "what": "calls to inventory", "detail": "2 per checkout, was 1", "basis": "counted", "risk": "watch", "at": ["checkout.go:42-50"]},
    {"delta": "+3", "what": "endpoints", "detail": "2 public, 1 internal. One lets a user cancel anyone's hold", "basis": "counted", "risk": "bad", "at": ["holds_api.go:18-30"]},
    {"delta": "+40 ms", "what": "per checkout", "detail": "One more call, at about 40 ms each", "basis": "estimated", "risk": "none", "at": ["checkout.go:42"]}
  ],
  "reach": {"level": 3, "why": "Every checkout"},
  "undo": {"level": 1, "why": "Easy: revert the code"},
  "proof": {"level": 2, "why": "9 tests, not the expiry race"},
  "untouched": ["payments", "sign-in", "events"]
},
"chunks": [
  {
    "title": "Checkout holds stock before it takes payment",
    "why": "The order of steps changes for every buyer.",
    "level": "read",
    "at": ["checkout.go:41-54"],
    "plain": [
      {"op": "", "text": "checkout(cart)", "at": ["checkout.go:41"]},
      {"op": "+", "text": "  hold the stock for 15 minutes", "at": ["checkout.go:42"]},
      {"op": "", "text": "  charge the card", "at": ["checkout.go:46-49"]},
      {"op": "-", "text": "  take the stock", "at": ["checkout.go:47:old"]},
      {"op": "+", "text": "  confirm the hold", "at": ["checkout.go:50"]},
      {"op": "!", "text": "  nothing releases the hold if the charge fails", "at": ["checkout.go:48"]}
    ]
  },
  {"title": "Tests", "why": "None covers a hold that expires during payment.", "level": "skip", "at": ["checkout_test.go"], "plain": []}
]
```

An `at` entry is `path` for a whole file, `path:42` or `path:42-50` for lines
of the new file, `path:42-50:old` for removed lines, numbered as in the old
file. New lines take in the lines removed between them.

**Facts**, 2 to 7, the riskiest first: what someone who runs or uses the
system would notice. Load, queries, endpoints, tables, events, config that
others set, dependencies, access, a changed default or limit. Money first
where there is any: what a user pays, holds or is owed. Then what happens when
it fails, if that changes. Never line, file or test counts, and never how the
code is arranged.

- `delta` is the change in at most 12 characters: `2×`, `+3`, `−1`,
  `5 s → 30 s`, `new`, `gone`. `what` names the thing in at most 5 words.
  `detail` gives before and after, or the catch, in at most 16 words. It is
  read on a phone: cut names and paths, which `at` already gives.
- `counted` means the lines in `at` prove it. Anything else is `estimated`,
  and `detail` says what you worked it out from. A diff does not hold traffic,
  row counts or latency: never state those as counted.
- `risk` is `bad` (a finding blocks on it), `watch` or `none`.

`reach`, `undo` and `proof` are 1 to 3 with a few words: how much it affects
(3 everything), how hard it is to take back (3 cannot be undone), how much is
left unproven by tests (3 nothing covers it). `untouched` names up to 4 things
a reader would worry about that you checked the PR leaves alone.

**Chunks** are changes in behaviour, not files: one may span files, and one
file may hold several. The title is a statement of what now happens. `read`
is where a mistake would cost something, `glance` is ordinary code, `skip` is
tests, generated code, renames, moves and formatting. At most 7 that are not
`skip`, in the order that makes the change easiest to follow. A chunk's `why`
says why it matters, not what it is, in at most 14 words. A test that is
deleted, switched off or made to expect less is `glance`, never `skip`.

**Plain** is the chunk as pseudocode in plain words, 2 to 12 lines, indented
by 2 spaces, for a `read` or `glance` chunk: the real order, branches and
limits, without the plumbing. `op` is `+` new, `-` gone, empty for unchanged,
and `!` for something the code gets wrong or leaves out, which a comment also
says. A changed step is a `-` and a `+`.
