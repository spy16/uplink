//! Paints a [`Terminal`]'s grid, and tells it how many cells its bounds fit.
//!
//! Text is shaped per word rather than per row: a glyph from a fallback font
//! (box drawing, emoji, CJK) has its own advance, so anything that is not
//! ASCII is shaped alone and placed at its own column to keep the grid true.

use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use gpui::{
    App, Bounds, Element, ElementId, Entity, Font, FontFeatures, FontStyle, FontWeight,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, PaintQuad, Pixels, Point,
    ShapedLine, SharedString, Size, Style, TextAlign, TextRun, UnderlineStyle, Window, fill, font,
    outline, point, px, relative, size,
};

use super::Terminal;
use super::palette::Palette;

/// Space between the grid and the element's edge.
pub const PADDING: f32 = 2.0;

pub struct TerminalElement {
    terminal: Entity<Terminal>,
    focused: bool,
}

/// Everything paint draws, worked out in prepaint.
pub struct Frame {
    rects: Vec<PaintQuad>,
    words: Vec<(Point<Pixels>, ShapedLine)>,
    cursor: Option<PaintQuad>,
    line_h: Pixels,
}

impl TerminalElement {
    pub fn new(terminal: Entity<Terminal>, focused: bool) -> Self {
        Self { terminal, focused }
    }
}

impl IntoElement for TerminalElement {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(relative(1.).into(), relative(1.).into()),
            ..Default::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Frame {
        let palette = cx.global::<Palette>().clone();
        let mut mono = font(palette.font_family.clone());
        mono.features = FontFeatures(vec![("calt".into(), 0), ("liga".into(), 0)].into());
        let font_size = px(palette.font_size);
        let font_id = window.text_system().resolve_font(&mono);
        let cell_w = window
            .text_system()
            .advance(font_id, font_size, '0')
            .map(|s| s.width)
            .unwrap_or(font_size * 0.6);
        let cell = size(cell_w, font_size * palette.line_height);

        let origin = bounds.origin + point(px(PADDING), px(PADDING));
        let inner = bounds.size - size(px(2. * PADDING), px(2. * PADDING));
        let cols = (inner.width / cell.width).floor().clamp(2., 1000.) as u16;
        let rows = (inner.height / cell.height).floor().clamp(1., 1000.) as u16;

        self.terminal.update(cx, |terminal, _| {
            terminal.set_grid(cols, rows, origin, cell);
            let mut frame = FrameBuilder {
                palette: &palette,
                mono: &mono,
                font_size,
                origin,
                cell,
                window,
                frame: Frame {
                    rects: Vec::new(),
                    words: Vec::new(),
                    cursor: None,
                    line_h: cell.height,
                },
                word: Word::default(),
            };
            let content = terminal.term.renderable_content();
            let offset = content.display_offset as i32;
            let selection = content.selection;
            for indexed in content.display_iter {
                let row = (indexed.point.line.0 + offset) as usize;
                let selected = selection.is_some_and(|s| s.contains(indexed.point));
                frame.cell(
                    row,
                    indexed.point.column.0,
                    indexed.cell,
                    selected,
                    content.colors,
                );
            }
            frame.flush();
            let cursor = content.cursor;
            let row = cursor.point.line.0 + offset;
            if cursor.shape != CursorShape::Hidden && (0..rows as i32).contains(&row) {
                let at = origin
                    + point(
                        cell.width * cursor.point.column.0 as f32,
                        cell.height * row as f32,
                    );
                frame.frame.cursor =
                    Some(cursor_quad(at, cell, cursor.shape, self.focused, &palette));
            }
            frame.frame
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        frame: &mut Frame,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for rect in frame.rects.drain(..) {
                window.paint_quad(rect);
            }
            for (at, word) in &frame.words {
                let _ = word.paint(*at, frame.line_h, TextAlign::Left, None, window, cx);
            }
            if let Some(cursor) = frame.cursor.take() {
                window.paint_quad(cursor);
            }
        });
    }
}

// ===========================================================================
// Private
// ===========================================================================

struct FrameBuilder<'a> {
    palette: &'a Palette,
    mono: &'a Font,
    font_size: Pixels,
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    window: &'a Window,
    frame: Frame,
    word: Word,
}

