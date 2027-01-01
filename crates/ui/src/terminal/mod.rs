//! A terminal: a pty running a command (usually `tmux attach`), an
//! `alacritty_terminal` grid it feeds, and the element that paints the grid.
//!
//! Dropping a [`Terminal`] kills the command; for an attach that is only the
//! client, so the session and the agent in it carry on.

pub mod element;
pub mod keys;
pub mod palette;

use std::io::{Read, Write};
use std::path::Path;
use std::sync::mpsc;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor, Rgb};
use anyhow::Result;
use gpui::{
    App, ClipboardItem, Context, Entity, ExternalPaths, FocusHandle, KeyBinding, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NoAction, Pixels, Point, Rgba,
    ScrollDelta, ScrollWheelEvent, Size, Task, TouchPhase, Window, div, point, prelude::*, px,
    size,
};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

use element::TerminalElement;
use palette::Palette;

const READ_CHUNK: usize = 64 * 1024;
/// Keys gpui-kit binds window-wide (to move focus) that a terminal's
/// program needs: completion, and ⇧Tab in agents.
const PROGRAM_KEYS: [&str; 2] = ["tab", "shift-tab"];
/// What ends a URL in a line of text, besides whitespace.
const URL_STOPS: &[char] = &['"', '\'', '`', '<', '>', '(', ')', '[', ']', '{', '}'];

// ===========================================================================
// Terminal
// ===========================================================================

pub struct Terminal {
    title: String,
    term: Term<Events>,
    parser: Processor,
    events: mpsc::Receiver<Event>,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    focus_handle: FocusHandle,
    exited: bool,
    /// Where the last paint put the grid, to map the pointer to a cell.
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    /// Fractional wheel lines carried between events.
    scroll_carry: f32,
    _reader: Task<()>,
}

impl Terminal {
    /// Runs `argv` with `env` in a new pty, in `cwd` if given. `title` names
    /// it when it ends.
    pub fn spawn(
        title: &str,
        argv: &[String],
        env: &[(String, String)],
        cwd: Option<&Path>,
        cx: &mut App,
    ) -> Result<Entity<Self>> {
        let (program, args) = argv
            .split_first()
            .ok_or_else(|| anyhow::anyhow!("nothing to run"))?;
        let grid = Grid { cols: 80, rows: 24 };
        let pair = native_pty_system().openpty(grid.pty_size())?;
        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        for (k, v) in env {
            cmd.env(k, v);
        }
        if let Some(cwd) = cwd {
            cmd.cwd(cwd);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        let (tx, rx) = async_channel::unbounded::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = vec![0u8; READ_CHUNK];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                if tx.send_blocking(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });

        let (events_tx, events) = mpsc::channel();
        let term = Term::new(Config::default(), &grid, Events(events_tx));
        Ok(cx.new(|cx: &mut Context<Self>| {
            let reader = cx.spawn(async move |this, cx| {
                while let Ok(mut bytes) = rx.recv().await {
                    while let Ok(more) = rx.try_recv() {
                        bytes.extend(more);
                    }
                    if this.update(cx, |t, cx| t.feed(&bytes, cx)).is_err() {
                        return;
                    }
                }
                let _ = this.update(cx, |t, cx| {
                    t.exited = true;
                    cx.notify();
                });
            });
            Self {
                title: title.into(),
                term,
                parser: Processor::new(),
                events,
                master: pair.master,
                writer,
                child,
                focus_handle: cx.focus_handle(),
                exited: false,
                origin: point(px(0.), px(0.)),
                cell: size(px(8.), px(18.)),
                scroll_carry: 0.,
                _reader: reader,
            }
        }))
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    /// Its command has ended.
    pub fn exited(&self) -> bool {
        self.exited
    }

    /// Something its command started is in front: a build or an editor in a
    /// shell.
    pub fn busy(&self) -> bool {
        let front = self.master.process_group_leader();
        !self.exited && front.is_some_and(|p| Some(p as u32) != self.child.process_id())
    }

    /// Called by the element each frame with the grid its bounds fit.
    pub(crate) fn set_grid(
        &mut self,
        cols: u16,
        rows: u16,
        origin: Point<Pixels>,
        cell: Size<Pixels>,
    ) {
        self.origin = origin;
        self.cell = cell;
        let grid = Grid { cols, rows };
        if self.term.columns() == cols as usize && self.term.screen_lines() == rows as usize {
            return;
        }
        self.term.resize(grid);
        let _ = self.master.resize(grid.pty_size());
    }

    fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.parser.advance(&mut self.term, bytes);
        while let Ok(event) = self.events.try_recv() {
            let reply = match event {
                Event::PtyWrite(reply) => reply,
                Event::ColorRequest(index, format) => format(self.color(index, cx)),
                Event::TextAreaSizeRequest(format) => format(WindowSize {
                    num_lines: self.term.screen_lines() as u16,
                    num_cols: self.term.columns() as u16,
                    cell_width: (self.cell.width / px(1.)) as u16,
                    cell_height: (self.cell.height / px(1.)) as u16,
                }),
                Event::ClipboardStore(_, text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    continue;
                }
                _ => continue,
            };
            let _ = self.writer.write_all(reply.as_bytes());
        }
        cx.notify();
    }

