//! The look: a backdrop (your images or a plain fill) under a scrim, and
//! panels floating over it. Every number and colour a view paints with comes
//! from here. The tokens ship in `assets/appearance/`: `base.toml` and a frame
//! style for the shapes, a palette for the colours of the light or dark mode.
//! A theme (`themes/<id>.toml`, or `~/.uplink/themes/<id>.toml`) is a set of
//! `[appearance]` keys with colour, layout and terminal overrides; the
//! `[appearance]` section of the base config picks one and wins over it.

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
    App, BoxShadow, Context, DefiniteLength, FontWeight, Global, Hsla, Image, ImageFormat,
    ImageSource, Rgba, SharedString, Styled, Subscription, WindowAppearance, point, px, relative,
    rgb,
};
use gpui_kit::base::text::{TextViewDefaults, TextViewStyle};
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::{Theme, ThemeMode};
use serde::{Deserialize, Deserializer};
use uplink_api::Lane;
use uplink_api::core::{config, theme};

// ===== constants =====

const BASE: &str = include_str!("../assets/appearance/base.toml");
const DARK: &str = include_str!("../assets/appearance/palette-dark.toml");
const LIGHT: &str = include_str!("../assets/appearance/palette-light.toml");
/// Themes of your own, under the home folder.
const FRAMES: [(&str, &str); 11] = [
    (
        "solid",
        include_str!("../assets/appearance/frame-solid.toml"),
    ),
    (
        "rounded",
        include_str!("../assets/appearance/frame-rounded.toml"),
    ),
    (
        "tight",
        include_str!("../assets/appearance/frame-tight.toml"),
    ),
    (
        "flush",
        include_str!("../assets/appearance/frame-flush.toml"),
    ),
    ("rail", include_str!("../assets/appearance/frame-rail.toml")),
    ("zen", include_str!("../assets/appearance/frame-zen.toml")),
    (
        "glass",
        include_str!("../assets/appearance/frame-glass.toml"),
    ),
    (
        "cockpit",
        include_str!("../assets/appearance/frame-cockpit.toml"),
    ),
    ("dock", include_str!("../assets/appearance/frame-dock.toml")),
    (
        "float",
        include_str!("../assets/appearance/frame-float.toml"),
    ),
    (
        "float-bottom",
        include_str!("../assets/appearance/frame-float-bottom.toml"),
    ),
];
const DEFAULT_FRAME: &str = "solid";
const FALLBACK_UI: &str = ".SystemUIFont";
const FALLBACK_MONO: [&str; 2] = ["SF Mono", "Menlo"];
const IMAGE_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
/// How often a folder of backdrops turns over when config does not say.
const DEFAULT_ROTATE_MINUTES: u64 = 30;
/// The most lightness the accent keeps in light mode, so it reads on white.
const LIGHT_ACCENT_L: f32 = 0.42;

// ===== public types =====

#[derive(Clone)]
pub struct Appearance {
    pub mode: Mode,
    pub frame: Frame,
    pub base: Base,
    pub accent: Accent,
    /// Every image the backdrop cycles through, and the one on show.
    pub backdrops: Rc<Vec<ImageSource>>,
    /// A plain colour in place of the images.
    pub fill: Option<Hsla>,
    pub at: usize,
    /// How often the backdrop moves to the next image, when there are several.
    pub rotate: Option<Duration>,
    pub density: Density,
    pub board: BoardLayout,
    pub scrim_boost: f32,
    /// The token fonts, or the system's when they are not installed.
    pub font: SharedString,
    pub mono: SharedString,
    settings: Rc<Settings>,
    /// The backdrop's accent as given, before the mode adjusts it.
    given: Accent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

/// `[appearance.board]`: what sits beside the board's one list, and how it splits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct BoardLayout {
    /// The selected unit's tasks and PRs beside the list.
    pub preview: bool,
    pub group: Group,
}

/// How Your turn is split.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    #[default]
    Lane,
    /// By how long each unit has waited on you.
    Age,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Sidebar,
    Toolbar,
    Card,
    Reading,
    Terminal,
    HintBar,
    Overlay,
}

/// The backdrop's accent and what the design derives from it.
#[derive(Debug, Clone, Copy)]
pub struct Accent {
    pub accent: Hsla,
    pub soft: Hsla,
    pub line: Hsla,
    pub glow: Hsla,
    /// Text on an accent fill.
    pub ink: Hsla,
}

