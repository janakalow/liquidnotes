use eframe::egui::{self, Color32, Stroke};
use liquidnote_core::{Color, LinkColor};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

/// Set by `apply`. Only the interface's own thread draws.
static DARK: AtomicBool = AtomicBool::new(false);

pub fn is_dark() -> bool {
    DARK.load(Relaxed)
}

/// Colours of the interface: each has a light and a dark form. Pages and
/// pictures always keep their own colours.
macro_rules! colors {
    ($($name:ident: $light:expr, $dark:expr;)*) => {
        $(pub fn $name() -> Color32 {
            let (r, g, b) = if is_dark() { $dark } else { $light };
            Color32::from_rgb(r, g, b)
        })*
    };
}

colors! {
    ink: (32, 38, 46), (228, 232, 235);
    muted: (104, 113, 124), (155, 164, 173);
    accent: (0, 110, 120), (72, 190, 200);
    desk: (226, 230, 233), (24, 27, 31);
    panel: (250, 251, 251), (36, 40, 45);
    canvas: (246, 247, 246), (29, 32, 36);
    card: (255, 255, 255), (46, 51, 57);
    grid: (214, 218, 219), (58, 63, 69);
    edge: (200, 206, 210), (76, 83, 91);
    fold: (203, 212, 217), (60, 68, 75);
    group: (222, 232, 233), (42, 54, 58);
    chosen: (176, 220, 224), (28, 92, 101);
    button: (238, 241, 242), (55, 61, 68);
}

/// How far into a pane the edge beside it can still be caught.
pub const EDGE: f32 = 6.0;

/// Behind a label that floats over other things.
pub fn label() -> Color32 {
    card().gamma_multiply(0.94)
}

/// The accent where it is drawn on a page, which is white in both themes.
pub const ON_PAGE: Color32 = Color32::from_rgb(0, 110, 120);
/// The bar on cards that come from a document.
pub const SOURCE: Color32 = Color32::from_rgb(38, 201, 64);
/// Set by `set_link`, as red, green and blue.
static LINK: AtomicU32 = AtomicU32::new(0);

/// Bright, and clear on white pages as well as in dark mode.
pub fn link_color(c: LinkColor) -> Color32 {
    match c {
        LinkColor::Red => Color32::from_rgb(240, 32, 40),
        LinkColor::Blue => Color32::from_rgb(20, 118, 255),
        LinkColor::Green => Color32::from_rgb(0, 178, 60),
    }
}

pub fn set_link(c: LinkColor) {
    let [r, g, b, _] = link_color(c).to_array();
    LINK.store(u32::from_be_bytes([0, r, g, b]), Relaxed);
}

/// Links, which run over the interface and over pages.
pub fn link() -> Color32 {
    let [_, r, g, b] = LINK.load(Relaxed).to_be_bytes();
    Color32::from_rgb(r, g, b)
}

/// Search results.
pub const FOUND: Color32 = Color32::from_rgb(255, 140, 0);

/// Marks a document, and everything taken from it.
pub fn document(index: usize) -> Color32 {
    const COLORS: [Color32; 6] = [
        Color32::from_rgb(0, 122, 135),
        Color32::from_rgb(176, 84, 28),
        Color32::from_rgb(98, 84, 176),
        Color32::from_rgb(74, 124, 46),
        Color32::from_rgb(176, 50, 98),
        Color32::from_rgb(122, 108, 60),
    ];
    let c = COLORS[index % COLORS.len()];
    if is_dark() {
        c.lerp_to_gamma(Color32::WHITE, 0.3)
    } else {
        c
    }
}

pub fn apply(ctx: &egui::Context, dark: bool) {
    DARK.store(dark, Relaxed);
    let (theme, window) = if dark {
        (egui::Theme::Dark, egui::SystemTheme::Dark)
    } else {
        (egui::Theme::Light, egui::SystemTheme::Light)
    };
    ctx.set_theme(theme);
    // The title bar, which the system draws.
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(window));
    ctx.style_mut_of(theme, |s| {
        s.visuals.override_text_color = Some(ink());
        s.visuals.selection.bg_fill = chosen();
        s.visuals.selection.stroke = Stroke::new(1.0, ink());
        s.visuals.panel_fill = panel();
        s.visuals.window_fill = panel();
        s.visuals.extreme_bg_color = if dark { canvas() } else { card() };
        s.spacing.window_margin = egui::Margin::same(14);
        s.visuals.widgets.inactive.weak_bg_fill = button();
        s.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, edge());
        s.spacing.button_padding = egui::vec2(9.0, 5.0);
        s.spacing.item_spacing.x = 6.0;
        // Makes the edges between panels easier to catch.
        s.interaction.resize_grab_radius_side = 8.0;
    });
}

pub fn highlight(c: Color) -> Color32 {
    match c {
        Color::Yellow => Color32::from_rgb(255, 214, 51),
        Color::Green => Color32::from_rgb(120, 204, 102),
        Color::Blue => Color32::from_rgb(102, 178, 240),
        Color::Pink => Color32::from_rgb(245, 130, 170),
    }
}

/// A colour that lets the page show through.
pub fn wash(c: Color32, amount: f32) -> Color32 {
    c.gamma_multiply(amount)
}
