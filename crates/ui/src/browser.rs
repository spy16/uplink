//! The browser pane: a native web view docked at the window's right, beside
//! the screen. It draws above everything GPUI draws, so the shell hides it
//! while an overlay is up, and it holds the keyboard until it is given back
//! with [`Browser::release`].

use std::borrow::Cow;
use std::cell::Cell;
use std::path::{Path, PathBuf};

use gpui::{
    App, Bounds, Context, Div, Entity, Focusable, Hsla, Pixels, SharedString, Stateful, Task,
    Window, canvas, div, prelude::*, px,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, IconName};
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::http::{Request, Response, StatusCode, header::CONTENT_TYPE};
use wry::{NewWindowResponse, PageLoadEvent, Rect, WebView, WebViewBuilder};

use crate::appearance::{self, Surface};
use crate::{ctx, widgets};

/// Workspace files as the pane loads them: `uplink://localhost/<path>`.
const SCHEME: &str = "uplink";
const LOCAL: &str = "uplink://localhost";
/// What a path keeps escaped in a URL.
const PATH: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`')
    .add(b'{')
    .add(b'}');
const BAR_HEIGHT: f32 = 38.;
/// Safari's: Google's sign-in refuses a web view's own.
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
                          (KHTML, like Gecko) Version/18.5 Safari/605.1.15";

pub struct Browser {
    view: Option<WebView>,
    url: SharedString,
    /// The address field: the page's URL, or one typed to go to.
    address: Entity<InputState>,
    shown: bool,
    /// Where the view was last put, in window coordinates.
    placed: Cell<Bounds<Pixels>>,
    tx: async_channel::Sender<Nav>,
    _nav: Task<()>,
    _address: gpui::Subscription,
}

impl Browser {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = async_channel::unbounded();
        let nav = cx.spawn_in(window, async move |this, cx| {
            while let Ok(nav) = rx.recv().await {
                if this
                    .update_in(cx, |this, window, cx| this.apply(nav, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("Address"));
        let typed = cx.subscribe_in(
            &address,
            window,
            |this: &mut Self, input, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let url = input.read(cx).value().trim().to_string();
                    if !url.is_empty() {
                        let url = if url.contains("://") {
                            url
                        } else {
                            format!("https://{url}")
                        };
                        this.open(&url, window, cx);
                    }
                }
            },
        );
        Self {
            view: None,
            url: SharedString::default(),
            address,
            shown: true,
            placed: Cell::default(),
            tx,
            _nav: nav,
            _address: typed,
        }
    }

    /// Loads `url`; a `file://` one is served from the workspace.
    pub fn open(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let url = served(url);
        match &self.view {
            Some(view) => crate::report(view.load_url(&url).map_err(Into::into), window, cx),
            None => match self.build(&url, window, cx) {
                Ok(view) => {
                    let _ = view.set_visible(self.shown);
                    self.view = Some(view);
                }
                Err(e) => crate::report(Err(e.into()), window, cx),
            },
        }
        self.set_url(url, window, cx);
    }

    /// Hides the view or brings it back; it keeps its page and history.
    pub fn show(&mut self, shown: bool) {
        if shown != self.shown {
            self.shown = shown;
            if let Some(view) = &self.view {
                if !shown {
                    let _ = view.focus_parent();
                }
                let _ = view.set_visible(shown);
            }
        }
    }

    /// Gives the keyboard back to the app; macOS leaves it with the view
    /// after a click there.
    pub fn release(&self) {
        if let Some(view) = &self.view {
            let _ = view.focus_parent();
        }
    }

    fn build(&self, url: &str, window: &Window, cx: &App) -> wry::Result<WebView> {
        let roots: Vec<PathBuf> = ctx::host(cx)
            .workspaces()
            .iter()
            .filter_map(|w| std::fs::canonicalize(&w.root).ok())
            .collect();
        let style = style(cx);
        let (loaded, opened) = (self.tx.clone(), self.tx.clone());
        WebViewBuilder::new()
            .with_url(url)
            .with_user_agent(USER_AGENT)
            .with_focused(false)
            .with_back_forward_navigation_gestures(true)
            .with_custom_protocol(SCHEME.into(), move |_, req| serve(&roots, &style, &req))
            .with_on_page_load_handler(move |event, url| {
                if matches!(event, PageLoadEvent::Finished) {
                    let _ = loaded.try_send(Nav::Loaded(url));
                }
            })
            // A sized window is a sign-in popup that reports back to its
            // opener; a link's new tab opens here instead.
            .with_new_window_req_handler(move |url, features| {
                if features.size.is_some() {
                    return NewWindowResponse::Allow;
                }
                let _ = opened.try_send(Nav::Open(url));
                NewWindowResponse::Deny
            })
            .build_as_child(window)
    }

    fn apply(&mut self, nav: Nav, window: &mut Window, cx: &mut Context<Self>) {
        match nav {
            Nav::Loaded(url) => self.set_url(url, window, cx),
            Nav::Open(url) => {
                if let Some(view) = &self.view {
                    let _ = view.load_url(&url);
                }
            }
        }
    }

    /// Shows `url` in the address field, unless you are typing there.
    fn set_url(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let typing = self.address.read(cx).focus_handle(cx).is_focused(window);
        if !typing {
            self.address
                .update(cx, |a, cx| a.set_value(url.clone(), window, cx));
        }
        self.url = url.into();
        cx.notify();
    }

    fn place(&self, bounds: Bounds<Pixels>) {
        let Some(view) = &self.view else { return };
        if self.placed.replace(bounds) == bounds {
            return;
        }
        let _ = view.set_bounds(Rect {
            position: LogicalPosition::new(bounds.origin.x / px(1.), bounds.origin.y / px(1.))
                .into(),
            size: LogicalSize::new(bounds.size.width / px(1.), bounds.size.height / px(1.)).into(),
        });
    }

    fn render_bar(&self, cx: &mut Context<Self>) -> Div {
        let a = appearance::get(cx);
        let go = |id: &'static str, icon: IconName, f: fn(&WebView) -> wry::Result<()>| {
            tool(id, icon, cx).on_click(cx.listener(move |this, _, _, _| {
                if let Some(view) = &this.view {
                    let _ = f(view);
                }
            }))
        };
        div()
            .h(px(BAR_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(6.))
            .when(a.hairline(), |el| {
                el.border_b_1().border_color(a.frame.panel.hairline.0)
            })
            .child(go("browser-back", IconName::ArrowLeft, WebView::go_back))
            .child(go(
                "browser-forward",
                IconName::ArrowRight,
                WebView::go_forward,
            ))
            .child(go("browser-reload", IconName::RotateCw, WebView::reload))
            .child(
                a.text(div(), &a.base.text_style.meta)
                    .flex_1()
                    .min_w_0()
                    .px(px(6.))
                    .text_color(a.base.text.secondary.0)
                    .child(Input::new(&self.address).appearance(false)),
            )
            .child(
                tool("browser-outside", IconName::ExternalLink, cx).on_click(cx.listener(
                    |this, _, _, cx| {
                        if !this.url.is_empty() {
                            cx.open_url(&outside(&this.url));
                        }
                    },
                )),
            )
            .child(
                tool("browser-close", IconName::Close, cx).on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(crate::shell::ToggleBrowser), cx)
                }),
            )
    }
}

