//! What the terminal writes to the pty for a key, a paste, or a wheel notch.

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
        "enter" => vec![b'\r'],
        "tab" => vec![b'\t'],
        "escape" => vec![0x1b],
        "backspace" if m.control => vec![0x08],
        "backspace" => vec![0x7f],
        "space" if m.control => vec![0x00],
        "space" => vec![b' '],
        key if m.control => vec![ctrl(key)?],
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

#[cfg(test)]
mod tests {
    use super::*;

    fn key(spec: &str) -> Option<Vec<u8>> {
        encode(&Keystroke::parse(spec).unwrap(), false)
    }

    #[test]
    fn printable_keys_send_their_text() {
        assert_eq!(key("a"), Some(b"a".to_vec()));
        assert_eq!(key("shift-a->A"), Some(b"A".to_vec()));
        assert_eq!(key("/"), Some(b"/".to_vec()));
        assert_eq!(key("capslock"), None);
    }

    #[test]
    fn command_chords_belong_to_the_app() {
        assert_eq!(key("cmd-k"), None);
        assert_eq!(key("cmd-enter"), None);
    }

    #[test]
    fn control_and_alt() {
        assert_eq!(key("ctrl-c"), Some(vec![0x03]));
        assert_eq!(key("ctrl-u"), Some(vec![0x15]));
        assert_eq!(key("ctrl-space"), Some(vec![0x00]));
        assert_eq!(key("ctrl-1"), None);
        assert_eq!(key("alt-b"), Some(vec![0x1b, b'b']));
        assert_eq!(key("alt-enter"), Some(vec![0x1b, b'\r']));
    }

    #[test]
    fn special_keys() {
        assert_eq!(key("enter"), Some(b"\r".to_vec()));
        assert_eq!(key("escape"), Some(vec![0x1b]));
        assert_eq!(key("backspace"), Some(vec![0x7f]));
        assert_eq!(key("shift-tab"), Some(b"\x1b[Z".to_vec()));
        assert_eq!(key("f1"), Some(b"\x1bOP".to_vec()));
        assert_eq!(key("f5"), Some(b"\x1b[15~".to_vec()));
        assert_eq!(key("pageup"), Some(b"\x1b[5~".to_vec()));
    }

    #[test]
    fn cursor_keys_follow_decckm_and_carry_modifiers() {
        assert_eq!(key("up"), Some(b"\x1b[A".to_vec()));
        let up = Keystroke::parse("up").unwrap();
        assert_eq!(encode(&up, true), Some(b"\x1bOA".to_vec()));
        assert_eq!(key("shift-up"), Some(b"\x1b[1;2A".to_vec()));
        assert_eq!(key("ctrl-left"), Some(b"\x1b[1;5D".to_vec()));
        assert_eq!(key("shift-delete"), Some(b"\x1b[3;2~".to_vec()));
    }

    #[test]
    fn paste_brackets_and_strips_the_end_marker() {
        assert_eq!(paste("hi", false), b"hi".to_vec());
        assert_eq!(paste("hi", true), b"\x1b[200~hi\x1b[201~".to_vec());
        assert_eq!(paste("a\x1b[201~b", true), b"\x1b[200~ab\x1b[201~".to_vec());
    }

    #[test]
    fn wheel_reports() {
        assert_eq!(wheel(true, 0, 0, true), b"\x1b[<64;1;1M".to_vec());
        assert_eq!(wheel(false, 9, 4, true), b"\x1b[<65;10;5M".to_vec());
        assert_eq!(wheel(true, 0, 0, false), vec![0x1b, b'[', b'M', 96, 33, 33]);
        assert_eq!(wheel(true, 500, 0, false)[4], 255);
    }
}