/// Consecutive glyphs on one row, shaped as one line.
#[derive(Default)]
struct Word {
    row: usize,
    col: usize,
    cols: usize,
    text: String,
    runs: Vec<TextRun>,
}

impl FrameBuilder<'_> {
    fn cell(
        &mut self,
        row: usize,
        col: usize,
        cell: &alacritty_terminal::term::cell::Cell,
        selected: bool,
        colors: &alacritty_terminal::term::color::Colors,
    ) {
        let flags = cell.flags;
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            return;
        }
        // A selected cell is drawn inverted, as in xterm.
        let (fg, bg) = if flags.contains(Flags::INVERSE) != selected {
            (cell.bg, cell.fg)
        } else {
            (cell.fg, cell.bg)
        };
        let width = if flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };
        if bg != Color::Named(NamedColor::Background) {
            self.rect(row, col, width, self.palette.resolve(bg, colors));
        }

        let underline = flags.intersects(Flags::ALL_UNDERLINES);
        let blank = cell.c == ' ' || cell.c == '\0' || flags.contains(Flags::HIDDEN);
        if blank && !underline {
            self.flush();
            return;
        }
        let alone = !cell.c.is_ascii() || width > 1;
        let joins = !alone
            && !self.word.text.is_empty()
            && self.word.row == row
            && self.word.col + self.word.cols == col;
        if !joins {
            self.flush();
            self.word.row = row;
            self.word.col = col;
        }

        let mut color = self.palette.resolve(fg, colors);
        if flags.contains(Flags::DIM) {
            color = color.opacity(0.7);
        }
        let mut font = self.mono.clone();
        if flags.contains(Flags::BOLD) {
            font.weight = FontWeight::BOLD;
        }
        if flags.contains(Flags::ITALIC) {
            font.style = FontStyle::Italic;
        }
        let underline = underline.then_some(UnderlineStyle {
            color: Some(color),
            thickness: px(1.),
            wavy: flags.contains(Flags::UNDERCURL),
        });
        let ch = if blank { ' ' } else { cell.c };
        self.word.text.push(ch);
        self.word.cols += width;
        match self.word.runs.last_mut() {
            Some(run) if run.color == color && run.font == font && run.underline == underline => {
                run.len += ch.len_utf8();
            }
            _ => self.word.runs.push(TextRun {
                len: ch.len_utf8(),
                font,
                color,
                background_color: None,
                underline,
                strikethrough: None,
            }),
        }
        if alone {
            self.flush();
        }
    }

    /// Extends the previous rect when it ends where this one starts.
    fn rect(&mut self, row: usize, col: usize, width: usize, color: Hsla) {
        let at = self.at(row, col);
        let w = self.cell.width * width as f32;
        if let Some(last) = self.frame.rects.last_mut()
            && last.background == color.into()
            && last.bounds.origin.y == at.y
            && last.bounds.right() == at.x
        {
            last.bounds.size.width += w;
            return;
        }
        self.frame
            .rects
            .push(fill(Bounds::new(at, size(w, self.cell.height)), color));
    }

    fn flush(&mut self) {
        let word = std::mem::take(&mut self.word);
        if word.text.is_empty() {
            return;
        }
        let shaped = self.window.text_system().shape_line(
            SharedString::from(word.text),
            self.font_size,
            &word.runs,
            None,
        );
        self.frame.words.push((self.at(word.row, word.col), shaped));
    }

    fn at(&self, row: usize, col: usize) -> Point<Pixels> {
        self.origin + point(self.cell.width * col as f32, self.cell.height * row as f32)
    }
}

fn cursor_quad(
    at: Point<Pixels>,
    cell: Size<Pixels>,
    shape: CursorShape,
    focused: bool,
    palette: &Palette,
) -> PaintQuad {
    let bounds = match shape {
        CursorShape::Beam => Bounds::new(at, size(px(2.), cell.height)),
        CursorShape::Underline => Bounds::new(
            at + point(px(0.), cell.height - px(2.)),
            size(cell.width, px(2.)),
        ),
        _ => Bounds::new(at, cell),
    };
    if focused {
        fill(bounds, palette.cursor)
    } else {
        outline(bounds, palette.cursor, gpui::BorderStyle::Solid)
    }
}
