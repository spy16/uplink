//! Frontmatter — uplink's runtime, and nothing a human reads.
//!
//! A deliberately small slice of YAML: a flat block of `key: value` scalars.
//! That is all uplink writes, so that is all this parses. Unknown keys are kept
//! in order and written back untouched, so a newer uplink's field survives a
//! round trip through an older one.

// ===== constants =====

const FENCE: &str = "---";
/// Values that would be ambiguous unquoted when written back.
const NEEDS_QUOTE: &[char] = &['#', '&', '*', '!', '|', '>', '%', '@', '`', '{', '[', ','];

// ===== public types =====

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frontmatter {
    entries: Vec<(String, String)>,
}

// ===== public API =====

impl Frontmatter {
    /// Parses the inside of a `---` block. Lines that are not `key: value` are
    /// skipped rather than failing: a malformed unit should still show up on
    /// the board, missing a field, instead of vanishing.
    pub fn parse(block: &str) -> Self {
        let mut entries = Vec::new();
        for line in block.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            let k = k.trim();
            if k.is_empty() {
                continue;
            }
            entries.push((k.to_string(), unquote(v.trim()).to_string()));
        }
        Self { entries }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// `true` only for a literal `true`; anything else, including absence, is
    /// false. A flag that cannot be read is a flag that is not set.
    pub fn flag(&self, key: &str) -> bool {
        self.get(key)
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
    }

    /// Sets a key, keeping its position if it already exists so writes don't
    /// shuffle the block.
    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        match self.entries.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = value,
            None => self.entries.push((key.to_string(), value)),
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.entries.retain(|(k, _)| k != key);
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(k, _)| k.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The whole block including both fences and a trailing newline. Empty
    /// when there is nothing to write, so a unit with no runtime state carries
    /// no frontmatter at all.
    pub fn render(&self) -> String {
        if self.entries.is_empty() {
            return String::new();
        }
        let mut out = String::from(FENCE);
        out.push('\n');
        for (k, v) in &self.entries {
            out.push_str(k);
            out.push_str(": ");
            out.push_str(&quote(v));
            out.push('\n');
        }
        out.push_str(FENCE);
        out.push('\n');
        out
    }
}

/// Finds a leading frontmatter block, returning its contents and the span of
/// the whole thing including both fences and the newline after the closing
/// one — which is what a writer replaces.
pub fn split(src: &str) -> Option<(&str, usize)> {
    let first = src.lines().next()?;
    if first.trim_end() != FENCE {
        return None;
    }
    let open = first.len() + 1;
    let rest = src.get(open..)?;
    let mut at = open;
    for line in rest.lines() {
        if line.trim_end() == FENCE {
            let end = (at + line.len() + 1).min(src.len());
            return Some((&src[open..at], end));
        }
        at += line.len() + 1;
    }
    None
}

// ===== private =====

fn unquote(v: &str) -> &str {
    let bytes = v.as_bytes();
    if bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
    {
        return &v[1..v.len() - 1];
    }
    v
}

fn quote(v: &str) -> String {
    let risky = v.is_empty()
        || v.starts_with(NEEDS_QUOTE)
        || v.contains(": ")
        || v.ends_with(':')
        || v.trim() != v;
    if risky {
        format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        v.to_string()
    }
}
