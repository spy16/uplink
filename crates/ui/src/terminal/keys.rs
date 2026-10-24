//! What the terminal writes to the pty for a key, a paste, or a wheel notch.

use std::path::PathBuf;

use gpui::Keystroke;

/// The bytes for `keystroke`, or `None` when it is not the terminal's: every
/// ⌘ chord belongs to the app.
///
/// `app_cursor` is DECCKM: arrows, Home and End use SS3 instead of CSI.
pub fn encode(keystroke: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let m = &keystroke.modifiers;
    if m.platform {
        return None;
    }
    // xterm's modifier parameter: 1 + shift + 2·alt + 4·ctrl.
    let param = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;

    let cursor = |end: u8| -> Vec<u8> {
        if param > 1 {
            format!("\x1b[1;{param}{}", end as char).into_bytes()
        } else if app_cursor {
            vec![0x1b, b'O', end]
        } else {
            vec![0x1b, b'[', end]
        }
    };
    let tilde = |n: u8| -> Vec<u8> {
        if param > 1 {
            format!("\x1b[{n};{param}~").into_bytes()
        } else {
            format!("\x1b[{n}~").into_bytes()
        }
    };

    let named = match keystroke.key.as_str() {
        // What Terminal.app sends for ⌥← and ⌥→: readline's word motions.
        "left" if param == 3 => Some(b"\x1bb".to_vec()),
        "right" if param == 3 => Some(b"\x1bf".to_vec()),
        "up" => Some(cursor(b'A')),
        "down" => Some(cursor(b'B')),
        "right" => Some(cursor(b'C')),
        "left" => Some(cursor(b'D')),
        "home" => Some(cursor(b'H')),
        "end" => Some(cursor(b'F')),
        "insert" => Some(tilde(2)),
        "delete" => Some(tilde(3)),
        "pageup" => Some(tilde(5)),
        "pagedown" => Some(tilde(6)),
        "f1" | "f2" | "f3" | "f4" if param == 1 => {
            let n = keystroke.key.as_bytes()[1] - b'1';
            Some(vec![0x1b, b'O', b'P' + n])
        }
        "f5" => Some(tilde(15)),
        "f6" => Some(tilde(17)),
        "f7" => Some(tilde(18)),
        "f8" => Some(tilde(19)),
        "f9" => Some(tilde(20)),
        "f10" => Some(tilde(21)),
        "f11" => Some(tilde(23)),
        "f12" => Some(tilde(24)),
        "tab" if m.shift => Some(b"\x1b[Z".to_vec()),
        _ => None,
    };
    if named.is_some() {
        return named;
    }

    let mut out = match keystroke.key.as_str() {
        // What iTerm sends for ⇧↵, which agents read as a newline in the prompt.
        "enter" if m.shift => vec![0x1b, b'\r'],
        "enter" => vec![b'\r'],
        "tab" => vec![b'\t'],
        "escape" => vec![0x1b],
        "backspace" if m.control => vec![0x08],
        "backspace" => vec![0x7f],
        "space" if m.control => vec![0x00],
        "space" => vec![b' '],
        key if m.control => vec![ctrl(key)?],
        // ⌥ is Meta: the key itself after ESC, not the character macOS
        // composes for it (∫ for ⌥B).
        key if m.alt && key.chars().count() == 1 => key.as_bytes().to_vec(),
        key => {
            let text = keystroke
                .key_char
                .as_deref()
                .filter(|t| !t.is_empty())
                .or((key.chars().count() == 1).then_some(key))?;
            text.as_bytes().to_vec()
        }
    };
    if m.alt {
        out.insert(0, 0x1b);
    }
    Some(out)
}

/// Text for the pty, wrapped as a bracketed paste when the program asked for
/// one. A pasted end marker is dropped so the paste cannot end itself early.
pub fn paste(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text.replace("\x1b[201~", "");
    if bracketed {
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.into_bytes()
    }
}

/// Paths as a shell reads them, each with a space after, the way a terminal
/// types a dropped file.
pub fn paths(paths: &[PathBuf]) -> String {
    let mut out = String::new();
    for path in paths {
        for c in path.to_string_lossy().chars() {
            if !(c.is_alphanumeric() || "/._-+,:@%=~".contains(c)) {
                out.push('\\');
            }
            out.push(c);
        }
        out.push(' ');
    }
    out
}

/// One arrow key up or down, as DECCKM (`app_cursor`) has it.
pub fn arrow(up: bool, app_cursor: bool) -> Vec<u8> {
    let end = if up { b'A' } else { b'B' };
    vec![0x1b, if app_cursor { b'O' } else { b'[' }, end]
}

/// A mouse-wheel notch reported at a 0-based cell, as SGR (`ESC [ <`) or the
/// legacy X10 form.
pub fn wheel(up: bool, col: usize, row: usize, sgr: bool) -> Vec<u8> {
    let button = if up { 64u8 } else { 65 };
    if sgr {
        format!("\x1b[<{button};{};{}M", col + 1, row + 1).into_bytes()
    } else {
        // X10 adds 32 to each field and stops at 255.
        let at = |v: usize| (v + 33).min(255) as u8;
        vec![0x1b, b'[', b'M', button + 32, at(col), at(row)]
    }
}

/// Ctrl + key in caret notation.
fn ctrl(key: &str) -> Option<u8> {
    let [c] = key.as_bytes() else { return None };
    match c {
        b'a'..=b'z' => Some(c - b'a' + 1),
        b'@' | b'2' => Some(0),
        b'[' | b'3' => Some(0x1b),
        b'\\' | b'4' => Some(0x1c),
        b']' | b'5' => Some(0x1d),
        b'^' | b'6' => Some(0x1e),
        b'_' | b'/' | b'7' => Some(0x1f),
        b'?' | b'8' => Some(0x7f),
        _ => None,
    }
}
