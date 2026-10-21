use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, SharedString, Window, actions, div,
    prelude::*, px,
};
use gpui_kit::component::IconName;
use uplink_ui::appearance::{self, Surface};
use uplink_ui::terminal::Terminal;
use uplink_ui::{
    AnyScreen, Command, Hint, Page, Route, Screen, Span, UiPlugin, ctx, navigate, prompt, report,
    widgets,
};

use crate::api::{self, ID};

actions!(control, [OpenControl]);

pub struct ControlUi;

struct ControlScreen {
    terminal: Option<Entity<Terminal>>,
    error: Option<SharedString>,
    focus_handle: FocusHandle,
}

fn route() -> Route {
    Route::new(ID, "session")
}

impl UiPlugin for ControlUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, cx: &App) -> Vec<Page> {
        vec![Page {
            route: route(),
            title: "control".into(),
            icon: IconName::SquareTerminal,
            pinned: true,
            badge: None,
            live: Some(api::live(&ctx::host(cx), &ctx::workspace(cx))),
        }]
    }

    fn open(&self, _: &Route, _: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        Some(Box::new(cx.new(ControlScreen::new)))
    }

    fn commands(&self, _: &App) -> Vec<Command> {
        vec![
            Command::new("Control", "Send to control…", |window, cx| {
                prompt(
                    "Send to control",
                    "Say it; control decides where it belongs",
                    |text, window, cx| {
                        let host = ctx::host(cx);
                        report(api::tell(&host, &ctx::workspace(cx), &text), window, cx);
                    },
                    window,
                    cx,
                )
            })
            .icon(gpui_kit::assets::IconName::SquarePen),
            Command::new("Control", "Open control", |window, cx| {
                navigate(route(), window, cx)
            })
            .key("⌘0")
            .icon(IconName::SquareTerminal),
        ]
    }

    fn fallback(&self, text: &str, _: &App) -> Vec<Command> {
        let text = text.to_string();
        vec![
            Command::new(
                "Control",
                format!("Send “{text}”"),
                move |window, cx| {
                    let host = ctx::host(cx);
                    report(api::tell(&host, &ctx::workspace(cx), &text), window, cx);
                },
            )
            .icon(gpui_kit::assets::IconName::SquarePen),
        ]
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        vec![KeyBinding::new("cmd-0", OpenControl, None)]
    }

    fn install(&self, cx: &mut App) {
        cx.on_action(|_: &OpenControl, cx| {
            uplink_ui::in_window(cx, |window, cx| navigate(route(), window, cx))
        });
    }
}

impl ControlScreen {
    fn new(cx: &mut Context<Self>) -> Self {
        let host = ctx::host(cx);
        let ws = ctx::workspace(cx);
        let mut screen = Self {
            terminal: None,
            error: None,
            focus_handle: cx.focus_handle(),
        };
        let attached = api::up(&host, &ws)
            .and_then(|_| api::attach(&host, &ws))
            .and_then(|a| Terminal::spawn("control", &a.argv, &a.env, None, cx));
        match attached {
            Ok(t) => screen.terminal = Some(t),
            Err(e) => screen.error = Some(format!("{e:#}").into()),
        }
        screen
    }
}

impl Screen for ControlScreen {
    fn title(&self, _: &App) -> SharedString {
        "control".into()
    }

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        vec![Span::text(format!(
            "The standing agent · {}",
            ctx::workspace(cx)
        ))]
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("", "Typing goes to control"),
            Hint::new("⌘[", "Back"),
        ]
    }
}

impl Focusable for ControlScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.terminal {
            Some(t) => t.read(cx).focus_handle(),
            None => self.focus_handle.clone(),
        }
    }
}

impl Render for ControlScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        widgets::panel(Surface::Terminal, cx)
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_hidden()
            .py(px(14.))
            .px(px(18.))
            .child(match &self.terminal {
                Some(t) => t.clone().into_any_element(),
                None => div()
                    .text_color(a.base.text.secondary.0)
                    .child(self.error.clone().unwrap_or_default())
                    .into_any_element(),
            })
    }
}
