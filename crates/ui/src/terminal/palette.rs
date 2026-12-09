//! Terminal colours and font.

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui::{Global, Hsla, SharedString};

/// What every terminal paints with. One per app, as a gpui global.
#[derive(Debug, Clone)]
pub struct Palette {
    pub foreground: Hsla,
    pub background: Hsla,
    pub cursor: Hsla,
    /// ANSI 0–15: the eight colours, then their bright variants.
    pub ansi: [Hsla; 16],
    pub font_family: SharedString,
    pub font_size: f32,
    /// Row height as a multiple of `font_size`.
    pub line_height: f32,
}

impl Global for Palette {}

impl Palette {
    pub fn dark() -> Self {
        Self {
            foreground: hex(0xd4d4d8),
            background: hex(0x1e1f22),
            cursor: hex(0xd4d4d8).opacity(0.5),
            ansi: [
                0x1e1f22, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xabb2bf,
                0x5c6370, 0xf28b94, 0xb5e09a, 0xf2d49b, 0x8cc8f8, 0xdca0ef, 0x7fd0da, 0xf0f0f0,
            ]
            .map(hex),
            font_family: "Menlo".into(),
            font_size: 13.0,
            line_height: 1.4,
        }
    }

    /// For light mode: white and bright white are greys, so text a program
    /// draws in them still reads on the light background.
    pub fn light() -> Self {
        Self {
            foreground: hex(0x24292f),
            background: hex(0xfbfbfd),
            cursor: hex(0x24292f).opacity(0.5),
            ansi: [
                0x24292f, 0xcf222e, 0x116329, 0x4d2d00, 0x0969da, 0x8250df, 0x1b7c83, 0x6e7781,
                0x57606a, 0xa40e26, 0x1a7f37, 0x633c01, 0x218bff, 0xa475f9, 0x3192aa, 0x8c959f,
            ]
            .map(hex),
            ..Self::dark()
        }
    }

    /// A cell colour, honouring any palette entry the program redefined (OSC 4).
    pub fn resolve(&self, color: Color, overrides: &Colors) -> Hsla {
        match color {
            Color::Spec(rgb) => from_rgb(rgb),
            Color::Indexed(ix) => overrides[ix as usize]
                .map(from_rgb)
                .unwrap_or_else(|| self.indexed(ix)),
            Color::Named(name) => {
                if let Some(rgb) = overrides[name] {
                    return from_rgb(rgb);
                }
                match name {
                    NamedColor::Foreground | NamedColor::BrightForeground => self.foreground,
                    NamedColor::DimForeground => self.foreground.opacity(0.7),
                    NamedColor::Background => self.background,
                    NamedColor::Cursor => self.cursor,
                    dim if dim as usize >= NamedColor::DimBlack as usize => {
                        self.ansi[dim as usize - NamedColor::DimBlack as usize].opacity(0.7)
                    }
                    base => self.ansi[base as usize],
                }
            }
        }
    }

    fn indexed(&self, ix: u8) -> Hsla {
        let (r, g, b) = xterm_rgb(ix);
        match ix {
            0..=15 => self.ansi[ix as usize],
            _ => hex((r as u32) << 16 | (g as u32) << 8 | b as u32),
        }
    }
}

/// The xterm 256-colour table above the 16 ANSI slots: a 6×6×6 cube, then a
/// 24-step grey ramp.
fn xterm_rgb(ix: u8) -> (u8, u8, u8) {
    let level = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
    match ix {
        0..=15 => (0, 0, 0),
        16..=231 => {
            let i = ix - 16;
            (level(i / 36), level(i / 6 % 6), level(i % 6))
        }
        _ => {
            let v = 8 + 10 * (ix - 232);
            (v, v, v)
        }
    }
}

fn hex(rgb: u32) -> Hsla {
    gpui::rgb(rgb).into()
}

fn from_rgb(c: Rgb) -> Hsla {
    hex((c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32)
}
