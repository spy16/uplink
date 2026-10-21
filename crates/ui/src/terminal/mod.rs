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

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use anyhow::Result;
use gpui::{
    App, Context, Entity, FocusHandle, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent,
    NoAction, Pixels, Point, ScrollDelta, ScrollWheelEvent, Size, Task, TouchPhase, Window, div,
    point, prelude::*, px, size,
};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

use element::TerminalElement;
use palette::Palette;

const READ_CHUNK: usize = 64 * 1024;
/// The app's keys a terminal leaves to the app; every other one is the
/// program's while a terminal has focus.
const APP_KEYS: [&str; 2] = ["cmd-k", "cmd-q"];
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
            if let Event::PtyWrite(reply) = event {
                self.write(reply.as_bytes());
            }
        }
        cx.notify();
    }

    fn write(&mut self, bytes: &[u8]) {
        let _ = self.writer.write_all(bytes);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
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

    /// Focuses the terminal; ⌘-click opens the link under the pointer.
    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        if event.modifiers.platform
            && let Some(url) = self.link_at(event.position)
        {
            cx.open_url(&url);
        }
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
        if notches == 0. || !mode.intersects(TermMode::MOUSE_MODE) {
            return;
        }
        let at = event.position - self.origin;
        let col = ((at.x / self.cell.width).max(0.) as usize).min(self.term.columns() - 1);
        let row = ((at.y / self.cell.height).max(0.) as usize).min(self.term.screen_lines() - 1);
        let report = keys::wheel(notches > 0., col, row, mode.contains(TermMode::SGR_MOUSE));
        for _ in 0..notches.abs() as usize {
            self.write(&report);
        }
    }
}

/// Bindings that hand every key the app binds, but [`APP_KEYS`], to a
/// focused terminal. Install them after every other binding.
pub fn bindings(cx: &App) -> Vec<KeyBinding> {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let mut keys: Vec<String> = keymap
        .bindings()
        .map(|b| {
            b.keystrokes()
                .iter()
                .map(|k| k.unparse())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|k| !APP_KEYS.contains(&k.as_str()))
        .collect();
    keys.sort();
    keys.dedup();
    keys.iter()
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
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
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
