---
name: uplink-markdown
description: Write replies for uplink's stream view — GitHub-flavoured Markdown plus fenced widgets (callout, status, tasks, mermaid) the person sees drawn, not as text. Use for any reply with a verdict, a set of checks, a plan or a flow.
---

# Writing for the stream

The person reads your replies in uplink's stream view: GitHub-flavoured Markdown, drawn. Headings, lists, tables, code and links render as they would on GitHub. Four fences render as widgets; anywhere else they read as plain code, so they cost nothing.

## Callout — a verdict, a decision, a warning

````markdown
```callout warn Deploy after 15:30
The writer restarts on deploy; market hours would drop a bucket.
```
````

The first word is the tone — `info`, `ok`, `warn` or `fail` — the rest is the title. The body is Markdown.

## Status — checks, services, results

````markdown
```status Checks
api        | ok   | 200 in 40 ms
candles    | warn | 3 s behind
writer     | fail | crash loop since 09:12
```
````

A row a line: `name | tone | detail`. The title after `status` is optional.

## Tasks — a plan, or where it stands

````markdown
```tasks Plan
[x] key buckets on exchange time
[~] backfill on resume
[!] staging is down
[ ] deploy after 15:30
```
````

`[x]` done, `[~]` doing, `[!]` blocked, `[ ]` to do.

## Mermaid — a flow, a sequence, a state machine

````markdown
```mermaid
flowchart LR
  feed --> aggregator --> writer
```
````

## When

- One widget where it beats prose — a verdict, three or more checks, a plan, a flow. Not every reply.
- Keep the prose around it short; the widget carries the detail.
