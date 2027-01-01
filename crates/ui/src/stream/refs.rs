//! GitHub issues and PRs in a message: a bare `repo#12` or `owner/repo#12`
//! becomes a link, and a link that says no more than `repo#12` or its own URL
//! draws as a pill. A path to a file that is there becomes a link too.

use std::borrow::Cow;

use gpui::{App, ElementId, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    markdown_ast::Node,
};

use super::paths::{self, Paths};
use crate::appearance;

// ===== constants =====

const NAME: &str = "github-ref";
const GITHUB: &str = "https://github.com/";

// ===== public API =====

pub struct Pill;

/// `text` with every bare `[owner/]repo#n` outside code and links written as
/// a link. A bare `repo#n` needs `org` to say whose it is. So does every one
/// of `paths`, in a code span or not.
pub fn link<'a>(text: &'a str, org: Option<&str>, paths: &Paths) -> Cow<'a, str> {
    if !text.contains('#') && paths.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 64);
    let mut fence: Option<&str> = None;
    for line in text.split_inclusive('\n') {
        let marker = ["```", "~~~"]
            .into_iter()
            .find(|m| line.trim_start().starts_with(m));
        match (fence, marker) {
            (None, Some(m)) => fence = Some(m),
            (Some(f), Some(m)) if f == m => fence = None,
            (None, None) => {
                prose(line, org, paths, &mut out);
                continue;
            }
            _ => {}
        }
        out.push_str(line);
    }
    Cow::Owned(out)
}

impl MarkdownPlugin for Pill {
    fn name(&self) -> &str {
        NAME
    }

    fn parse(&self, node: &Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let Node::Link(link) = node else {
            return None;
        };
        let (owner, repo, kind, number) = target(&link.url)?;
        let label = format!("{repo}#{number}");
        let shown: String = link.children.iter().map(Node::to_string).collect();
        let plain = shown == link.url || shown == label || shown == format!("{owner}/{label}");
        plain.then(|| MarkdownNode::new(NAME, (link.url.clone(), kind == "issues")).text(label))
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        _: &InlineRenderContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let a = appearance::get(cx);
        let (url, issue) = node.data::<(String, bool)>()?.clone();
        let id = format!("{NAME}-{}", node.source_range().map_or(0, |r| r.start));
        let pill = div()
            .id(ElementId::from(SharedString::from(id)))
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(6.))
            .rounded(px(a.frame.radius.chip))
            .border_1()
            .border_color(a.accent.line)
            .bg(a.accent.soft)
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .hover(|el| el.bg(a.base.fill.hover.0))
            .child(
                Icon::new(match issue {
                    true => IconName::CircleDot,
                    false => IconName::GitPullRequest,
                })
                .size(px(a.base.icon.size_small))
                .text_color(a.base.text.secondary.0),
            )
            .child(node.as_text().to_string())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| cx.open_url(&url));
        Some(InlineElement::new(pill))
    }
}

// ===== private =====

/// One line of prose: links, autolinks and URLs pass as written, and so does
/// a code span that is not a path.
fn prose(line: &str, org: Option<&str>, paths: &Paths, out: &mut String) {
    let b = line.as_bytes();
    let (mut copied, mut i) = (0, 0);
    while i < b.len() {
        let rest = &line[i..];
        let begins = i == 0 || b[i - 1].is_ascii_whitespace() || b"(\"'*".contains(&b[i - 1]);
        if begins && let Some((written, file)) = path(rest, paths) {
            out.push_str(&line[copied..i]);
            out.push_str(&format!("[{written}](<file://{file}>)"));
            i += written.len();
            copied = i;
            continue;
        }
        let next = match b[i] {
            b'`' => {
                let ticks = &rest[..rest.bytes().take_while(|&c| c == b'`').count()];
                rest[ticks.len()..]
                    .find(ticks)
                    .map_or(ticks.len(), |j| 2 * ticks.len() + j)
            }
            b'[' => rest
                .find(']')
                .filter(|&j| rest[j + 1..].starts_with('('))
                .and_then(|j| rest[j..].find(')').map(|k| j + k + 1))
                .unwrap_or(1),
            b'<' => rest.find('>').map_or(1, |j| j + 1),
            b'h' if rest.starts_with("http://") || rest.starts_with("https://") => {
                rest.find(char::is_whitespace).unwrap_or(rest.len())
            }
            b'#' => match reference(line, i, org) {
                Some((start, end, url)) if start >= copied => {
                    out.push_str(&line[copied..start]);
                    out.push_str(&format!("[{}]({url})", &line[start..end]));
                    copied = end;
                    end - i
                }
                _ => 1,
            },
            _ => rest.chars().next().map_or(1, char::len_utf8),
        };
        i += next;
    }
    out.push_str(&line[copied..]);
}

