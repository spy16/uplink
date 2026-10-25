---
name: uplink-note
description: Keep a finding that will matter after this unit closes — a system fact, a gotcha, a decision with its reason, a measurement someone will need again — as an uplink note, and link it from the unit. Use the moment you learn something durable, not at the end.
---

# Keep it as a note

A closed unit moves to `closed/`, where nobody looks again; notes are what gets read.

1. Find where it belongs: `uplink note ls`, then `uplink note read <id>`. Extend an existing note before starting a new one.
2. Write it:

   ```sh
   uplink note new <title…>          # prints the id and path; uplink picks both
   uplink note add <id> <markdown…>  # appends
   ```

   For anything longer than a paragraph, edit the note file directly — the body is prose and yours. Organise `notes/` into subfolders freely — a note's id is its filename stem, so links to a moved note are repointed by the app, or now by `uplink note relink`.
3. Link it from the unit, under `## Notes`:

   ```markdown
   ## Notes

   - [candle-gap § Root cause](../../notes/market-data/candle-gap.md#root-cause)
   ```

## What makes a good note

- A fact the code cannot show: a vendor quirk, an incident and its cause, what an API actually does, a number and how it was measured.
- Headings that name the thing, so a link's `#heading` lands on exactly one section.
- No narration of how you found it. No copy of what is already in the code or the PR.
