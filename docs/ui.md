# The look

A plain window or your own images, with solid rounded panels over it, light or dark. The
tokens ship in `crates/ui/assets/appearance/`: `base.toml` and a
`frame-*.toml` for shapes, `palette-dark.toml` or `palette-light.toml` for
every colour (its `[panel]` lands on the frame's). Every number and colour a
view uses comes from them. `docs/ui-layout.md` is the
screen-by-screen spec, written against those tokens.

## Config

In `~/.uplink/config.toml` only (a workspace's config may not set it). Read
when the app starts.

```toml
hotkey = "cmd-ctrl-u"     # shows Uplink from any app, or hides it when in front; off when unset
                          # the menu bar icon does the same; hidden, Uplink leaves the Dock and ⌘Tab

[appearance]
# theme = "nord"          # below; its keys under any set here
frame = "solid"           # solid | tight | rounded | flush | rail | float | float-bottom | zen | glass | cockpit | dock
# mode = "dark"           # light | dark; the system's when unset. ⌘⇧L or the sidebar's sun flips it until restart
# backdrop = "~/Pictures/x" # a folder of images, an image, or "#RRGGBB"; a plain window without one
# accent = "#FFC86B"      # over the backdrop's; required with images of your own
# rotate_minutes = 30     # a folder turns over this often; 0 keeps one. ⌘K "Next backdrop" too
density = "comfortable"   # comfortable | compact: board and reviews rows
board = { preview = false, group = "lane" }   # see ui-layout.md § Board
scrim_boost = 0.0         # -0.10 .. +0.40, darkens the art under everything
# terminal_font_size = 16 # px, every terminal pane; 13 when unset
# font = "Geist"          # when installed; SF Pro when unset
# mono = "Geist Mono"     # when installed; SF Mono, then Menlo, when unset
```

### Themes

`theme` names one of `uplink-dark`, `uplink-light`, `tokyo-night`, `catppuccin-mocha`,
`catppuccin-latte`, `nord`, `dracula`, `gruvbox-dark`, `rose-pine`, `one-dark`,
`solarized-light`, `github-light`, or a `~/.uplink/themes/<id>.toml` of your own. A
theme fixes the mode, so ⌘⇧L and the sun are off under one.

A theme file is `[appearance]` keys plus overrides, and `[appearance]` in config may
set the same tables to adjust a theme:

```toml
name = "Nord"
mode = "dark"
backdrop = "#242933"      # any backdrop value
accent = "#88C0D0"
ink = "#2E3440"           # text on accent fills
frame = "tight"

[colors.surface]          # any key of palette-dark.toml / palette-light.toml
card = "#2E3440"

[layout]                  # any key of a frame's [layout], and:
panel_gap = 4
sidebar = "rail"          # full | rail (icons only) | float (a centred pill of icons)
sidebar_side = "right"    # left | right | bottom (float only: a row mid status bar)
sidebar_panel = false     # on the backdrop, no panel
toolbar = { show = true, panel = false, items = ["title", "spacer", "status"] }
status_bar = { position = "bottom", panel = true, items = ["hints", "spacer", "plugins", "palette"] }

[radius]
panel = 10

[terminal]
foreground = "#ECEFF4"
ansi = ["#3B4252", …]     # 16: ANSI 0–7, then the bright ones
```

A bar's `items` are slots, left to right: `title` (the screen's title and subtitle),
`status` (the screen's own), `hints` (its keys), `workspace`, `plugins` (what every
plugin has under way), `plugin:<id>` (one plugin's: `units`, `reviews`, `todo`,
`notes`, `control`, `slack`, `sync`, `releases`), `<id>.<slot>` (a slot a plugin draws: `reviews.stats` is drafts on
you, PRs being reviewed, PRs with their authors, and the review loop), `palette` (⌘K), `mode`
(light/dark, off under a theme) and `spacer`. Any slot goes in either bar. `position = "top"` puts the status bar under
the toolbar.

Under a theme, Claude sessions Uplink starts use Claude's `dark-ansi` or `light-ansi` theme
for the theme's mode, so the TUI draws with the theme's terminal colours.

⌘K → *Theme: …* sets `theme` under `[appearance]` in `~/.uplink/config.toml`, the rest of the
file as it was. Uplink reloads the look within a second of a change to `~/.uplink/config.toml` or a file in
`~/.uplink/themes/`. A running Claude session keeps its colours until it restarts.

## Code

- `appearance.rs`: the tokens as types, and the `Appearance` global
  (`appearance::get(cx)`).
- `widgets.rs`: panel, stack, keycap, hint, tile, button, checkbox, pill,
  mark, owner, switch, live dot, and for work under way: spinner, spinner
  tile, busy button.
- `list.rs`: sections as panels, labelled groups of rows in one, rows with
  the selection treatment.
- `shell.rs`: backdrop, scrim, sidebar, toolbar, status bar.
- `stream/`: an agent session as a conversation from its transcript (`mod.rs`),
  the fence widgets (`fences.rs`), and `AgentPane`, the stream and the
  terminal with ⌘T between them (`pane.rs`). The transcript is read in
  `uplink_core::transcript`.

`surface.terminal` is the terminal panes' background, and follows the mode
with them; `surface.well` is an inset well (code excerpts, fields).

Frame styles differ by the enums in `[layout]` (`separator`, `nav_active`,
`toolbar_mode`, `toolbar_title_layout`, `tab_style`); branch on those, never on
the frame's id.

## Where the app departs from the spec

- **Floating toolbar title.** It has no text shadow, because GPUI cannot
  draw one. The scrim band carries it.
- **Toolbar.** It has no search field; ⌘K opens the palette.
- **Browser pane.** ⌘⇧B shows a web view at the window's right, one per
  workspace, showing only that workspace's files; web links open in the
  browser. Drag its left edge to resize it. On a unit it shows the unit's
  brief, its README in full, and follows you from unit to unit until you open
  another page. Off a unit it hides, unless a file was opened in it on that
  screen. In ⌘K, `@` lists the unit's pages (its `.html` files), its
  Brief, artifacts, Markdown files and PRs; ↵ opens a file in
  the pane, a URL in the browser. A page reloads when its file changes and
  calls uplink through `window.uplink` (the `uplink-page` skill). The view
  draws above GPUI: it hides while an overlay is open, and it covers any toast
  below it.
- **Pre-reviewing.** Every queued PR is listed; the list has no "N more
  queued" footer.
- **Data the app does not have.** Design-doc chips, avatar images,
  stdout/stderr columns in job output and the palette's group context are
  left out.
