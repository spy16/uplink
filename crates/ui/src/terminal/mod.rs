//! A terminal attached to a tmux session: a pty running `tmux attach`, an
//! `alacritty_terminal` grid it feeds, and the element that paints the grid.
//!
//! Dropping a [`Terminal`] kills only the `tmux attach` client, so the session
//! and the agent in it carry on.

pub mod element;
pub mod keys;
pub mod palette;

use std::io::{Read, Write};
use std::process::Command;
use std::sync::mpsc;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use anyhow::Result;
use gpui::{
    App, Context, Entity, FocusHandle, KeyDownEvent, MouseButton, Pixels, Point, ScrollDelta,
    ScrollWheelEvent, Size, Task, TouchPhase, Window, div, point, prelude::*, px, size,
};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

use element::TerminalElement;
use palette::Palette;

const READ_CHUNK: usize = 64 * 1024;

// ===========================================================================
// Terminal
// ===========================================================================

pub struct Terminal {
    session: String,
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
    /// Attach to `session` on the tmux server at `-L socket`.
    pub fn attach(socket: &str, session: &str, cx: &mut App) -> Result<Entity<Self>> {
        // Claude's fullscreen TUI scrolls on wheel events, which tmux forwards
        // to a pane only with mouse on.
        tmux(socket, &["set-option", "-g", "mouse", "on"]);
        let grid = Grid { cols: 80, rows: 24 };
        let pair = native_pty_system().openpty(grid.pty_size())?;
        let mut cmd = CommandBuilder::new("tmux");
        cmd.args(["-L", socket, "attach-session", "-t", &format!("={session}")]);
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
                session: session.into(),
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

    pub fn session(&self) -> &str {
        &self.session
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

/// Session names on the tmux server at `-L socket`.
pub fn sessions(socket: &str) -> Vec<String> {
    tmux(socket, &["list-sessions", "-F", "#{session_name}"])
        .map(|out| out.lines().map(str::to_owned).collect())
        .unwrap_or_default()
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
            .bg(palette.background)
            .key_context("Terminal")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| window.focus(&this.focus_handle, cx)),
            )
            .map(|el| {
                if self.exited {
                    el.flex()
                        .items_center()
                        .justify_center()
                        .text_color(palette.foreground)
                        .child(format!("{} ended", self.session))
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

fn tmux(socket: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("tmux")
        .arg("-L")
        .arg(socket)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}
