//! The browser pane: a native web view docked at the window's right, beside
//! the screen, showing one workspace's files. Web links open in the browser.
//! Pages call uplink through `window.uplink` ([`BRIDGE`]). It draws above
//! everything GPUI draws, so the shell hides it while an overlay is up, and
//! it holds the keyboard until it is given back with [`Browser::release`].

use std::borrow::Cow;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::Context as _;

use gpui::{
    App, Bounds, Context, Div, Hsla, Pixels, SharedString, Stateful, Task, Window, canvas, div,
    prelude::*, px,
};
use gpui_kit::component::{Icon, IconName};
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use serde_json::{Value, json};
use uplink_api::Host;
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::http::{Response, StatusCode, header::CONTENT_TYPE};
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
/// How often the page's file is checked for a change.
const WATCH: Duration = Duration::from_secs(1);
/// Where a page's calls into uplink go: see [`bridge`].
const API: &str = "/api/";
/// `window.uplink` in every page: the bridge, for the unit the page is in.
const BRIDGE: &str = r#"window.uplink = (() => {
  const slug = (decodeURI(location.pathname).match(/\/units\/([^/]+)\//) || [])[1];
  const call = async (path, body) => {
    const r = await fetch("/api/units/" + slug + path,
      body === undefined ? {} : { method: "POST", body: JSON.stringify(body) });
    if (!r.ok) throw new Error(await r.text());
    return r.json();
  };
  return {
    slug,
    unit: () => call(""),
    tick: (index, done = true) => call("/tasks/" + index, { done }),
    send: (text) => call("/send", { text }),
  };
})();"#;

pub struct Browser {
    /// The workspace whose files it shows.
    workspace: SharedString,
    view: Option<WebView>,
    url: SharedString,
    shown: bool,
    /// Where the view was last put, in window coordinates.
    placed: Cell<Bounds<Pixels>>,
    /// The page's file and when it last changed, to reload it on a change.
    file: Option<(PathBuf, Option<SystemTime>)>,
    tx: async_channel::Sender<Nav>,
    _nav: Task<()>,
    _watch: Task<()>,
}