    /// Input goes to the live screen, so the view leaves the scrollback and
    /// the selection.
    fn write(&mut self, bytes: &[u8]) {
        self.term.scroll_display(Scroll::Bottom);
        self.term.selection = None;
        let _ = self.writer.write_all(bytes);
    }

    /// What an OSC 4/10/11/12 query asks for: a palette slot, or the
    /// foreground (256), background (257) or cursor (258).
    fn color(&self, index: usize, cx: &App) -> Rgb {
        let color = match index {
            0..=255 => Color::Indexed(index as u8),
            257 => Color::Named(NamedColor::Background),
            258 => Color::Named(NamedColor::Cursor),
            _ => Color::Named(NamedColor::Foreground),
        };
        let c = Rgba::from(cx.global::<Palette>().resolve(color, self.term.colors()));
        let byte = |v: f32| (v * 255.).round() as u8;
        Rgb {
            r: byte(c.r),
            g: byte(c.g),
            b: byte(c.b),
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.platform
            && keystroke.key == "c"
            && let Some(text) = self.term.selection_to_string()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            cx.stop_propagation();
            return;
        }
        if keystroke.modifiers.platform && keystroke.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let bracketed = self.term.mode().contains(TermMode::BRACKETED_PASTE);
                self.write(&keys::paste(&text, bracketed));
            }
            cx.stop_propagation();
            return;
        }
        let app_cursor = self.term.mode().contains(TermMode::APP_CURSOR);
        if let Some(bytes) = keys::encode(keystroke, app_cursor) {
            self.write(&bytes);
            cx.stop_propagation();
        }
    }

    /// Focuses the terminal. ⌘-click opens the link under the pointer; any
    /// other click starts a selection: a word on a double click, a line on a
    /// triple, a block with ⌥. ⇧-click extends the selection there is.
    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let m = event.modifiers;
        if m.platform {
            if let Some(url) = self.link_at(event.position) {
                cx.open_url(&url);
            }
            return;
        }
        let (point, side) = self.grid_point(event.position);
        match &mut self.term.selection {
            Some(selection) if m.shift => selection.update(point, side),
            selection => {
                let ty = match event.click_count {
                    2 => SelectionType::Semantic,
                    3.. => SelectionType::Lines,
                    _ if m.alt => SelectionType::Block,
                    _ => SelectionType::Simple,
                };
                *selection = Some(Selection::new(ty, point, side));
            }
        }
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let (point, side) = self.grid_point(event.position);
        if let Some(selection) = &mut self.term.selection {
            selection.update(point, side);
            cx.notify();
        }
    }

    /// A click that selected nothing clears the selection.
    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self
            .term
            .selection
            .as_ref()
            .is_some_and(Selection::is_empty)
        {
            self.term.selection = None;
            cx.notify();
        }
    }

    /// A dropped file is typed as its path, escaped for a shell.
    fn on_drop(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        let bracketed = self.term.mode().contains(TermMode::BRACKETED_PASTE);
        self.write(&keys::paste(&keys::paths(paths.paths()), bracketed));
    }

    /// The screen cell under `position`, clamped to the grid, as column and
    /// row.
    fn cell_at(&self, position: Point<Pixels>) -> (usize, usize) {
        let at = position - self.origin;
        let col = ((at.x / self.cell.width).max(0.) as usize).min(self.term.columns() - 1);
        let row = ((at.y / self.cell.height).max(0.) as usize).min(self.term.screen_lines() - 1);
        (col, row)
    }

    /// The grid cell under `position`, and which half of it.
    fn grid_point(&self, position: Point<Pixels>) -> (GridPoint, Side) {
        let (col, row) = self.cell_at(position);
        let x = (position.x - self.origin.x) / self.cell.width;
        let side = if x - col as f32 > 0.5 {
            Side::Right
        } else {
            Side::Left
        };
        let line = Line(row as i32 - self.term.grid().display_offset() as i32);
        (GridPoint::new(line, Column(col)), side)
    }

    /// The program's own hyperlink at `position`, else a URL in that line.
    fn link_at(&self, position: Point<Pixels>) -> Option<String> {
        let at = position - self.origin;
        if at.x < px(0.) || at.y < px(0.) {
            return None;
        }
        let col = (at.x / self.cell.width) as usize;
        let row = (at.y / self.cell.height) as usize;
        if col >= self.term.columns() || row >= self.term.screen_lines() {
            return None;
        }
        let grid = self.term.grid();
        let line = &grid[Line(row as i32 - grid.display_offset() as i32)];
        if let Some(link) = line[Column(col)].hyperlink() {
            return Some(link.uri().to_string());
        }
        let text: Vec<char> = (0..self.term.columns())
            .map(|c| line[Column(c)].c)
            .collect();
        url_at(&text, col)
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        if event.touch_phase == TouchPhase::Started {
            self.scroll_carry = 0.;
        }
        self.scroll_carry += match event.delta {
            ScrollDelta::Lines(delta) => delta.y,
            ScrollDelta::Pixels(delta) => delta.y / self.cell.height,
        };
        let notches = self.scroll_carry.trunc();
        self.scroll_carry -= notches;
        let mode = *self.term.mode();
        if notches == 0. {
            return;
        }
        if !mode.intersects(TermMode::MOUSE_MODE) {
            // A full-screen program without the mouse (less, man) has no
            // scrollback; the wheel moves it by arrow keys, as in xterm.
            if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
                let arrow = keys::arrow(notches > 0., mode.contains(TermMode::APP_CURSOR));
                for _ in 0..notches.abs() as usize {
                    self.write(&arrow);
                }
            } else {
                self.term.scroll_display(Scroll::Delta(notches as i32));
                cx.notify();
            }
            return;
        }
        let (col, row) = self.cell_at(event.position);
        let report = keys::wheel(notches > 0., col, row, mode.contains(TermMode::SGR_MOUSE));
        for _ in 0..notches.abs() as usize {
            self.write(&report);
        }
    }
}

