use eframe::egui::{self, Color32, Stroke};
use liquidnote_core::Color;

pub const INK: Color32 = Color32::from_rgb(32, 38, 46);
pub const MUTED: Color32 = Color32::from_rgb(104, 113, 124);
pub const ACCENT: Color32 = Color32::from_rgb(0, 110, 120);
pub const DESK: Color32 = Color32::from_rgb(226, 230, 233);
pub const CANVAS: Color32 = Color32::from_rgb(246, 247, 246);
pub const GRID: Color32 = Color32::from_rgb(214, 218, 219);
pub const EDGE: Color32 = Color32::from_rgb(200, 206, 210);
pub const FOLD: Color32 = Color32::from_rgb(203, 212, 217);
pub const GROUP: Color32 = Color32::from_rgb(222, 232, 233);
/// The bar on cards that come from a document.
pub const SOURCE: Color32 = Color32::from_rgb(38, 201, 64);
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
    COLORS[index % COLORS.len()]
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Light);
    ctx.style_mut_of(egui::Theme::Light, |s| {
        s.visuals.override_text_color = Some(INK);
        s.visuals.selection.bg_fill = Color32::from_rgb(176, 220, 224);
        s.visuals.selection.stroke = Stroke::new(1.0, INK);
        s.visuals.panel_fill = Color32::from_rgb(250, 251, 251);
        s.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(238, 241, 242);
        s.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, EDGE);
        s.spacing.button_padding = egui::vec2(9.0, 5.0);
        s.spacing.item_spacing.x = 6.0;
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