impl Browser {
    pub fn new(workspace: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        let watch = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WATCH).await;
                if this.update(cx, |this, _| this.watch()).is_err() {
                    break;
                }
            }
        });
        Self {
            workspace,
            view: None,
            url: SharedString::default(),
            shown: true,
            placed: Cell::default(),
            file: None,
            tx,
            _nav: nav,
            _watch: watch,
        }
    }

    /// Loads a `file://` URL from the workspace.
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
    }

    /// Shows `brief`, a unit's README, unless the pane shows a page other
    /// than a brief.
    pub fn brief(&mut self, brief: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(brief) = std::fs::canonicalize(brief) else {
            return;
        };
        let showing = self.file.as_ref().map(|(p, _)| p.as_path());
        let other = showing.is_some_and(|p| p != brief && !is_brief(p));
        if !other && showing != Some(brief.as_path()) {
            self.open(&format!("file://{}", brief.display()), window, cx);
        }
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

    fn build(&self, url: &str, window: &Window, cx: &mut Context<Self>) -> wry::Result<WebView> {
        let host = ctx::host(cx);
        let root = host
            .workspaces()
            .into_iter()
            .find(|w| *w.name == *self.workspace)
            .and_then(|w| std::fs::canonicalize(&w.root).ok());
        let workspace = self.workspace.to_string();
        let style = style(cx);
        let (opened, outside) = (self.tx.clone(), self.tx.clone());
        let loaded = self.tx.clone();
        WebViewBuilder::new()
            .with_url(url)
            .with_focused(false)
            .with_back_forward_navigation_gestures(true)
            .with_initialization_script(BRIDGE)
            .with_asynchronous_custom_protocol(SCHEME.into(), move |_, req, responder| {
                let path = percent_decode_str(req.uri().path())
                    .decode_utf8_lossy()
                    .into_owned();
                match path.strip_prefix(API) {
                    Some(call) => {
                        let (host, workspace, call) =
                            (host.clone(), workspace.clone(), call.to_string());
                        std::thread::spawn(move || {
                            responder.respond(bridge(&host, &workspace, &call, req.body()))
                        });
                    }
                    None => responder.respond(serve(root.as_deref(), &style, &path)),
                }
            })
            .with_navigation_handler(move |url| {
                let local = !web(&url);
                if !local {
                    let _ = outside.try_send(Nav::Open(url));
                }
                local
            })
            .with_on_page_load_handler(move |event, url| {
                if matches!(event, PageLoadEvent::Finished) {
                    let _ = loaded.try_send(Nav::Loaded(url));
                }
            })
            .with_new_window_req_handler(move |url, _| {
                let _ = opened.try_send(Nav::Open(url));
                NewWindowResponse::Deny
            })
            .build_as_child(window)
    }

    fn apply(&mut self, nav: Nav, _: &mut Window, cx: &mut Context<Self>) {
        match nav {
            Nav::Loaded(url) => {
                self.file = file(&url).map(|path| {
                    let changed = modified(&path);
                    (path, changed)
                });
                self.url = url.into();
                cx.notify();
            }
            Nav::Open(url) if web(&url) => cx.open_url(&url),
            Nav::Open(url) => {
                if let Some(view) = &self.view {
                    let _ = view.load_url(&url);
                }
            }
        }
    }

    /// Reloads the page when its file changed.
    fn watch(&mut self) {
        let (Some((path, seen)), Some(view)) = (&mut self.file, &self.view) else {
            return;
        };
        let now = modified(path);
        if now != *seen {
            *seen = now;
            let _ = view.reload();
        }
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
                    .truncate()
                    .text_color(a.base.text.secondary.0)
                    .child(
                        self.file
                            .as_ref()
                            .and_then(|(p, _)| p.file_name())
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                    ),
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
    /// A link to open: a workspace file here, a web page in the browser.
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

/// Whether `url` is a web page, for the browser.
fn web(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// The workspace file `url` shows, when it shows one.
fn file(url: &str) -> Option<PathBuf> {
    let path = url.strip_prefix(LOCAL)?;
    Some(PathBuf::from(
        &*percent_decode_str(path).decode_utf8_lossy(),
    ))
}

/// Whether `path` is a unit's README: `units/<slug>/README.md`.
fn is_brief(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == "README.md")
        && path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .is_some_and(|n| n == "units")
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// `url` as the default browser opens it.
fn outside(url: &str) -> String {
    match url.strip_prefix(LOCAL) {
        Some(path) => format!("file://{path}"),
        None => url.to_string(),
    }
}

/// A file under `root`: Markdown as a page, anything else as it is.
fn serve(root: Option<&Path>, style: &str, path: &str) -> Response<Cow<'static, [u8]>> {
    let file = std::fs::canonicalize(path)
        .ok()
        .filter(|p| root.is_some_and(|r| p.starts_with(r)))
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

/// A page's call into uplink, `call` after [`API`]: `units/<slug>` reads the
/// unit; `units/<slug>/tasks/<index>` with `{"done": bool}` ticks a task;
/// `units/<slug>/send` with `{"text": "…"}` types at its agent's prompt.
fn bridge(host: &Host, workspace: &str, call: &str, body: &[u8]) -> Response<Cow<'static, [u8]>> {
    let reply = || -> anyhow::Result<Value> {
        let units = host.units(workspace)?;
        let body: Value = match body {
            [] => Value::Null,
            b => serde_json::from_slice(b)?,
        };
        match call.split('/').collect::<Vec<_>>()[..] {
            ["units", slug] => {
                let u = units.unit(slug)?;
                Ok(json!({
                    "slug": u.slug,
                    "title": u.title,
                    "live": u.live,
                    "next": u.next,
                    "tasks": u.tasks.iter().map(|t| json!({
                        "index": t.index,
                        "who": t.who,
                        "what": t.what,
                        "done": t.done,
                    })).collect::<Vec<_>>(),
                    "prs": u.prs.iter().map(|p| json!({
                        "label": p.label,
                        "url": p.url,
                        "title": p.title,
                        "state": p.state,
                    })).collect::<Vec<_>>(),
                }))
            }
            ["units", slug, "tasks", index] => {
                let done = body["done"].as_bool().unwrap_or(true);
                units.set_done(slug, index.parse()?, done)?;
                Ok(Value::Null)
            }
            ["units", slug, "send"] => {
                let text = body["text"].as_str().context("send needs text")?;
                units.send(slug, text)?;
                Ok(Value::Null)
            }
            _ => anyhow::bail!("no call {call}"),
        }
    };
    match reply() {
        Ok(v) => respond(
            StatusCode::OK,
            "application/json",
            v.to_string().into_bytes(),
        ),
        Err(e) => respond(
            StatusCode::BAD_REQUEST,
            "text/plain",
            e.to_string().into_bytes(),
        ),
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
            ..a.base.surface.well.0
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
