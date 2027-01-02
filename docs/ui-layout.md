# Uplink: screen layouts

Reference size: **1320 × 860** window. Everything is described in tokens so it works for every
frame style. Notation:

- `F.layout.panel_gap` = a key in the active `tokens/frame-<id>.toml`
- `B.rows.board_compact` = a key in `tokens/base.toml`
- `accent`, `accent.soft`, `accent.line`, `accent.glow` = the active backdrop's accent set
- "panel" = a surface drawn with `F.radius.panel`, `F.panel.border`, `F.panel.top_highlight`, `F.panel.shadow`
  and fill `B.surface.<kind>` at `F.surface_alpha.<kind>`. When `F.layout.separator = "hairline"`,
  panels have no border/shadow and adjacent panels are split by a 1px `F.panel.hairline` line instead.

---

## 0. Render stack (bottom → top)

1. **Backdrop image**: cover-fit, centred.
2. **Scrim**: full-window rect of `B.surface.scrim` at `F.scrim.base_alpha + appearance.scrim_boost`.
   If `F.scrim.bands`: add three linear gradients (top / bottom / left) per `F.scrim.band_*`, from alpha → 0 over `length`.
3. **Shell** (panels below).
4. **Overlays**: veil (`B.surface.veil`) + overlay panel (`F.radius.overlay`, `F.surface_alpha.overlay`).

No backdrop blur anywhere. Separation comes from opacity, hairline borders, the top highlight and shadow.

---

## 1. Shell (every screen)

```
┌ window ─────────────────────────────────────────────────────────────┐
│ inset                                                                │
│ ┌ sidebar ┐ gap ┌ main column ────────────────────────────────────┐ │
│ │         │     │ toolbar                     [search ⌘K]          │ │
│ │         │     ├─ gap ───────────────────────────────────────────┤ │
│ │         │     │ screen content (panels, stacked with gap)        │ │
│ │         │     │                                                  │ │
│ │         │     ├─ gap ───────────────────────────────────────────┤ │
│ │         │     │ status bar                                       │ │
│ └─────────┘     └──────────────────────────────────────────────────┘ │
└──────────────────────────────────────────────────────────────────────┘
```

- Outer padding `F.layout.window_inset`; sidebar and main column separated by `F.layout.panel_gap`.
- Main column = vertical stack with `F.layout.panel_gap` between toolbar, content and status bar.

### Sidebar (`F.layout.sidebar_width`, full height, panel, surface `sidebar`)
Padding `F.layout.sidebar_padding`. Top to bottom:

1. **Traffic lights** row (macOS, 12px dots, 8px gap), 14px below.
2. **Workspace switcher**: height 40, radius `F.radius.button`, fill `B.fill.raised`, 1px border white .07.
   Contents: 24px accent square with ink initial, workspace name (14/600), up-down chevron. 10px below.
3. **Nav items** ×4: Board ⌘1, Reviews ⌘2, Notes ⌘3, Todo ⌘4. Height `B.rows.nav_item`, radius `F.radius.control`.
   Icon 16 + label 13.5/500 + spacer + optional count badge (accent pill, ink text, e.g. Board "5" = items on you) + keycap.
   - default: text secondary .74
   - hover: `B.fill.hover`
   - active, `F.layout.nav_active = "fill"`: `B.fill.raised` + white text + accent icon
   - active, `"edge_bar"`: same fill, square, plus 2px accent bar on the left edge
4. **"PINNED"** label (`B.type.label`), 16px above.
5. **Pinned units**, control first: height `B.rows.pinned_item`, icon + title + a breathing dot while its agent is
   mid-turn. An emoji that starts the title (`# 🤖 Eve`) is the icon, here, in the rail and for its todos (§12);
   without one, control has a radio tower and the rest a folder. It opens the unit's page.

### Toolbar
- `F.layout.toolbar_mode = "floating"`: no panel. Title + subtitle sit on the art over the top scrim band,
  `text.chrome` with `chrome_text_shadow`. Height `F.layout.toolbar_height`.
- `"panel"`: a panel (surface `toolbar`) of height `F.layout.toolbar_height`.
- Title size `F.layout.toolbar_title_size`. Subtitle `B.type.meta` (or `mono_meta` for paths/slugs).
  `toolbar_title_layout`: `stacked` = subtitle under the title; `inline` = subtitle after the title, baseline aligned.
