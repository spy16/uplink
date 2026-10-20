# Spikes

## 1. Claude Code in the terminal view

**Status: passes.**

`crates/ui/src/terminal` is Uplink's own: a `Terminal` entity owns a pty running `tmux -L uplink attach -t =<session>` and an `alacritty_terminal` grid it feeds; `element.rs` paints the grid, shaping text per word and placing non-ASCII glyphs at their own column; `keys.rs` encodes keys (with xterm modifier parameters), pastes and wheel reports. `cargo run -p uplink` shows the sessions on `-L uplink` beside the attached one. Checked with synthetic keys and wheel events against `claude --remote-control` 2.1.304:

- Claude's TUI draws as in a native terminal: colours, the block-character logo, rules, prompt, cursor, tmux's status line. Nerd-font glyphs and emoji draw in the shell prompt.
- The view's grid drives the pty size: ⌘B took the pane from 122 to 150 columns and the banner took rows away; Claude reflowed both times.
- ⌘K reaches the app; typing, Ctrl-U and Enter reach Claude. GPUI resolves keybindings before the focused view's key handler, so the terminal gets every key except the ⌘ chords the app binds.
- Claude 2.1.304 runs its fullscreen TUI (alternate screen, SGR mouse reporting) even with no `tui` setting, and its docs say wheel scrolling under tmux needs `mouse on`. The view sets that on the `-L uplink` server and forwards the wheel as mouse reports: the wheel scrolls Claude's transcript, and a normal-screen pane enters tmux copy-mode and scrolls.
- ⌘W, switching sessions, and quitting each remove only the tmux client; the sessions keep running.
- GPUI draws nothing while the screen is locked: macOS reports every window occluded and the display link stops.
- Remote Control: a message sent from the phone to the attached session, and Claude's reply, appear live in the view.

Differs from what ships:

- Mouse clicks and drag-selection are not forwarded; text copy is not wired (needs OSC 52 from tmux).
- No IME or dead-key composition: keys go straight from `KeyDownEvent` to bytes.
- `tmux` is found on `PATH`, which a Finder-launched `Uplink.app` does not have; `core::spawn` with the login shell's environment fixes that in phase 2.
- `mouse on` is set when attaching; it belongs where the session is started.

## 2. The list

**Status: passes, with two things the board must do itself.**

`cargo run -p uplink-ui --example list`: a `gpui-component` `List` of 500 rows in five lane sections, rebuilt from a changed snapshot every 100 ms (20 activity lines changed, 3 rows moved between lanes, one reorder).

- A rebuild plus selection remap costs 0.1–0.2 ms; the list is virtualised, so a frame renders only the ~26 visible rows.
- Lane headers render, and a lane with no rows hides its header.
- `j`/`k`, `g`/`G` and `/` to filter work; the filter re-applies on every rebuild.
- Screenshots between rebuilds show no blank or partial frames. Flicker is a judgement for a person watching it.

What the board has to do, because the list does not:

- **Keep selection by item id.** The list selects an `IndexPath`, so a rebuild would leave it on whatever row now sits there. The spike remaps the selected id to its new path on every rebuild (no lost selection in any rebuild of the runs), and scrolls with `ScrollStrategy::Nearest` when the selected row moved, or it drifts out of view.
- **Scope letter keys away from inputs.** A `j` binding in the `List` context swallowed the `j` typed into the filter box. Bindings for bare keys use `List && !Input` (GPUI's `!` checks the whole context stack).

## 3. The watchers

**Status: passes.**

`cargo run -p uplink-ui --example watch -- <label>=<dir>=<settle_ms> …`: one `notify` watcher (FSEvents) per directory, recursive, each settling on its own quiet period. Run on two workspaces' `units/` (120 ms) and two `CLAUDE_CONFIG_DIR/projects/` (1 s), plus the live `~/.claude-home/projects/`, with probe files written by another process:

| | first event after write | settled | drawn |
| --- | --- | --- | --- |
| `units/`, 120 ms | 11–12 ms | 133–138 ms | 143–151 ms |
| `projects/`, 1 s | 11–12 ms | 1061 ms | 1069–1073 ms |

- One file write arrives as three events, so the settle must be measured from the **latest** event. Restarting a full window whenever events arrived during the last one doubled the latency (260 ms and 2.1 s).
- The live transcript directory saw 4 events in 12 s while Claude answered a prompt: transcript tails are cheap to watch.
