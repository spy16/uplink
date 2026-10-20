//! macOS dark: the colours and type every screen paints with. One place, so
//! a restyle is an edit here.

pub const FONT: &str = ".SystemUIFont";
pub const MONO: &str = "Menlo";
pub const TEXT_SIZE: f32 = 13.;

// ----- surfaces -----
pub const WINDOW: u32 = 0x1e1e1e;
pub const SIDEBAR: u32 = 0x262628;
pub const TOOLBAR: u32 = 0x2a2a2c;
pub const FOOTER: u32 = 0x232325;
pub const TERMINAL: u32 = 0x141416;
pub const OVERLAY: u32 = 0x2c2c2e;
pub const SCRIM: u32 = 0x00000073;

// ----- lines -----
/// Between the sidebar or toolbar and the content.
pub const EDGE: u32 = 0x000000;
pub const SEPARATOR: u32 = 0x38383b;

// ----- controls -----
pub const CONTROL: u32 = 0x3a3a3c;
pub const CONTROL_EDGE: u32 = 0x48484c;
pub const CHIP: u32 = 0x2f2f32;
pub const HOVER: u32 = 0x2c2c2e;
pub const SIDEBAR_SELECTED: u32 = 0x3a3a3d;
pub const SELECTION: u32 = 0x0a5fd0;

// ----- text -----
pub const TEXT: u32 = 0xe5e5e7;
pub const TEXT_STRONG: u32 = 0xffffff;
pub const TEXT_MUTED: u32 = 0x98989d;
pub const TEXT_ON_SELECTION: u32 = 0xd6e6ff;

// ----- system colours -----
pub const ACCENT: u32 = 0x0a84ff;
pub const ORANGE: u32 = 0xff9f0a;
pub const PURPLE: u32 = 0xbf5af2;
pub const GRAY: u32 = 0x8e8e93;
pub const GREEN: u32 = 0x32d74b;

// ----- the agent asking -----
pub const WARNING_BG: u32 = 0x3a2c12;
pub const WARNING_EDGE: u32 = 0x6b4a12;
pub const WARNING_TEXT: u32 = 0xe8c896;

// ----- metrics -----
pub const TOOLBAR_HEIGHT: f32 = 52.;
pub const FOOTER_HEIGHT: f32 = 30.;
pub const SIDEBAR_WIDTH: f32 = 232.;
/// Room the traffic lights take at the top left.
pub const TRAFFIC_LIGHTS: f32 = 78.;