- Subtitle on list screens = counts with 8px status dots, e.g. `● 5 on you  ● 1 working  ● 1 owed`.
- Right: **search field** `F.layout.search_width × search_height`, radius `F.radius.button`,
  fill `#05060B` @ .70, border white .09, search icon, placeholder "Search or run…", keycap ⌘K. Focused: see `B.focus.field`.

### Status bar (panel, surface `hint_bar`, height `F.layout.hint_bar_height`), on every screen
Left-aligned groups `[keycap(s)] Label` with 20px between groups; spacer; each plugin's `UiPlugin::status` (a spinner for work under way, else a dot; a click opens its route); `⌘K Commands` right-aligned.
Slack says how its connection is: `Slack` (ok), `connecting` and `reading what it missed` (a spinner), or why it is
down (danger). Git sync says when it last ran, or in warn that changes have waited for 3 days.
Hints are listed per screen below. When `separator = "hairline"` it gets a top hairline instead of a gap.

---

## 2. Board

Toolbar: "Board", subtitle counts (on you / working / owed).
Content: one list of **lane panels**, every unit a row of the same shape: **Focus**, **On deck**,
**Owed**, **Deferred**. Empty lanes are hidden. A unit whose agent is mid-turn stays in the lane it will be in
when the turn ends, last in it, its blip hopping; `⌘⇧J` and the switcher skip it. `[appearance.board]`:

```toml
[appearance.board]
preview = false    # true: the selected unit, 420 wide, right of the list (see Preview below)
group = "lane"     # age: On deck split into over a week · 1 to 7 days · today
```

**Focus** holds up to 5 units pinned with P (or `uplink week <slug>`), in their own lane's tile; pins end
on Monday 00:00 local.

**Lane header**: padding 11/16/7/18. 8px dot in `B.lane.*` with a 10px glow of the same colour, name (`B.type.section`),
count chip (mono 11, fill white .07, radius 7).

**On deck** is one list, newest first, read like an inbox: a unit that changed since you last opened it is
unread, on a `fill.raised` ground with a semibold title; the rest are quiet. The toolbar's right holds its
filters as chips with counts: All · Unread · @you · @agent (F cycles them). The board lists units only: the
`reviews.stats` bar slot counts reviews, and a todo that failed is a red badge on Todo (§12).

**Row**: column gap 12, inside the lane with 6px side inset and 2px between rows, radius `F.radius.control`:

| col | width | content |
|---|---|---|
| owner | 34 (22 compact) | the unit's blip, with a person badge when a person's move is next |
| text | 1fr | title (`row_title`, ellipsis) over context (`meta`, secondary, ellipsis) |
| mark | auto | the next task's mark as a pill, when it has one |
| side | auto | progress as 10 blocks over the age (mono, "12h", "in 13h"); a selected row's age leads with an accent ↵ keycap |

- **Blip**: the unit's creature. A closed curve of 5–7 points around the centre, radii, hue and face seeded from the
  slug, so a unit looks the same everywhere. Gradient from the hue (s .8, l .64) to hue + 55° (s .7, l .46); two googly
  eyes and one of five mouths (smile, oh, flat, wavy, grin). A unit whose agent is mid-turn morphs, hops, spins its
  pupils and glows with a `status.working` outline.
  Deferred at .5 opacity.
- **Badge** (bottom right, .55 of the tile): a head-and-shoulders silhouette when the next move is a person's,
  in `lane.your_turn` for you, a hue from the name for anyone else. Asking: a `status.warn` "?" at the top right.
  An unread row has an 8px accent dot at the top right.
- **Owner** colours (ring and blocks): you `lane.your_turn` · agent `owner_tag.agent` · a person `status.owed` ·
  asking `status.warn` · deferred `status.deferred`.
- **Blocks** fill in the owner's colour, `status.ok` when every task is done, the stale colour when stale.
- **Title**: semibold on an unread row; primary .74 on a read unit and on a deferred row.
- **Context**: the next task, or
  "Waiting on your answer" in warn while its agent asks. Other lanes: what the agent is doing, who it waits on,
  why it is deferred.
- **Mark** pills: Urgent `status.danger` · Blocked `status.warn` · To review `status.owed` · Ready to merge
  `status.ok` · Deploy pending `status.working`, each on its tint. An agent sets one with
  `uplink task mark <slug> <n> <mark>`; ticking the task ends it.