/// Bindings that hand [`PROGRAM_KEYS`] to a focused terminal. The app's own
/// shortcuts still win; any key nothing binds reaches the program anyway.
pub fn bindings() -> Vec<KeyBinding> {
    PROGRAM_KEYS
        .iter()
        .map(|k| KeyBinding::new(k, NoAction, Some("Terminal")))
        .collect()
}

/// The URL `text` holds around `col`, if the word there is one.
fn url_at(text: &[char], col: usize) -> Option<String> {
    let stop = |c: &char| c.is_whitespace() || URL_STOPS.contains(c);
    if stop(text.get(col)?) {
        return None;
    }
    let start = text[..col].iter().rposition(stop).map_or(0, |i| i + 1);
    let end = text[col..]
        .iter()
        .position(stop)
        .map_or(text.len(), |i| col + i);
    let word: String = text[start..end].iter().collect();
    let word = word.trim_end_matches(['.', ',', ';', ':', '!', '?']);
    let from = word.find("https://").or_else(|| word.find("http://"))?;
    Some(word[from..].to_string())
}

// ===========================================================================
// Trait impls
// ===========================================================================

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.global::<Palette>().clone();
        let focused = self.focus_handle.is_focused(window);
        div()
            .id("terminal")
            .size_full()
            .key_context("Terminal")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_drop(cx.listener(Self::on_drop))
            .map(|el| {
                if self.exited {
                    el.flex()
                        .items_center()
                        .justify_center()
                        .text_color(palette.foreground)
                        .child(format!("{} ended", self.title))
                } else {
                    el.child(TerminalElement::new(cx.entity(), focused))
                }
            })
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

// ===========================================================================
// Private
// ===========================================================================

/// Replies the grid owes the program (cursor reports, device attributes),
/// collected while parsing and written back after.
struct Events(mpsc::Sender<Event>);

impl EventListener for Events {
    fn send_event(&self, event: Event) {
        let _ = self.0.send(event);
    }
}

#[derive(Clone, Copy)]
struct Grid {
    cols: u16,
    rows: u16,
}

impl Grid {
    fn pty_size(self) -> PtySize {
        PtySize {
            rows: self.rows,
            cols: self.cols,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

impl Dimensions for Grid {
    fn total_lines(&self) -> usize {
        self.rows as usize
    }

    fn screen_lines(&self) -> usize {
        self.rows as usize
    }

    fn columns(&self) -> usize {
        self.cols as usize
    }
}