/// A colour, written `"#RRGGBB"` or `{ color = "#RRGGBB", alpha = .5 }`.
#[derive(Debug, Clone, Copy)]
pub struct Color(pub Hsla);

// ----- frame-<id>.toml -----

#[derive(Debug, Clone, Deserialize)]
pub struct Frame {
    pub layout: Layout,
    pub radius: Radius,
    pub panel: PanelStyle,
    pub surface_alpha: SurfaceAlpha,
    pub scrim: Scrim,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Layout {
    pub window_inset: f32,
    pub panel_gap: f32,
    pub sidebar_width: f32,
    /// Top, right, bottom, left.
    pub sidebar_padding: [f32; 4],
    pub panel_padding_x: f32,
    pub separator: Separator,
    pub nav_active: NavActive,
    pub toolbar_mode: ToolbarMode,
    pub toolbar_height: f32,
    pub toolbar_title_layout: TitleLayout,
    pub toolbar_title_size: f32,
    pub search_width: f32,
    pub search_height: f32,
    pub status_strip_height: f32,
    pub tab_bar_height: f32,
    pub tab_style: TabStyle,
    pub hint_bar_height: f32,
    #[serde(default)]
    pub sidebar: SidebarStyle,
    #[serde(default)]
    pub sidebar_side: Side,
    /// The sidebar as a rail of icons.
    #[serde(default = "rail_width")]
    pub rail_width: f32,
    /// Whether the sidebar sits on a panel or straight on the backdrop.
    #[serde(default = "yes")]
    pub sidebar_panel: bool,
    #[serde(default)]
    pub toolbar: Bar,
    #[serde(default)]
    pub status_bar: Bar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarStyle {
    #[default]
    Full,
    Rail,
    /// A rail as a pill, centred top to bottom.
    Float,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    Left,
    Right,
    /// A float sidebar only: a row in the middle of the status bar.
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    Top,
    #[default]
    Bottom,
}

/// The toolbar or the status bar: whether it shows, where, on a panel or on
/// the backdrop, and its slots left to right. A slot is `title`, `status`,
/// `hints`, `workspace`, `plugins`, `plugin:<id>`, `<id>.<slot>`, `palette`,
/// `mode` or `spacer`; None keeps the bar's own.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Bar {
    pub show: bool,
    /// The status bar's: under the toolbar, or at the bottom.
    pub position: Position,
    pub panel: bool,
    pub items: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Separator {
    Gap,
    Hairline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavActive {
    Fill,
    EdgeBar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolbarMode {
    Floating,
    Panel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleLayout {
    Stacked,
    Inline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabStyle {
    Pill,
    Segment,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Radius {
    pub panel: f32,
    pub overlay: f32,
    pub control: f32,
    pub button: f32,
    pub chip: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PanelStyle {
    pub border_width: f32,
    pub border: Color,
    pub top_highlight: Color,
    pub shadow: Shadow,
    pub hairline: Color,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Shadow {
    pub offset_y: f32,
    pub blur: f32,
    pub color: Hex,
    pub alpha: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SurfaceAlpha {
    pub sidebar: f32,
    pub toolbar: f32,
    pub card: f32,
    pub reading: f32,
    pub terminal: f32,
    pub hint_bar: f32,
    pub overlay: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Scrim {
    pub base_alpha: f32,
    pub bands: bool,
    pub band_top: Band,
    pub band_bottom: Band,
    pub band_left: Band,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Band {
    pub alpha: f32,
    pub length: f32,
}

// ----- base.toml -----

#[derive(Debug, Clone, Deserialize)]
pub struct Base {
    pub font: Fonts,
    #[serde(rename = "type")]
    pub text_style: TypeScale,
    pub space: Space,
    pub icon: Icons,
    pub text: Text,
    pub surface: Surfaces,
    pub fill: Fills,
    pub status: Statuses,
    pub lane: Lanes,
    pub owner_tag: OwnerTags,
    pub always_mine: AlwaysMine,
    pub syntax: Syntax,
    pub stream: StreamGrid,
    pub accent_derive: AccentDerive,
    pub keycap: Keycap,
    pub selection: Selection,
    pub rows: Rows,
    pub progress_pips: Pips,
    pub switch: Switch,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Fonts {
    pub ui: String,
    pub mono: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TypeScale {
    pub display: TextStyle,
    pub title: TextStyle,
    pub heading: TextStyle,
    pub section: TextStyle,
    pub row_title: TextStyle,
    pub body: TextStyle,
    pub meta: TextStyle,
    pub label: TextStyle,
    pub mono_meta: TextStyle,
    pub code: TextStyle,
    pub terminal: TextStyle,
    pub prose: TextStyle,
    pub stream: TextStyle,
    pub editor: TextStyle,
    pub keycap: TextStyle,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    pub size: f32,
    pub weight: f32,
    /// A multiple of the size.
    pub line: Option<f32>,
    pub line_px: Option<f32>,
    pub uppercase: bool,
    /// `mono`, or the UI font when absent.
    pub family: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Space {
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub xxl: f32,
    pub section: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Icons {
    pub size: f32,
    pub size_small: f32,
    pub tile: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Text {
    pub primary: Color,
    pub chrome: Color,
    pub secondary: Color,
    pub tertiary: Color,
    pub disabled: Color,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Surfaces {
    pub sidebar: Color,
    pub toolbar: Color,
    pub card: Color,
    pub reading: Color,
    pub terminal: Color,
    /// Inset wells: code excerpts, fields.
    pub well: Color,
    pub hint_bar: Color,
    pub overlay: Color,
    pub scrim: Color,
    pub veil: Color,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Fills {
    pub raised: Color,
    pub hover: Color,
    pub inset_card: Color,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Statuses {
    pub ok: Status,
    pub warn: Status,
    pub danger: Status,
    pub working: Status,
    pub owed: Status,
    pub deferred: Status,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Status {
    pub color: Color,
    pub tint_alpha: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Lanes {
    pub your_turn: Color,
    pub working: Color,
    pub owed: Color,
    pub deferred: Color,
    pub ready: Color,
    pub needs_you: Color,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OwnerTags {
    pub agent: Tag,
    pub other: Tag,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Tag {
    pub color: Color,
    pub tint: Hex,
    pub tint_alpha: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AlwaysMine {
    pub background: Color,
    pub border: Color,
    pub title: Color,
    pub text: Color,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Syntax {
    pub keyword: Color,
    pub function: Color,
    pub string: Color,
    pub number: Color,
    pub plain: Color,
    pub line_number: Color,
    pub md_marker: Color,
    pub md_code: Color,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StreamGrid {
    pub measure: f32,
    pub pad_x: f32,
    pub gutter: f32,
    pub turn_gap: f32,
    pub block_gap: f32,
    pub row: f32,
    pub clamp_lines: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AccentDerive {
    pub accent: Hex,
    pub ink: Hex,
    pub soft_alpha: f32,
    pub line_alpha: f32,
    pub glow_alpha: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Keycap {
    pub height: f32,
    pub min_width: f32,
    pub padding_x: f32,
    pub border_width: f32,
    pub border_bottom_width: f32,
    pub fill: Color,
    pub border: Color,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Selection {
    pub inactive_fill: Color,
    pub inactive_border: Color,
    pub show_enter_keycap: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Rows {
    pub board_comfortable: RowMetric,
    pub board_compact: RowMetric,
    pub review: RowMetric,
    pub palette_item: RowMetric,
    pub rule_row: RowMetric,
    pub nav_item: RowMetric,
    pub pinned_item: RowMetric,
    pub job_row: RowMetric,
    pub note_item: RowMetric,
    pub task_row: RowMetric,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub struct RowMetric {
    pub height: f32,
    pub padding: f32,
    pub padding_y: f32,
    pub tile: f32,
    pub two_line: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Pips {
    pub width: f32,
    pub height: f32,
    pub gap: f32,
    pub empty: Color,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Switch {
    pub width: f32,
    pub height: f32,
    pub off: SwitchOff,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SwitchOff {
    pub track: Hex,
    pub track_alpha: f32,
    pub knob: Hex,
    pub knob_alpha: f32,
}

/// An opaque `"#RRGGBB"`.
#[derive(Debug, Clone, Copy)]
pub struct Hex(pub Hsla);

// ===== public API =====

/// The look in force.
pub fn get(cx: &App) -> Rc<Appearance> {
    cx.global::<Current>().0.clone()
}

/// Builds the look `config` (the `[appearance]` table) asks for. A value it
/// does not know falls back to the default, with a warning.
pub fn init(config: &toml::Table, cx: &mut App) {
    let mut config = config.clone();
    if let Some(id) = config.get("theme").and_then(|t| t.as_str()) {
        match theme(id) {
            Some(mut theme) => {
                merge(&mut theme, &config);
                config = theme;
            }
            None => eprintln!("uplink: no theme {id:?}"),
        }
    }
    let settings: Settings = toml::Value::Table(config).try_into().unwrap_or_else(|e| {
        eprintln!("uplink: [appearance]: {e}");
        Settings::default()
    });
    let mode = settings.mode.unwrap_or_else(|| system(cx));
    let (frame, base) = shapes(&settings, mode);
    let (images, fill, given) = backdrop(&settings, &base);
    let rotate = (images.len() > 1)
        .then(|| settings.rotate_minutes.unwrap_or(DEFAULT_ROTATE_MINUTES))
        .filter(|&m| m > 0)
        .map(|m| Duration::from_secs(m * 60));
    // The image for this stretch of the clock, so a restart keeps it.
    let at = rotate.map_or(0, |every| {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        (now.as_secs() / every.as_secs()) as usize % images.len()
    });
    let names = cx.text_system().all_font_names();
    let installed = |name: &str| names.iter().any(|n| n == name);
    let font = if installed(&base.font.ui) {
        base.font.ui.clone()
    } else {
        FALLBACK_UI.into()
    };
    let mono = std::iter::once(base.font.mono.as_str())
        .chain(FALLBACK_MONO)
        .find(|f| installed(f))
        .unwrap_or(FALLBACK_MONO[1])
        .to_string();
    set(
        Appearance {
            mode,
            frame,
            base,
            accent: tuned(given, mode, &settings),
            backdrops: Rc::new(images),
            fill,
            at,
            rotate,
            density: settings.density,
            board: settings.board,
            scrim_boost: settings.scrim_boost,
            font: font.into(),
            mono: mono.into(),
            settings: Rc::new(settings),
            given,
        },
        cx,
    );
}

/// The newest change to the config file or a theme file.
pub fn stamp() -> Option<SystemTime> {
    let themes = std::fs::read_dir(config::expand(Path::new(theme::DIR)))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path());
    std::iter::once(config::base_path())
        .chain(themes)
        .filter_map(|p| p.metadata().ok()?.modified().ok())
        .max()
}

/// Switches between light and dark, until the next start. A theme is one
/// or the other.
pub fn toggle_mode(cx: &mut App) {
    if get(cx).themed() {
        return;
    }
    let mode = match get(cx).mode {
        Mode::Dark => Mode::Light,
        Mode::Light => Mode::Dark,
    };
    switch(mode, cx);
}

/// Follows the system's light or dark, unless config names a mode.
pub fn follow_system(cx: &mut App) {
    if get(cx).settings.mode.is_none() {
        switch(system(cx), cx);
    }
}

/// Calls `f` whenever the look changes.
pub fn observe<T: 'static>(
    cx: &mut Context<T>,
    f: impl FnMut(&mut T, &mut Context<T>) + 'static,
) -> Subscription {
    cx.observe_global::<Current>(f)
}

/// Shows the next image of a backdrop folder.
pub fn next_backdrop(cx: &mut App) {
    let current = get(cx);
    if current.backdrops.len() < 2 {
        return;
    }
    let mut next = (*current).clone();
    next.at = (next.at + 1) % next.backdrops.len();
    cx.set_global(Current(Rc::new(next)));
    cx.refresh_windows();
}

impl Appearance {
    pub fn theme(&self) -> Option<&str> {
        self.settings.theme.as_deref()
    }

    pub fn themed(&self) -> bool {
        self.theme().is_some()
    }

    pub fn backdrop(&self) -> ImageSource {
        self.backdrops[self.at].clone()
    }

    /// A surface's colour at the frame's opacity for it.
    pub fn surface(&self, surface: Surface) -> Hsla {
        let (s, a) = (&self.base.surface, &self.frame.surface_alpha);
        let (color, alpha) = match surface {
            Surface::Sidebar => (s.sidebar, a.sidebar),
            Surface::Toolbar => (s.toolbar, a.toolbar),
            Surface::Card => (s.card, a.card),
            Surface::Reading => (s.reading, a.reading),
            Surface::Terminal => (s.terminal, a.terminal),
            Surface::HintBar => (s.hint_bar, a.hint_bar),
            Surface::Overlay => (s.overlay, a.overlay),
        };
        color.0.alpha(alpha)
    }

    pub fn hairline(&self) -> bool {
        self.frame.layout.separator == Separator::Hairline
    }

    /// A panel's drop shadow and its top highlight; none in a hairline frame.
    pub fn panel_shadow(&self) -> Vec<BoxShadow> {
        if self.hairline() {
            return Vec::new();
        }
        let p = &self.frame.panel;
        vec![
            BoxShadow {
                color: p.shadow.color.0.alpha(p.shadow.alpha),
                offset: point(px(0.), px(p.shadow.offset_y)),
                blur_radius: px(p.shadow.blur),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: p.top_highlight.0,
                offset: point(px(0.), px(1.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
        ]
    }

    /// Applies a type style: family, size, weight and line height.
    pub fn text<E: Styled>(&self, el: E, t: &TextStyle) -> E {
        let family = if t.family.as_deref() == Some("mono") {
            self.mono.clone()
        } else {
            self.font.clone()
        };
        let line: Option<DefiniteLength> = t.line_px.map(|l| px(l).into()).or(t.line.map(relative));
        let el = el
            .font_family(family)
            .text_size(px(t.size))
            .font_weight(FontWeight(t.weight.max(100.)));
        match line {
            Some(l) => el.line_height(l),
            None => el,
        }
    }

    pub fn lane(&self, lane: Lane) -> Hsla {
        let l = &self.base.lane;
        match lane {
            Lane::YourTurn => l.your_turn.0,
            Lane::Working => l.working.0,
            Lane::Owed => l.owed.0,
            Lane::Deferred | Lane::Pinned => l.deferred.0,
        }
    }

    pub fn tint(&self, status: Status) -> Hsla {
        status.color.0.alpha(status.tint_alpha)
    }
}

impl TextStyle {
    /// `s` as this style shows it.
    pub fn case(&self, s: &str) -> String {
        if self.uppercase {
            s.to_uppercase()
        } else {
            s.to_string()
        }
    }
}

impl Color {
    pub fn alpha(self, alpha: f32) -> Hsla {
        self.0.alpha(alpha)
    }
}

// ===== trait impls =====

impl Default for Bar {
    fn default() -> Self {
        Self {
            show: true,
            position: Position::Bottom,
            panel: true,
            items: None,
        }
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Hex(Hex),
            Alpha { color: Hex, alpha: f32 },
        }
        Ok(Color(match Raw::deserialize(d)? {
            Raw::Hex(h) => h.0,
            Raw::Alpha { color, alpha } => color.0.alpha(alpha),
        }))
    }
}

impl<'de> Deserialize<'de> for Hex {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        hex(&s)
            .map(Hex)
            .ok_or_else(|| serde::de::Error::custom(format!("not #RRGGBB: {s}")))
    }
}

// ===== private =====

struct Current(Rc<Appearance>);

impl Global for Current {}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Settings {
    /// An id from `themes/` or `~/.uplink/themes/`.
    theme: Option<String>,
    frame: Option<String>,
    /// `light` or `dark`; the system's when absent.
    mode: Option<Mode>,
    /// A folder of images, one image, or a `#RRGGBB` fill; without one the
    /// window is the palette's scrim colour.
    backdrop: Option<String>,
    /// Over the backdrop's; required with an image of your own.
    accent: Option<String>,
    /// Text on an accent fill.
    ink: Option<String>,
    /// Over the mode's palette, table by table.
    colors: toml::Table,
    /// Over the frame's `[layout]` and `[radius]`.
    layout: toml::Table,
    radius: toml::Table,
    terminal: Option<TerminalColors>,
    density: Density,
    board: BoardLayout,
    scrim_boost: f32,
    /// For a folder of backdrops: minutes on each image; 0 keeps one.
    rotate_minutes: Option<u64>,
    /// Every terminal pane's, in px; rows keep their proportion.
    terminal_font_size: Option<f32>,
    /// Font families, when installed, over the system's.
    font: Option<String>,
    mono: Option<String>,
}

#[derive(Clone, Deserialize)]
struct TerminalColors {
    foreground: Hex,
    /// ANSI 0–15.
    ansi: [Hex; 16],
}

/// The images or the fill, and the accent set: a folder of images, one
/// image, or a `#RRGGBB` fill. Config's accent and ink win over base.toml's.
fn backdrop(settings: &Settings, base: &Base) -> (Vec<ImageSource>, Option<Hsla>, Accent) {
    let d = &base.accent_derive;
    let accent = settings
        .accent
        .as_deref()
        .and_then(hex)
        .unwrap_or(d.accent.0);
    let given = Accent {
        accent,
        soft: accent.alpha(d.soft_alpha),
        line: accent.alpha(d.line_alpha),
        glow: accent.alpha(d.glow_alpha),
        ink: settings.ink.as_deref().and_then(hex).unwrap_or(d.ink.0),
    };
    let Some(want) = settings.backdrop.as_deref() else {
        return (Vec::new(), None, given);
    };
    if let Some(fill) = hex(want) {
        return (Vec::new(), Some(fill), given);
    }
    let path = uplink_api::core::config::expand(Path::new(want));
    let mut files: Vec<_> = match std::fs::read_dir(&path) {
        Ok(dir) => dir.flatten().map(|e| e.path()).collect(),
        Err(_) => vec![path.clone()],
    };
    files.sort();
    let images: Vec<ImageSource> = files
        .iter()
        .filter_map(|f| {
            let ext = f.extension()?.to_str()?.to_lowercase();
            if !IMAGE_EXTENSIONS.contains(&ext.as_str()) {
                return None;
            }
            let format = match ext.as_str() {
                "png" => ImageFormat::Png,
                "webp" => ImageFormat::Webp,
                _ => ImageFormat::Jpeg,
            };
            std::fs::read(f)
                .inspect_err(|e| eprintln!("uplink: backdrop {}: {e}", f.display()))
                .ok()
                .map(|bytes| image(format, bytes))
        })
        .collect();
    if images.is_empty() {
        eprintln!("uplink: no backdrop images at {}", path.display());
    }
    (images, None, given)
}

/// The frame and the base tokens, with the mode's palette over them.
fn shapes(settings: &Settings, mode: Mode) -> (Frame, Base) {
    let mut palette: toml::Table = toml::from_str(match mode {
        Mode::Dark => DARK,
        Mode::Light => LIGHT,
    })
    .expect("palette-*.toml");
    merge(&mut palette, &settings.colors);
    let mut base: toml::Table = toml::from_str(BASE).expect("base.toml");
    merge(&mut base, &palette);
    let mut base: Base = toml::Value::Table(base).try_into().expect("base tokens");
    if let Some(f) = &settings.font {
        base.font.ui = f.clone();
    }
    if let Some(f) = &settings.mono {
        base.font.mono = f.clone();
    }
    if let Some(size) = settings.terminal_font_size {
        let term = &mut base.text_style.terminal;
        term.line_px = term.line_px.map(|l| l * size / term.size);
        term.size = size;
    }
    let frame = settings.frame.as_deref().unwrap_or(DEFAULT_FRAME);
    let frame = FRAMES
        .iter()
        .find(|(id, _)| *id == frame)
        .unwrap_or_else(|| {
            eprintln!("uplink: no frame style {frame:?}; using {DEFAULT_FRAME}");
            &FRAMES[0]
        })
        .1;
    let mut frame: toml::Table = toml::from_str(frame).expect("frame-*.toml");
    let mut over = toml::Table::new();
    if let Some(panel) = palette.get("panel") {
        over.insert("panel".into(), panel.clone());
    }
    over.insert("layout".into(), settings.layout.clone().into());
    over.insert("radius".into(), settings.radius.clone().into());
    merge(&mut frame, &over);
    let frame: Frame = toml::Value::Table(frame).try_into().unwrap_or_else(|e| {
        eprintln!("uplink: [appearance] layout: {e}");
        let plain = FRAMES
            .iter()
            .find(|(id, _)| *id == DEFAULT_FRAME)
            .expect("frame");
        toml::from_str(plain.1).expect("frame tokens")
    });
    (frame, base)
}

/// Lays `over` onto `into`, table by table.
fn merge(into: &mut toml::Table, over: &toml::Table) {
    for (key, value) in over {
        match (into.get_mut(key), value) {
            (Some(toml::Value::Table(a)), toml::Value::Table(b)) => merge(a, b),
            _ => {
                into.insert(key.clone(), value.clone());
            }
        }
    }
}

/// The accent as `mode` shows it: darkened on light surfaces, with white ink.
/// An accent config or a theme names is taken as it is.
fn tuned(given: Accent, mode: Mode, settings: &Settings) -> Accent {
    if mode == Mode::Dark {
        return given;
    }
    let accent = match settings.accent {
        Some(_) => readable(given.accent),
        None => Hsla {
            l: given.accent.l.min(LIGHT_ACCENT_L),
            ..given.accent
        },
    };
    Accent {
        accent,
        soft: accent.alpha(given.soft.a),
        line: accent.alpha(given.line.a),
        glow: accent.alpha(given.glow.a),
        ink: gpui::white(),
    }
}

/// `c` darkened until text in it reads on white, at 4.5:1.
fn readable(mut c: Hsla) -> Hsla {
    while luminance(c) > 0.183 && c.l > 0.05 {
        c.l -= 0.02;
    }
    c
}

/// WCAG relative luminance.
fn luminance(c: Hsla) -> f32 {
    let Rgba { r, g, b, .. } = c.into();
    let lin = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

fn system(cx: &App) -> Mode {
    match cx.window_appearance() {
        WindowAppearance::Light | WindowAppearance::VibrantLight => Mode::Light,
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Mode::Dark,
    }
}

fn switch(mode: Mode, cx: &mut App) {
    let current = get(cx);
    if current.mode == mode {
        return;
    }
    let (frame, base) = shapes(&current.settings, mode);
    let next = Appearance {
        mode,
        frame,
        base,
        accent: tuned(current.given, mode, &current.settings),
        ..(*current).clone()
    };
    set(next, cx);
    cx.refresh_windows();
}

/// Makes `a` the look in force, and gives gpui-kit's widgets and the
/// terminals the same colours.
fn set(a: Appearance, cx: &mut App) {
    let term = &a.base.text_style.terminal;
    let dark = a.mode == Mode::Dark;
    let mut palette = if dark {
        crate::terminal::palette::Palette::dark()
    } else {
        crate::terminal::palette::Palette::light()
    };
    if let Some(t) = &a.settings.terminal {
        palette.foreground = t.foreground.0;
        palette.ansi = t.ansi.map(|c| c.0);
    }
    cx.set_global(crate::terminal::palette::Palette {
        background: a.base.surface.terminal.0,
        cursor: a.accent.accent.alpha(0.7),
        font_family: a.mono.clone(),
        font_size: term.size,
        line_height: term.line_px.map_or(1.4, |l| l / term.size),
        ..palette
    });
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    let kit = Theme::global_mut(cx);
    kit.font_family = a.font.clone();
    kit.mono_font_family = a.mono.clone();
    kit.caret = a.accent.accent;
    kit.selection = a.accent.accent.alpha(0.3);
    kit.ring = a.accent.line;
    kit.foreground = a.base.text.primary.0;
    kit.muted_foreground = a.base.text.tertiary.0;
    kit.link = a.accent.accent;
    kit.border = a.frame.panel.hairline.0;
    if let Some(h) = highlight(&a.base.syntax, dark) {
        kit.highlight_theme = h;
    }
    Theme::sync_base(cx);
    let defaults = cx
        .global::<TextViewDefaults>()
        .clone()
        .with_style(prose(&a));
    cx.set_global(defaults);
    cx.set_global(Current(Rc::new(a)));
}

/// Rendered Markdown in the look's colours, headings close to the body size.
fn prose(a: &Appearance) -> TextViewStyle {
    let radius = px(a.frame.radius.control);
    let mut block = gpui::StyleRefinement::default();
    block.corner_radii.top_left = Some(radius.into());
    block.corner_radii.top_right = Some(radius.into());
    block.corner_radii.bottom_left = Some(radius.into());
    block.corner_radii.bottom_right = Some(radius.into());
    let heading = a.base.text_style.heading.size;
    let body = a.base.text_style.stream.size;
    TextViewStyle::default()
        .with_foreground(a.base.text.primary.0)
        .with_muted_foreground(a.base.text.tertiary.0)
        .with_link(a.accent.accent)
        .with_selection(a.accent.accent.alpha(0.3))
        .with_code_background(a.base.surface.well.0)
        .with_border(a.frame.panel.hairline.0)
        .with_code_block(block.clone())
        .with_table(block)
        .with_table_head(gpui::StyleRefinement::default().bg(a.base.fill.inset_card.0))
        .with_inline_code(gpui::HighlightStyle {
            background_color: Some(a.base.fill.raised.0),
            ..Default::default()
        })
        .with_heading(move |level| {
            let size = match level {
                1 => heading,
                2 => (heading + body) / 2.,
                _ => body,
            };
            gpui::StyleRefinement::default()
                .text_size(px(size))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .with_dark(a.mode == Mode::Dark)
}

/// Code blocks in the palette's syntax colours.
fn highlight(s: &Syntax, dark: bool) -> Option<Arc<HighlightTheme>> {
    let hex = |c: &Color| {
        let c = Rgba::from(c.0);
        let b = |v: f32| (v * 255.).round() as u8;
        format!("#{:02x}{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b), b(c.a))
    };
    let style = |c: &Color| serde_json::json!({ "color": hex(c) });
    let syntax = serde_json::json!({
        "keyword": style(&s.keyword),
        "function": style(&s.function),
        "type": style(&s.function),
        "constructor": style(&s.function),
        "string": style(&s.string),
        "number": style(&s.number),
        "boolean": style(&s.number),
        "constant": style(&s.number),
        "comment": style(&s.line_number),
        "punctuation": style(&s.md_marker),
        "variable": style(&s.plain),
        "property": style(&s.plain),
    });
    serde_json::from_value(serde_json::json!({
        "name": "uplink",
        "appearance": if dark { "dark" } else { "light" },
        "style": { "syntax": syntax },
    }))
    .ok()
    .map(Arc::new)
}

fn rail_width() -> f32 {
    48.
}

fn yes() -> bool {
    true
}

/// A theme's table: your own by that name, else a shipped one.
fn theme(id: &str) -> Option<toml::Table> {
    toml::from_str(&theme::text(id)?)
        .inspect_err(|e| eprintln!("uplink: theme {id}: {e}"))
        .ok()
}

fn image(format: ImageFormat, bytes: Vec<u8>) -> ImageSource {
    ImageSource::Image(Arc::new(Image::from_bytes(format, bytes)))
}

fn hex(s: &str) -> Option<Hsla> {
    let s = s.strip_prefix('#')?;
    (s.len() == 6)
        .then(|| u32::from_str_radix(s, 16).ok())
        .flatten()
        .map(|n| rgb(n).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readable_darkens_only_pale_accents() {
        let pale: Hsla = Rgba::try_from("#8FCBEF").unwrap().into();
        assert!(luminance(readable(pale)) <= 0.183);
        let fine: Hsla = Rgba::try_from("#0969DA").unwrap().into();
        assert_eq!(readable(fine), fine);
    }

    #[test]
    fn every_theme_builds() {
        for (id, text) in theme::SHIPPED {
            let table: toml::Table = toml::from_str(text).unwrap();
            let settings: Settings = toml::Value::Table(table).try_into().unwrap();
            let mode = settings.mode.unwrap_or_else(|| panic!("{id}: no mode"));
            let (_, base) = shapes(&settings, mode);
            backdrop(&settings, &base);
            assert!(
                settings.terminal.is_some() || id.starts_with("uplink-"),
                "{id}: no terminal colours"
            );
        }
    }

    #[test]
    fn every_frame_parses_in_both_modes() {
        for (id, text) in FRAMES {
            for palette in [DARK, LIGHT] {
                let mut frame: toml::Table = toml::from_str(text).unwrap();
                let palette: toml::Table = toml::from_str(palette).unwrap();
                let mut over = toml::Table::new();
                over.insert("panel".into(), palette["panel"].clone());
                merge(&mut frame, &over);
                toml::Value::Table(frame)
                    .try_into::<Frame>()
                    .unwrap_or_else(|e| panic!("{id}: {e}"));
            }
        }
    }
}