- **Comfortable** (`B.rows.board_comfortable`): title over context.
  **Compact** (`B.rows.board_compact`): context inline after title, title max 50% width, blocks beside the age.
- The subtitle counts the new rows ("2 new").
- **Stale / rotting**: a row on you or owed untouched 2 / 5 days: the age and the blocks in `status.warn` /
  `status.danger`.

**Preview** (`preview = true`), 420 wide: a banner in the colour of whose move it is (a 135° gradient to a hue
.08 on), white text: the unit's blip (52) beside the state ("Agent stopped", "Your turn"), the title, pills (done / total, open tasks for
the agent and for you, open PRs) and a progress bar. Under it: **Summary**, one or two sentences built from the
state and the open tasks; **Pull requests**, at most 4, open → draft → merged → closed and the README's order
within each, each a card that opens the PR on a click or its number key (1–4); **Up next**, the first 3 open tasks, each
led by an 18px avatar (the blip for the agent, the silhouette for a person, with the name for anyone but you).
- States: default · hover (`fill.hover`) · selected+focused (`B.selection`) · selected+unfocused (`selection.inactive_*`).
- Hints: `↵ Open · J K Move · P Focus · ⇧F Focus only · 1–4 Open PR · F Filter · D Defer · T Add task · S Start agent · X Close · ⌘N New unit · ⌘⇧J Next on you · ⌘K Commands`.

## 3. Command palette (overlay on any screen; ⌘K)

- Veil over the whole window, then the overlay panel **640 wide**, horizontally centred, top **92**.
- **Query row** 58 high, bottom hairline: 20px accent search icon, input (17/400, caret colour accent), `esc` keycap.
- **Groups**: label row (`B.type.label`, padding 12/20/6) with optional context text after the label
  (e.g. "This unit  Rotate the staging API keys").
- **Item** height 36, 8px side margin, radius `F.radius.control`: icon (secondary; accent when selected), label, right side =
  shortcut keycaps OR a lane tag (8px dot + lane name, 11.5 secondary) for "Open" items.
  Selected: `accent.soft` fill + 1px inset `accent.line`; its shortcut keycap turns accent/ink.
- Groups shown: **This unit** (Start or resume agent ⌘↵, Add task… T, Defer… D, Bring back now, Stop agent, Close… X),
  **Units** (New unit… ⌘N, Next on you ⌘⇧J), **Open** (every board item).
- **Footer** 42 high, top hairline, fill white .02: `↑ ↓ Move · ↵ Run` … `esc Close`.

## 4. Reviews list

Toolbar: "Reviews", subtitle `● 2 ready  ● 2 need you  ● 26 pre-reviewing`.
Content: three section panels (same header style as lanes), with an optional right-aligned label in the header
("every rule passed", "checking against your rules").

Row grid: `24 tile | 1fr text | 92 repo#n (mono, right) | 96 diff (mono, right; +green −red)`.

- **Ready to approve** (`B.rows.review`): title + meta line of ✓ rule names in ok green (12px check + name each),
  `·`, optional "1 comment", `·`, design-doc chip (doc icon + `file.md · part 19/20`).
- **Needs you** (`B.rows.review`): meta = `always mine` pill (lock icon, `B.always_mine` colours) if any,
  ✕ failed rule names in warn, "4 pass", "2 comments", `·`, AI TL;DR in secondary (ellipsis).
- **Pre-reviewing** (`B.rows.review_queued`, one line): small clock tile in working tint, title then
  "queued · by <author>" inline. Show as many as fit, then a footer row: 120×4 progress bar (working) + "N more queued".
- Selection as Board. Hints: `↵ Open · J K Move · A Approve · R Review again · ⇧R Review all · ⌘K Commands`.

## 5. Review page

Toolbar: the first PR's title (`+N` for the rest), subtitle `<review id> · N PRs · new commits on <pr> since the draft`
(mono for ids). While something is on its way, the toolbar's right holds a spinner and `Approving feed#864…` in working.
Content: **two columns**, gap `panel_gap`: left = PR strip over the tabs panel (1fr), right = **verdict panel 300 wide**.

