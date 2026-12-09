//! The fenced blocks an agent writes to be drawn as widgets: ```callout,
//! ```status, ```tasks and ```mermaid. The rest of a message is plain
//! GitHub-flavoured Markdown.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex};

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, Hsla, Image, ImageFormat, SharedString, Window,
    div, img, prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::text::{MarkdownNode, MarkdownParseContext, TextView};
use mermaid_rs_renderer::{RenderOptions, Theme};

use crate::appearance::{self, Appearance, Mode};

// ===== constants =====

const NAMES: [&str; 4] = ["callout", "status", "tasks", "mermaid"];

/// Diagrams drawn, by source and mode: drawing one takes milliseconds, and a
/// message is drawn every frame it is on screen.
static DIAGRAMS: LazyLock<Mutex<HashMap<(u64, bool), Drawn>>> = LazyLock::new(Default::default);

/// A diagram as an image, or why it could not be drawn.
type Drawn = Result<Arc<Image>, String>;

// ===== public API =====

/// `text` as Markdown, with the fences drawn as widgets.
pub fn markdown(id: impl Into<ElementId>, text: impl Into<SharedString>) -> TextView {
    NAMES.iter().fold(
        TextView::markdown(id, text)
            .selectable(true)
            .markdown_block_parser(parse),
        |view, name| view.markdown_block_renderer(*name, render),
    )
}

// ===== private =====

/// A fence's info string after the name, then a newline, then its body.
fn parse(node: &markdown::mdast::Node, _: &MarkdownParseContext) -> Option<MarkdownNode> {
    let markdown::mdast::Node::Code(code) = node else {
        return None;
    };
    let name = code.lang.as_deref().filter(|l| NAMES.contains(l))?;
    let meta = code.meta.as_deref().unwrap_or_default();
    Some(MarkdownNode::new(name.to_string(), ()).text(format!("{meta}\n{}", code.value)))
}

fn render(node: &MarkdownNode, _: &mut Window, cx: &mut App) -> AnyElement {
    let a = appearance::get(cx);
    let (meta, body) = node.as_text().split_once('\n').unwrap_or_default();
    let meta = meta.trim();
    match node.name() {
        "callout" => callout(meta, body, &a),
        "status" => status(meta, body, &a),
        "tasks" => tasks(meta, body, &a),
        _ => mermaid(body, &a),
    }
}

/// ```callout warn Title — a tone (info, ok, warn, fail) and a title, then
/// Markdown.
fn callout(meta: &str, body: &str, a: &Appearance) -> AnyElement {
    let (word, rest) = meta.split_once(' ').unwrap_or((meta, ""));
    let (tone, title) = match Tone::parse(word) {
        Some(tone) => (tone, rest.trim()),
        None => (Tone::Info, meta),
    };
    let color = tone.color(a);
    div()
        .my(px(6.))
        .px(px(14.))
        .py(px(10.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .rounded(px(a.frame.radius.control))
        .border_l_3()
        .border_color(color)
        .bg(color.alpha(0.08))
        .when(!title.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(Icon::new(tone.icon()).size(px(a.base.icon.size_small)))
                    .child(title.to_string()),
            )
        })
        .when(!body.trim().is_empty(), |el| {
            el.child(TextView::markdown(
                SharedString::from(format!("callout-{:x}", digest(body))),
                body.trim().to_string(),
            ))
        })
        .into_any_element()
}

