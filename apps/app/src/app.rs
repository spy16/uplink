use std::sync::Arc;

use gpui::{App, Bounds, Window, WindowBounds, WindowOptions, div, prelude::*, px, size};
use uplink_api::{Host, Runtime};

use crate::plugins;

struct Empty;

impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

pub fn run() {
    let host = Arc::new(Host::load(plugins::backends()));
    let _runtime = Runtime::start(host);
    gpui_platform::application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Empty),
        )
        .expect("open window");
        cx.activate(true);
    });
}