**PR strip** (panel, padding 8): a 34px row per PR, the focused one on `accent.soft` with a 2px accent bar.
22px state tile · `repo#n` mono · title · kind pills · `+a −d` · checks · merge verdict · state, right-aligned
(`With the author · 3/4 kept`). A row whose PR has something under way, or whose session owes a draft, swaps the
tile for a spinner and says it in working: `Submitting…`, `Reviewing`, `Redrafting · asked 4m ago`.

**Tabs panel** (padding 14/18/16): segmented `Summary | Comments N | Session` (3px padding, 26 high segments; N is
the comment count, the Session segment carries a 12px spinner while the session owes a draft) with the tab's aside
on the right in secondary 12.

- **Summary**: your note in an inset, then per PR: heading (`repo#n` mono, accent when focused, + title in
  `heading`), kind pills, the review body in an inset, the overview as markdown. Hairline between PRs.
- **Comments**: per PR the same heading, then **comment cards** (`B.fill.inset_card`, radius `F.radius.button`,
  padding 12/14): header = keep checkbox (18px, accent when kept) · **PR pill** (`repo#n`; accent on `accent.soft`
  for the focused PR, secondary on raised for the others; only on a review of several PRs) · `path/file.go:88`
  mono · tag right (`blocking` = danger tint, `nit` = raised). Body indented 28px. **Code excerpt** indented 28px:
  `B.surface.terminal` @ .86, mono, 44px line-number gutter; commented line = `accent.soft` fill + 2px accent bar +
  accent line number.
  - Focused comment (J/K): border `accent.line` + 3px `accent.glow` ring. Dropped comment: whole card at 55%
    opacity, stays in place.
- **Session**: the review's session, as a stream or its terminal (see §11).

**Verdict panel** (padding 18), about the focused PR: 40px state tile (a spinner while under way) →
`Acts on` + PR pill, and `2 of 3` at the right on a review of several → title (`heading`) → one-line reason
(12.5/1.5 secondary) → 3px indeterminate bar while under way → stats (34px rows, hairlines: Round, Open threads,
Drafted) → the last failure, if any → buttons (38 high, radius `F.radius.button`, keycap right) → under a hairline,
`Submit all · N PRs ⇧S` with the PRs it submits named below, when two or more drafts wait.

Every button names what it acts on, and the submit button says what it will send:

| state | icon / colour | title | buttons, first is primary (accent) |
|---|---|---|---|
| reviewing | spinner, working | Reviewing | Open feed#864 on GitHub O (none primary) |
| clean draft | check, ok | Draft: looks good | Approve feed#864 A · Submit review · feed#864 S · Amend feed#864 M · Review feed#864 again R · Open… O |
| blocking draft | ! circle, warn | Draft: needs changes | Request changes · feed#864 S · Approve… A · Amend… M · Review… again R · Open… O |
| redrafting | spinner, working | Redrafting | as a blocking draft, none primary; the label follows the old draft |
| with the author | clock, owed | With the author | Open… O · Review… again R · Approve… A (none primary) |

