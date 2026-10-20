use gpui::{
    App, Bounds, Context, Entity, FocusHandle, KeyBinding, Menu, MenuItem, SharedString,
    SystemMenuType, TitlebarOptions, Window, WindowBounds, WindowOptions, actions, div, prelude::*,
    px, rgb, size,
};
use gpui_platform::application;
use uplink_ui::terminal::{self, Terminal, palette::Palette};

/// The tmux server every Uplink session lives on: `tmux -L uplink`.
const SOCKET: &str = "uplink";

actions!(
    uplink,
    [
        Quit,
        TogglePalette,
        ToggleSidebar,
        Detach,
        Refresh,
        NextSession,
        PrevSession
    ]
);

struct Shell {
    sessions: Vec<String>,
    selected: usize,
    terminal: Option<Entity<Terminal>>,
    sidebar: bool,
    palette: bool,
    error: Option<SharedString>,
    focus_handle: FocusHandle,
}

impl Shell {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut shell = Self {
            sessions: terminal::sessions(SOCKET),
            selected: 0,
            terminal: None,
            sidebar: true,
            palette: false,
            error: None,
            focus_handle: cx.focus_handle(),
        };
        window.focus(&shell.focus_handle, cx);
        shell.attach(0, window, cx);
        shell
    }

    fn attach(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.sessions.get(ix).cloned() else {
            return;
        };
        self.selected = ix;
        self.terminal = None;
        match Terminal::attach(SOCKET, &name, cx) {
            Ok(terminal) => {
                window.focus(&terminal.read(cx).focus_handle(), cx);
                self.terminal = Some(terminal);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("attach {name}: {e}").into()),
        }
        cx.notify();
    }

    fn step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.sessions.is_empty() {
            return;
        }
        let n = self.sessions.len() as isize;
        let ix = (self.selected as isize + delta).rem_euclid(n) as usize;
        self.attach(ix, window, cx);
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(220.))
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .bg(rgb(0x18191c))
            .border_r_1()
            .border_color(rgb(0x2b2d31))
            .text_sm()
            .text_color(rgb(0xa1a1aa))
            .child(div().px_2().pb_1().child(format!("tmux -L {SOCKET}")))
            .children(self.sessions.iter().enumerate().map(|(ix, name)| {
                let attached = self
                    .terminal
                    .as_ref()
                    .is_some_and(|t| t.read(cx).session() == name);
                div()
                    .id(ix)
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(ix == self.selected, |el| el.bg(rgb(0x2b2d31)))
                    .when(attached, |el| el.text_color(rgb(0xf4f4f5)))
                    .child(name.clone())
                    .on_click(cx.listener(move |this, _, window, cx| this.attach(ix, window, cx)))
            }))
    }
}

impl Render for Shell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let main = match (&self.terminal, &self.error) {
            (Some(terminal), _) => div().size_full().child(terminal.clone()),
            (None, error) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(0xa1a1aa))
                .child(error.clone().unwrap_or_else(|| {
                    format!("No session. tmux -L {SOCKET} new -d -s x claude --remote-control")
                        .into()
                })),
        };
        div()
            .id("shell")
            .key_context("Shell")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1f22))
            .font_family("Menlo")
            .on_action(cx.listener(|this, _: &TogglePalette, _, cx| {
                this.palette = !this.palette;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar = !this.sidebar;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Detach, window, cx| {
                this.terminal = None;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| {
                this.sessions = terminal::sessions(SOCKET);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NextSession, window, cx| this.step(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevSession, window, cx| this.step(-1, window, cx)))
            .when(self.palette, |el| {
                el.child(
                    div()
                        .px_3()
                        .py_1()
                        .bg(rgb(0x3b3f8f))
                        .text_color(rgb(0xf4f4f5))
                        .text_sm()
                        .child("⌘K reached the app"),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(self.sidebar, |el| el.child(self.render_sidebar(cx)))
                    .child(div().flex_1().min_w_0().h_full().child(main)),
            )
    }
}

pub fn run() {
    application().run(|cx: &mut App| {
        cx.set_global(Palette::dark());
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-k", TogglePalette, None),
            KeyBinding::new("cmd-b", ToggleSidebar, None),
            KeyBinding::new("cmd-w", Detach, None),
            KeyBinding::new("cmd-r", Refresh, None),
            KeyBinding::new("cmd-shift-j", NextSession, None),
            KeyBinding::new("cmd-shift-k", PrevSession, None),
        ]);
        cx.set_menus([Menu::new("Uplink").items([
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Quit Uplink", Quit),
        ])]);

        let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Uplink".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Shell::new(window, cx)),
        )
        .expect("open window");
        cx.activate(true);
    });
}