/// ```status [title] — a row a line: `name | tone | detail`.
fn status(title: &str, body: &str, a: &Appearance) -> AnyElement {
    let rows = body.lines().filter(|l| !l.trim().is_empty()).map(|line| {
        let mut cells = line.split('|').map(str::trim);
        let name = cells.next().unwrap_or_default().to_string();
        let tone = cells.next().unwrap_or_default();
        let detail = cells.collect::<Vec<_>>().join(" | ");
        let color = Tone::parse(tone).map_or(a.base.text.tertiary.0, |t| t.color(a));
        div()
            .px(px(12.))
            .py(px(7.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_t_1()
            .border_color(a.frame.panel.hairline.0)
            .child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(color))
            .child(
                div()
                    .w(px(160.))
                    .flex_shrink_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(name),
            )
            .child(
                a.text(div(), &a.base.text_style.mono_meta)
                    .w(px(56.))
                    .flex_shrink_0()
                    .text_color(color)
                    .child(tone.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(a.base.text.secondary.0)
                    .child(detail),
            )
    });
    card(title, a).children(rows).into_any_element()
}

/// ```tasks [title] — a step a line: `[x]` done, `[~]` doing, `[!]` blocked,
/// `[ ]` to do.
fn tasks(title: &str, body: &str, a: &Appearance) -> AnyElement {
    let s = &a.base.status;
    let rows = body.lines().filter_map(|line| {
        let line = line.trim().trim_start_matches(['-', '*']).trim_start();
        let (mark, text) = match line.get(..3) {
            Some(m) if m.starts_with('[') && m.ends_with(']') => (&m[1..2], line[3..].trim()),
            _ if !line.is_empty() => (" ", line),
            _ => return None,
        };
        let (icon, color, done) = match mark {
            "x" | "X" => (IconName::CircleCheck, s.ok.color.0, true),
            "~" | ">" => (IconName::CircleDot, s.working.color.0, false),
            "!" => (IconName::CircleX, s.danger.color.0, false),
            _ => (IconName::Circle, a.base.text.tertiary.0, false),
        };
        Some(
            div()
                .px(px(12.))
                .py(px(5.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    Icon::new(icon)
                        .size(px(a.base.icon.size_small))
                        .text_color(color),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(done, |el| {
                            el.line_through().text_color(a.base.text.tertiary.0)
                        })
                        .child(text.to_string()),
                ),
        )
    });
    card(title, a)
        .child(div().py(px(5.)).children(rows))
        .into_any_element()
}

fn mermaid(source: &str, a: &Appearance) -> AnyElement {
    let dark = a.mode == Mode::Dark;
    let drawn = DIAGRAMS
        .lock()
        .expect("diagrams")
        .entry((digest(source), dark))
        .or_insert_with(|| {
            let theme = if dark { Theme::dark() } else { Theme::modern() };
            let options = RenderOptions {
                theme,
                ..RenderOptions::default()
            };
            mermaid_rs_renderer::render_with_options(source, options)
                .map(|svg| Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())))
                .map_err(|e| e.to_string())
        })
        .clone();
    match drawn {
        Ok(image) => div()
            .my(px(6.))
            .p(px(12.))
            .flex()
            .justify_center()
            .rounded(px(a.frame.radius.control))
            .bg(a.base.surface.well.0)
            .child(img(image).max_w_full())
            .into_any_element(),
        Err(e) => a
            .text(div(), &a.base.text_style.code)
            .my(px(6.))
            .p(px(12.))
            .rounded(px(a.frame.radius.control))
            .bg(a.base.surface.well.0)
            .text_color(a.base.status.danger.color.0)
            .child(format!("mermaid: {e}\n\n{source}"))
            .into_any_element(),
    }
}

/// A bordered block with a title row when there is a title.
fn card(title: &str, a: &Appearance) -> Div {
    div()
        .my(px(6.))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(a.frame.radius.control))
        .border_1()
        .border_color(a.frame.panel.hairline.0)
        .bg(a.base.fill.inset_card.0)
        .when(!title.is_empty(), |el| {
            el.child(
                a.text(div(), &a.base.text_style.label)
                    .px(px(12.))
                    .pt(px(8.))
                    .pb(px(6.))
                    .text_color(a.base.text.tertiary.0)
                    .child(a.base.text_style.label.case(title)),
            )
        })
}

#[derive(Clone, Copy)]
enum Tone {
    Info,
    Ok,
    Warn,
    Fail,
}

impl Tone {
    fn parse(word: &str) -> Option<Self> {
        Some(match word.to_ascii_lowercase().as_str() {
            "info" | "note" => Self::Info,
            "ok" | "pass" | "done" | "up" => Self::Ok,
            "warn" | "warning" | "slow" => Self::Warn,
            "fail" | "error" | "down" | "danger" => Self::Fail,
            _ => return None,
        })
    }

    fn color(self, a: &Appearance) -> Hsla {
        let s = &a.base.status;
        match self {
            Self::Info => a.accent.accent,
            Self::Ok => s.ok.color.0,
            Self::Warn => s.warn.color.0,
            Self::Fail => s.danger.color.0,
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Info => IconName::Info,
            Self::Ok => IconName::CircleCheck,
            Self::Warn => IconName::TriangleAlert,
            Self::Fail => IconName::CircleX,
        }
    }
}

fn digest(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}