**Under way.** S, ⇧S and A go to GitHub; M and R go to the session. From the key press until it ends:
the acting button becomes a busy button (working tint and border, label `Approving feed#864…`, a spinner where the
keycap was), every other acting button is at 40% and dead, the PR's strip row and the verdict tile spin, the
title reads the same as the button, and the toolbar says it. Keep/drop, edit and stop watching wait too.
It ends in a toast (`Approved feed#864`) or, on failure, in a danger-tinted inset over the buttons
(`Approve failed · feed#864` + GitHub's words) that stays until the next action. After M or R the PR is
**redrafting** until the session hands over a new draft.

Hints: `S Submit feed#864 · ⇧S Submit all · 3 PRs · A Approve feed#864 · M Amend · E Edit · 1 2 3 Tabs · [ ] PRs ·
J K Comments · Space Keep/drop · R Again · X Stop watching · O GitHub · ⌘K Commands`. ⇧S shows when two or more
drafts wait, `[ ]` on a review of several PRs.

## 6. Notes

Toolbar: "Notes", subtitle "2 notes · saved". Content: **list panel 276 wide** + **document panel** (flex 1, surface `reading`).

- List: header (label "NOTES" + count chip + `N` keycap). Items padded 10/12, radius `F.radius.control`: doc icon + title (13.5/500)
  + optional first-line snippet (12/1.45 secondary). Selected = `B.selection`. While editing, the list selection shows `inactive`.
- Document bar 48 high, bottom hairline: breadcrumb `notes / <b>Title</b>` · spacer · state ("✓ saved" or accent dot "editing")
  · segmented control **Preview | Markdown** (3px padding, 24 high segments) · `⌘E` keycap.
- **Preview**: prose column max 620, centred, 44 top padding. H1 = `display` 31, H2 18/600, body `prose`,
  bullets = 5px accent dots, inline code mono 13.5 on white .08, code block = terminal surface radius 12 padding 16/20 mono 14/1.7,
  blockquote = white .035 block radius 12 with an accent quote glyph (no left rule).
- **Editor** (Markdown): document panel gets the focus ring (`accent.line` border + `accent.glow`). Mono `editor` 14.5/27, column max 660.
  Markers (`#`, `**`, `` ` ``, `>`, fences) in `syntax.md_marker`; headings accent; bold white; inline code `syntax.md_code`.
  Current line = white .045 band; 2px accent caret with a soft glow. Footer 34: `Ln 15, Col 38 · 58 words` … `markdown`.
- Hints: `J K Move · ↵ Edit · esc Back to list · ⌘E Preview · N New · O Open in app · ⌘K Commands`.

## 8. Unit page

Toolbar: a dot, then the unit title. The dot's colour is whose turn it is (working blue, your turn or asking warn,
owed, deferred); it breathes while the agent runs. At the right: a 26px progress ring (accent over the empty pip
colour, the percentage inside) and "started 3d ago".
Content: the **tabbed pane**. No right sidebar.

- **Tab bar** (`F.layout.tab_bar_height`, bottom hairline): **Agent ⌃1 · Shell ⌃2**. The brief, the
  unit's README in full, shows in the side pane. Each tab: 14px icon, label, extra (Agent = 6px state dot), small keycap.
  - `tab_style = "pill"`: 30-high rounded tabs (`F.radius.button`); active = white .08 fill + 2px accent underline + accent icon.
  - `"segment"`: full-height cells divided by hairlines; active = terminal-coloured fill + 2px accent line on top.
  - Right side meta (mono 12, tertiary): Agent → "agent stopped · 120×38"; Shell → folder icon (accent) + cwd + grid size.
- **Agent**: the session as a **stream** or its **terminal** (see §11). When the agent is not running:
  its conversation stays readable, with "The agent is not running. A message starts it again." and **Resume agent ⌘↵**
  over the composer. With no conversation: a centred message + accent **Start agent ⌘↵** (38 high, accent glow + 4px
  accent.soft ring).
- **Shell**: a terminal grid that **starts with cwd = the unit's folder**. Prompt `ws-cli/<unit> ❯` (dir in accent, ❯ ok green),
  block caret in accent. The cwd is also shown in the tab bar meta.
- Tab shortcuts are **Control+1/2** (no ⌘[ ] combos on this page).

## 9. Prompt (small modal over any screen)

- Veil, then overlay panel **600 wide**, centred horizontally, top **236**, padding 18/18/14.
- Header: 28px icon tile (accent.soft / accent icon) · title 15/600 ("Send to control") · spacer · `esc` keycap.
- Field 46 high, radius `F.radius.button`, fill `#05060B` @ .80, **always focused**: 1.5px accent border + 4px `accent.soft` ring,
  input 15/400, caret accent, placeholder "Say it; control decides where it belongs".
- Footer row: `↵ Done · esc Cancel`.

---

## 10. Interaction states (all screens)

| state | treatment |
|---|---|
| hover | `B.fill.hover` |
| selected (list has focus) | `accent.soft` fill, 1px `accent.line`, 3px `accent.glow` outer ring, accent kind icon, ↵ keycap |
| selected (list not focused, e.g. palette open) | white .07 fill, white .10 border, no ring |
| keyboard focus on a control | 2px accent ring with 2px surface-coloured offset |
| focused text field | 1.5px accent border + 4px `accent.soft` ring |
| disabled / dropped | 55% opacity, layout unchanged |

Only one place looks "live" at a time: the focused pane carries the accent; everything else falls back to neutral.

## 11. Agent sessions

A unit's Agent tab, control and a review's Session tab show a Claude session the same way: as a **stream**
drawn from its transcript, or as its **terminal**. Both stay attached; `⌘T` or the **Stream | Terminal**
segments at the right of the unit's tab bar (`surface.well`, `⌘T` keycap) flip between them. A session opens on
the stream unless `[agent] stream = false`, which leaves only the terminal. Codex sessions have only the terminal.

The grid is `base.toml [stream]`: column `measure` 720 with `pad_x` 24 each side, a `gutter` of 20 for step
glyphs, `turn_gap` 20 between messages, `block_gap` 12 after a run of steps, step rows `row` 24 high with 2
between them. Type is `stream` (14 / 22) in the system font; code is SF Mono.

The width is the person's to change, here and in notes alike: ⌘⇧. and ⌘⇧, step it by 80 between 360 and 1600, and
either edge of the column drags (a 2px accent line under the pointer); a double click on it goes back to the usual.

- Surface `reading`, pinned to the bottom while it grows. A vertical scrollbar; scrolled up, a **Latest ⌘↓**
  pill floats over the bottom edge.
- **You**: right-aligned bubble, max 85%, `fill.raised`, no border, radius `F.radius.panel`.
- **Claude**: GitHub-flavoured Markdown in the palette's colours: links `accent`, code in `surface.well` with the
  palette's `[syntax]`, its language and a copy button at its top right, inline code on `fill.raised`, a path to a
  file that exists as a link (a page or a picture of the workspace opens in the side pane, the rest in its app), headings H1 `heading` size, H2 between, H3+ body size, all
  600. Fenced `callout`, `status`, `tasks` and `mermaid` blocks are drawn as widgets (the `uplink-markdown`
  skill teaches agents them): one card style, `fill.inset_card`, no border, no row rules; a callout is tinted
  by its tone, `info` neutral.
- **Steps** (thinking and tool calls) are rows: glyph in the gutter, then tertiary `meta` text, primary on hover.
  - Thinking: brain glyph, "Thinking"; opens to the text in secondary `body`.
  - Tool: its icon (a danger × when it failed), name, its most telling argument in mono, and `+n −m` for an
    edit. On hover a copy button for the command or the path. No mark on success. Open, under the gutter: Bash's command, an edit as a line diff with 3 lines of
    context (− danger, + ok on 10% tints, `⋯` between hunks), and the output in a well. Output past
    `clamp_lines` (diffs past twice that) folds behind **Show all · n more lines**. A todo list shows its items
    always.
  - A finished run of steps between two messages folds to one row: chevron, "n steps", tool names, failures.
- **Note**: a slash command, a compaction or an interruption — tertiary meta after an 18px rule.
- **Activity**, one bar above the dock while anything runs, a `row` each: the turn (tertiary spinner, what it is
  doing — "Thinking", "Running Bash · …" — breathing between 50% and 100%, time since the turn started, and
  `⌃C stop` at the right); each
  subagent at work (bot glyph, description, its latest tool call, time running; a subagent is at work while its
  `subagents/<id>.meta.json` has no `finished` and its log moved in the last 10 minutes); each message Claude has
  queued ("Queued" and its first line) until the transcript says it was taken.
- **Question**: what Claude asks is an entry like the rest, a card with a hairline border where it was asked, and
  scrolls with the text: what led to it is read above it. Each question's options are rows (radio, or checkbox for
  several), **Answer** sends the picks as the dialog's keys. While it is open the activity bar says "Waiting for your
  answer" and the pill says **Claude asks ⌘↓**. Answered, it is a step.
- **Dock**, above the composer, for the other things Claude waits on: a card, hairline border, its title primary with a
  tone-coloured icon.
  - a permission prompt (a unit whose hooks say it is asking, while the pane has the dialog): the dialog as the
    pane has it, scrolling past 280px, **Allow ⌘↵** (presses 1) and **Deny ⌘.** (Esc). A prompt that changed since
    it was drawn is not answered.
  - a question Claude asks before it starts, such as whether to trust a new folder: the dialog, with a button for
    each of its answers; ⌘↵ and ⌘. press the one that goes on and the one that does not.
  - All have **Answer in terminal ⌘T** at the right.
- **Composer**: a field on the column, `surface.well`, hairline border, radius `F.radius.panel`; focused, an
  `accent.line` border and a 4px `accent.soft` ring. It grows to 10 lines; an image button and a
  round send button (accent when there is something to send) sit at its right. Images pasted (⌘V), dropped or
  chosen show as 56px thumbnails with a remove ×; each is sent as its own pasted path, which Claude Code attaches.
  ↵ sends (as a paste, so it queues while Claude works); the text stays in the field until the send succeeds.
  Your images show above your bubble, 220 high at most.
- **Keys**: ⌃C stops the turn under way (it is sent to the session, as in Claude Code), or clears the composer
  when no turn runs; PgUp / PgDn scroll a page; ⌥↑ / ⌥↓ go to your previous / next message; ⌘↓ (composer empty) back to
  the latest.
- **States**: "Reading the session…" until the transcript is found; "Nothing said yet. Write below to start."
  when it is empty.

## 12. Todo

Everything with a time: the person's todos, what an agent is to be told, what the system is to run.

Toolbar: "Todo", subtitle `● 5 in units  ● 2 overdue  ● 4 now  ● 11 later` (owed, danger, accent, tertiary; overdue
counts what failed).
At the right: in the timeline its range with `− +` keycaps, the segmented **All | Mine** with an `M` keycap, the
segmented **List | Timeline** with `V` (3px padding, 24 high segments). Mine keeps the person's, and what failed.
The view, range and filter last used are the ones the screen opens on. Sidebar: Todo, badge = the person's overdue
and now plus what failed, red while anything is overdue or failed.
Content: the **todos panel** (flex 1) over the **log panel**. Both views draw the same rows in the order they come;
the selection stays on its todo across the toggle.

**Whose it is** is the row's first 18px, in both views and the log:

| whose | sign | title |
|---|---|---|
| the person's | a checkbox, the only thing that can be ticked | `text.primary` |
| an agent's | its unit's creature from the board, still | `text.secondary` |
| the system's | a terminal icon | `text.secondary` |

**List.** Labelled groups: **Overdue** (danger dot; also a one-off that failed) and **Now** (accent dot) in
`section`, then the units' tasks, then Later today · Tomorrow · This week · Later as quiet labels.

**The units' tasks.** Every open `@you` task of every open unit, under quiet labels by what it asks: To decide · To
merge · To review · To ship · Other tasks, and folded, After someone else's step. A row: the unit's creature, the task
in `row_title`, its mark's pill, an external-link icon for a PR it names, and at the right the unit's slug as a mono
chip. The detail has the unit's title, `Then the agent: …` when the next step is its own, the task in full, and its
answers as buttons: each way the task names (`1`–`9`), Yes `Y` and No `N`, **Answer…** `R`, **Done** `Space`. What was
answered leaves the list; for 5 seconds a line over the detail (`accent.soft`) says `Telling billing  SQLite` with
**Undo ⌘Z**, and only then the agent hears it. Not in the timeline: a task has no time.

Row 40 high, padding 10, gap 12: `18 whose | 1fr title and what it is about | when (mono, right)`.

- **Title** `row_title`: semibold with a `high` pill (`status.warn` on its tint) at high priority.
- **About**, after the title: an eye (review) or a bubble (answer) and who asked as an owner chip, the unit's slug
  as a mono chip on `fill.raised`, an external-link icon for a link, and for a repeating one a repeat icon with its
  words, `every Fri 17:00` (tertiary).
- **When**: its next time. `by 16:06`, `17:00 – 20:00`, `tomorrow 09:00`; `1h late` in danger once the person's is
  overdue.
- **Failed**: the last line of its output after the title and `failed 5m ago` as its when, both danger.

**Timeline.** An axis 30 high over the rows (mono, tertiary; a date at midnight, else the hour; the time now in
accent), tick hairlines and a 2px `accent.line` now line under them. Now sits a thirteenth of the way in; the range is
12 hours · 24 hours (the usual) · 3 days · 7 days · 30 days ahead. No group headers.

Row 46 high: whose, title, about and when sit on an 8px lane, and start where its mark does. A repeating one
shows the icon alone.

| todo | in its lane |
|---|---|
| the person's, `after` and `before` | a 6px bar from one to the other |
| no `after`, or one that has passed | from now, in accent: it can be done |
| `after` alone | to the end of that day |
| neither | fades out a tenth of the window on |
| starts later | `text.tertiary` |
| overdue | danger, from when it became late to now; the title stays at now |
| runs past an edge | cut square there |
| an agent's or the system's | an 8px point at its time, `text.secondary`; danger when it failed |
| a repeating one's later times | 4px points, tertiary at 45%; more than 48 in view, one 2px line to the right edge |
| starts past the right edge | nothing; the row ends at the right edge with a → |

**Detail**, at the foot of the todos panel, for the selected todo. A line 34 high: whose, then `Tells billing`,
`Runs in notes`, or `Yours` with who asked, when it was added and its link; a repeat's words at the right. Under
it, for an agent's or the system's, the whole message (`body`) or command (`code`), at most 860 wide, as tall as
its text up to 240, then scrolling.

**Log**, its own panel, one line 38 high when shut: chevron, "Log", `13 this week`, `1 failed in the last day`
(danger), the latest entry (tertiary), an `L` keycap. L or a click opens it and gives it the keys; L again gives
them back. Open, 236 high under the line: entries (30 high: whose, title, what happened in its colour, the last
line of output, how long ago) scrolling at the left, and the selected entry's time, message or command and whole
output at the right 40%, on `surface.well`.

- **Add** (A, or ⌘K → *Add todo…*): the prompt (§9) with one line and under it what was understood:
  `Digest · every weekday 09:30 · first tomorrow 09:30 · runs uplink slack notify`, or in warn what is wrong with it:
  `No open unit billin`. **When** (T) is the same for the selected todo's times: `after 5pm by 8pm`,
  `every friday 5pm`, or `clear`.
- **Empty**: centred, a 44px accent tile, "Nothing to do", `Press A and say it in a line…`, and the three kinds
  each with its sign and a line to type. With Mine on and nothing of the person's: one line naming `M`.

| key | on a todo | in the log |
|---|---|---|
| `J` `K` `G` `⇧G` | move | move |
| `Space` | tick the person's; dismiss one that failed; else a toast naming `R` and `⌘⌫` | put back one done or deleted |
| `A` | add | add |
| `T` | when, and how often | |
| `P` | priority | |
| `R` | do an agent's or the system's now; on a unit's task, answer in words | |
| `1`–`9` `Y` `N` | answer a unit's task | |
| `⌘Z` | take back an answer no agent has heard yet | take it back |
| `↵` | its unit | its unit |
| `O` | its link | |
| `⌘⌫` | delete | |
| `M` | only mine | only mine |
| `V` · `−` `+` | list or timeline · its range | the same |
| `L` | open the log | shut it |

---

## 13. Release train

What merged and is on its way, a line each. It shows; no key or button acts on a release.

Toolbar: "Release train", subtitle `● 1 bad  ● 1 waiting for you  ● 2 on the way  ● 1 monitored` (danger, owed, accent,
ok; none that is 0). At the right, while prod is shut, a lock and `Market open: prod is shut until 15:30` in danger;
the time (`B.type.heading`); an `R` keycap, a spinner while GitHub is asked. Sidebar: Release train (tram), badge = the
ones waiting for the person and the bad ones, red while there is a bad one.
Content: the **train panel** (flex 1) over the **history panel**.

- **Heads**, 34 high: the names of the workspace's steps, then Monitoring, `meta` in tertiary over their stops.
- **Row**, 60 high: the unit's sign (22); in 30% `feed 2.14.0` semibold and what changes in secondary, under it
  `next: prod · acme/deploy#141`; the track (flex 1); in 148 how it stands, right aligned, over for how long. Bad ones come
  first, then those waiting for the person, then the newest.
- **Track**: a 3px line through the stops, accent as far as the release came. Stops 18 wide: done = accent disc with a
  check, running = spinner, waiting = owed ring in a 28 halo, failed = danger disc with a ×, next = accent ring, ahead =
  faint ring, skipped = the line alone. Monitoring = a ring that fills in ok over its length, a danger × after a bad check.
- **Barrier** while prod is shut: danger stripes 7 wide in front of that stop, for each release not past it.
- **Detail**, at the foot for the selected release: its steps with their times, links and notes; beside them until when it
  is monitored, for what, and what each check found.
- **Folded** under the rows: `Merged, on no release` (the last 7 days) and `Not merged yet`, the PRs of open units.
- **History**: one line with the latest; open, 260 high, a section per day, beside the selected one's steps and checks. The
  detail above makes room for it.
- **Empty**: the tram tile, `Nothing is on its way`, and who puts a release here.

Keys: `J` `K` move, `↵` its unit, `O` its latest link on GitHub, `R` ask GitHub now, `H` the history and back.