impl Render for Browser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let this = cx.entity().downgrade();
        let page = if self.view.is_some() {
            canvas(
                move |bounds, _, cx| {
                    if let Some(this) = this.upgrade() {
                        this.read(cx).place(bounds);
                    }
                },
                |_, _, _, _| {},
            )
            .size_full()
            .into_any_element()
        } else {
            a.text(div(), &a.base.text_style.meta)
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(a.base.text.tertiary.0)
                .child("⌘K, then @, lists what this unit links to")
                .into_any_element()
        };
        widgets::panel(Surface::Reading, cx)
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.render_bar(cx))
            .child(div().flex_1().min_h_0().child(page))
    }
}

/// What the view tells the pane, from its own callbacks.
enum Nav {
    Loaded(String),
    /// A link asked for a new window; it opens here instead.
    Open(String),
}

/// A square icon button on the bar.
fn tool(id: &'static str, icon: IconName, cx: &App) -> Stateful<Div> {
    let a = appearance::get(cx);
    div()
        .id(id)
        .size(px(28.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(a.frame.radius.control))
        .cursor_pointer()
        .hover(|el| el.bg(a.base.fill.hover.0))
        .child(
            Icon::new(icon)
                .size(px(a.base.icon.size_small))
                .text_color(a.base.text.secondary.0),
        )
}

/// `url` as the view loads it.
fn served(url: &str) -> String {
    match url.strip_prefix("file://") {
        Some(path) => format!("{LOCAL}{}", utf8_percent_encode(path, PATH)),
        None => url.to_string(),
    }
}

/// `url` as the default browser opens it.
fn outside(url: &str) -> String {
    match url.strip_prefix(LOCAL) {
        Some(path) => format!("file://{path}"),
        None => url.to_string(),
    }
}

/// A file under one of `roots`: Markdown as a page, anything else as it is.
fn serve(roots: &[PathBuf], style: &str, req: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = PathBuf::from(&*percent_decode_str(req.uri().path()).decode_utf8_lossy());
    let file = std::fs::canonicalize(&path)
        .ok()
        .filter(|p| roots.iter().any(|r| p.starts_with(r)))
        .and_then(|p| Some((std::fs::read(&p).ok()?, p)));
    let Some((bytes, path)) = file else {
        return respond(StatusCode::NOT_FOUND, "text/plain", b"Not found".to_vec());
    };
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
    {
        "md" => respond(
            StatusCode::OK,
            "text/html; charset=utf-8",
            page(&path, &String::from_utf8_lossy(&bytes), style).into_bytes(),
        ),
        ext => respond(StatusCode::OK, mime(ext), bytes),
    }
}

fn respond(status: StatusCode, mime: &str, body: Vec<u8>) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, mime)
        .body(Cow::Owned(body))
        .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..])))
}