/// The path `rest` starts with, as it is written, a code span whole, and the
/// file it names.
fn path<'a>(rest: &'a str, paths: &Paths) -> Option<(&'a str, String)> {
    if paths.is_empty() {
        return None;
    }
    let (written, word) = match rest.strip_prefix('`') {
        Some(span) => {
            let end = span.find('`')?;
            (&rest[..end + 2], span[..end].trim())
        }
        None => {
            let word = rest.split(char::is_whitespace).next()?;
            let word = paths::trim(word);
            (word, word)
        }
    };
    let file = paths.get(word)?.display().to_string();
    rest.starts_with(written).then_some((written, file))
}

/// The `[owner/]repo#n` around the `#` at `hash`, as its span and URL.
fn reference(line: &str, hash: usize, org: Option<&str>) -> Option<(usize, usize, String)> {
    let b = line.as_bytes();
    let digits = b[hash + 1..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count();
    let end = hash + 1 + digits;
    if digits == 0
        || b.get(end)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
    {
        return None;
    }
    let name = |c: &u8| c.is_ascii_alphanumeric() || b"._-/".contains(c);
    let mut start = hash - b[..hash].iter().rev().take_while(|c| name(c)).count();
    start += b[start..hash]
        .iter()
        .take_while(|c| b"._-/".contains(c))
        .count();
    if b[..start]
        .last()
        .is_some_and(|c| !c.is_ascii_whitespace() && !b"(*_~\"'".contains(c))
    {
        return None;
    }
    let repo = &line[start..hash];
    let path = match repo.split_once('/') {
        Some((owner, name)) if !owner.is_empty() && !name.is_empty() && !name.contains('/') => {
            repo.to_string()
        }
        None if repo.bytes().any(|c| c.is_ascii_alphabetic()) => format!("{}/{repo}", org?),
        _ => return None,
    };
    let url = format!("{GITHUB}{path}/pull/{}", &line[hash + 1..end]);
    Some((start, end, url))
}

/// Owner, repo, `pull` or `issues`, and number of a GitHub issue or PR URL.
fn target(url: &str) -> Option<(&str, &str, &str, &str)> {
    let mut parts = url.strip_prefix(GITHUB)?.split('/');
    let (owner, repo, kind, tail) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let number = &tail[..tail.bytes().take_while(u8::is_ascii_digit).count()];
    (matches!(kind, "pull" | "issues")
        && !owner.is_empty()
        && !repo.is_empty()
        && !number.is_empty())
    .then_some((owner, repo, kind, number))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linked(text: &str) -> String {
        link(text, Some("acme"), &Paths::new()).into_owned()
    }

    #[test]
    fn paths_become_links_in_code_and_out() {
        let paths = Paths::from([
            ("src/a.rs:4".to_string(), "/w/src/a.rs".into()),
            ("notes.md".to_string(), "/w/my notes.md".into()),
        ]);
        let linked = |text: &str| link(text, None, &paths).into_owned();
        assert_eq!(
            linked("In `src/a.rs:4`, and (notes.md). Not `b.rs`, [notes.md](x) or xnotes.md"),
            "In [`src/a.rs:4`](<file:///w/src/a.rs>), and ([notes.md](<file:///w/my notes.md>)). \
             Not `b.rs`, [notes.md](x) or xnotes.md"
        );
        assert_eq!(linked("```\nnotes.md\n```"), "```\nnotes.md\n```");
    }

    #[test]
    fn bare_refs_become_links() {
        assert_eq!(
            linked("see web#12, then spy16/uplink#21."),
            "see [web#12](https://github.com/acme/web/pull/12), then \
             [spy16/uplink#21](https://github.com/spy16/uplink/pull/21)."
        );
        assert_eq!(
            linked("- [ ] `@you` merge (web#3)"),
            "- [ ] `@you` merge ([web#3](https://github.com/acme/web/pull/3))"
        );
    }

    #[test]
    fn code_links_and_urls_pass() {
        for text in [
            "`web#12`",
            "``a `web#12` b``",
            "[web#12](https://x)",
            "<https://x/web#12>",
            "https://example.com/web#12",
            "## 12",
            "#12 alone",
            "color #8FCBEF",
            "web#12abc",
            "a.b/c/d#1",
            "x:web#1",
        ] {
            assert_eq!(linked(text), text, "{text}");
        }
        assert_eq!(linked("```\nweb#12\n```\n"), "```\nweb#12\n```\n");
    }

    #[test]
    fn wide_characters_pass() {
        assert_eq!(
            linked("café → web#1 — ok"),
            "café → [web#1](https://github.com/acme/web/pull/1) — ok"
        );
    }

    #[test]
    fn bare_repo_needs_an_org() {
        let none = Paths::new();
        assert_eq!(link("web#12", None, &none), "web#12");
        assert_eq!(
            link("o/web#12", None, &none),
            "[o/web#12](https://github.com/o/web/pull/12)"
        );
    }

    #[test]
    fn targets() {
        assert_eq!(
            target("https://github.com/o/r/pull/5/files#diff"),
            Some(("o", "r", "pull", "5"))
        );
        assert_eq!(
            target("https://github.com/o/r/issues/9"),
            Some(("o", "r", "issues", "9"))
        );
        assert_eq!(target("https://github.com/o/r/tree/main"), None);
        assert_eq!(target("https://gitlab.com/o/r/pull/5"), None);
    }
}