/// A Markdown file as an HTML page, its frontmatter left out.
fn page(path: &Path, source: &str, style: &str) -> String {
    let options = markdown::Options {
        parse: markdown::ParseOptions {
            constructs: markdown::Constructs {
                frontmatter: true,
                ..markdown::Constructs::gfm()
            },
            ..markdown::ParseOptions::gfm()
        },
        compile: markdown::CompileOptions::gfm(),
    };
    let body = markdown::to_html_with_options(source, &options)
        .unwrap_or_else(|_| format!("<pre>{}</pre>", escape(source)));
    let title = escape(&path.file_name().unwrap_or_default().to_string_lossy());
    format!("<!doctype html><meta charset=utf-8><title>{title}</title><style>{style}</style>{body}")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn mime(ext: &str) -> &'static str {
    match ext {
        "html" | "htm" => "text/html; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        _ => "text/plain; charset=utf-8",
    }
}

/// The rendered Markdown's stylesheet, in the app's colours.
fn style(cx: &App) -> String {
    let a = appearance::get(cx);
    let (bg, text, muted, accent, line) = (
        css(Hsla {
            a: 1.,
            ..a.base.surface.terminal.0
        }),
        css(a.base.text.primary.0),
        css(a.base.text.secondary.0),
        css(a.accent.accent),
        css(a.frame.panel.hairline.0),
    );
    format!(
        "body{{background:{bg};color:{text};font:15px/1.6 -apple-system,system-ui,sans-serif;\
         max-width:760px;margin:0 auto;padding:20px 28px}}\
         a{{color:{accent}}}h1,h2,h3{{line-height:1.25}}\
         code,pre{{font-family:ui-monospace,Menlo,monospace;font-size:13px}}\
         pre{{padding:12px;overflow:auto;border:1px solid {line};border-radius:6px}}\
         table{{border-collapse:collapse}}td,th{{border:1px solid {line};padding:4px 8px}}\
         blockquote{{margin:0;padding-left:12px;border-left:3px solid {line};color:{muted}}}\
         img{{max-width:100%}}"
    )
}

fn css(c: Hsla) -> String {
    format!(
        "hsla({:.0},{:.0}%,{:.0}%,{:.2})",
        c.h * 360.,
        c.s * 100.,
        c.l * 100.,
        c.a
    )
}
