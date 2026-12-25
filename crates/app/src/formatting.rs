//! How styled text looks, and the bar that changes it.

use crate::{
    app::App,
    platform::{self, COMMAND},
    theme,
};
use eframe::egui::{
    self,
    epaint::text::{FallbackRequest, FontInsert, FontPriority, FontProvider, InsertFontFamily},
    pos2,
    text::{LayoutJob, TextFormat},
    vec2, Color32, FontData, FontDefinitions, FontFamily, FontId, Rect, RichText, Stroke,
};
use liquidnote_core::{CardKind, Format, Id, Style};
use std::{ops::Range, sync::Arc};

const BOLD: &str = "bold";

fn bold_family() -> FontFamily {
    FontFamily::Name(BOLD.into())
}

/// egui comes with one weight only, so bring a bold font.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let bold = FontData::from_static(include_bytes!("../assets/Ubuntu-Bold.ttf"));
    fonts.font_data.insert(BOLD.into(), Arc::new(bold));
    let mut family = vec![BOLD.to_string()];
    family.extend(fonts.families[&FontFamily::Proportional].iter().cloned());
    fonts.families.insert(bold_family(), family);
    ctx.set_fonts(fonts);
    ctx.set_font_providers(vec![
        Arc::new(BoldEastAsian),
        Arc::new(egui_system_font_provider::SystemFontProvider::new()),
    ]);
}

/// Finds the system's bold font for Chinese and Japanese. The ordinary search
/// for missing characters, which comes after this, only finds regular fonts.
struct BoldEastAsian;

impl FontProvider for BoldEastAsian {
    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let c = request.cluster.chars().next()?;
        let east_asian = matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'
            | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}');
        if *request.family != bold_family() || !east_asian {
            return None;
        }
        let bytes = platform::BOLD_EAST_ASIAN_FONTS.iter().find_map(|f| std::fs::read(f).ok())?;
        Some(FontInsert {
            name: "bold-east-asian".into(),
            data: FontData::from_owned(bytes),
            families: vec![InsertFontFamily {
                family: bold_family(),
                priority: FontPriority::Lowest,
            }],
        })
    }
}

/// Styled text, ready to be laid out at a zoom level.
pub fn job(text: &str, format: &Format, zoom: f32, color: Color32, width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let look = |s: Style| TextFormat {
        font_id: FontId::new(
            s.size * zoom,
            if s.bold { bold_family() } else { FontFamily::Proportional },
        ),
        color,
        italics: s.italic,
        underline: if s.underline { Stroke::new(zoom.max(0.5), color) } else { Stroke::NONE },
        ..Default::default()
    };
    for (piece, style) in format.pieces(text) {
        job.append(piece, 0.0, look(style));
    }
    if text.is_empty() {
        // Gives an empty text the height of a line.
        job.append("", 0.0, look(format.style_before(0)));
    }
    job
}

/// Draw text that was laid out at normal size at another zoom, keeping its
/// line breaks.
pub fn paint(
    p: &egui::Painter,
    at: egui::Pos2,
    g: &egui::Galley,
    format: &Format,
    zoom: f32,
    color: Color32,
) {
    let mut start = 0;
    for r in &g.rows {
        let text = r.row.text();
        let end = start + r.row.glyphs.len();
        let place = at + r.pos.to_vec2() * zoom;
        if r.row.size.y * zoom < 4.0 {
            // Too small to read: show where the lines are.
            let r = Rect::from_min_size(place, r.row.size * zoom);
            p.rect_filled(r.shrink2(vec2(0.0, r.height() * 0.3)), 0.0, theme::wash(color, 0.3));
        } else if !text.is_empty() {
            let row = job(&text, &format.slice(start..end), zoom, color, f32::INFINITY);
            p.galley(place, p.layout_job(row), color);
        }
        start = end + r.ends_with_newline as usize;
    }
}

/// The two texts a card can hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Quote,
    Note,
}

#[derive(Clone, Copy)]
pub enum Change {
    Bold,
    Italic,
    Underline,
    Size { larger: bool },
}

impl Change {
    fn is_on(self, s: &Style) -> bool {
        match self {
            Change::Bold => s.bold,
            Change::Italic => s.italic,
            Change::Underline => s.underline,
            Change::Size { .. } => false,
        }
    }
    /// `on` is what a switch such as bold becomes.
    fn apply(self, s: &mut Style, on: bool) {
        match self {
            Change::Bold => s.bold = on,
            Change::Italic => s.italic = on,
            Change::Underline => s.underline = on,
            Change::Size { larger } => s.size = s.next_size(larger),
        }
    }
}

impl App {
    /// The stretches of text that a formatting change would affect: the
    /// selected words while editing, or else all the text of selected cards.
    fn format_targets(&self) -> Vec<(Id, Part, Range<usize>)> {
        let all = |id: Id, part: Part| {
            let c = self.project.card(id)?;
            let text = match part {
                Part::Quote => c.quote()?,
                Part::Note => &c.note,
            };
            let len = text.chars().count();
            (len > 0).then_some((id, part, 0..len))
        };
        if let Some(e) = &self.workspace.editing {
            return match (e.range.is_empty(), e.part) {
                (false, part) => vec![(e.id, part, e.range.clone())],
                (true, Part::Quote) => all(e.id, Part::Quote).into_iter().collect(),
                (true, Part::Note) => vec![],
            };
        }
        let cards = self.workspace.selected_cards().iter();
        cards.flat_map(|c| [all(*c, Part::Quote), all(*c, Part::Note)]).flatten().collect()
    }

    fn format_of(&self, id: Id, part: Part) -> Option<&Format> {
        self.project.card(id).map(|c| match part {
            Part::Quote => &c.quote_format,
            Part::Note => &c.note_format,
        })
    }

    /// The styles in use where a change would apply.
    fn current_styles(&self) -> Vec<Style> {
        if let Some(e) = &self.workspace.editing {
            if e.range.is_empty() && e.part == Part::Note {
                let here =
                    || self.format_of(e.id, Part::Note).map(|f| f.style_before(e.range.start));
                return e.typing.or_else(here).into_iter().collect();
            }
        }
        let targets = self.format_targets().into_iter();
        targets
            .filter_map(|(id, part, range)| Some(self.format_of(id, part)?.styles(range)))
            .flatten()
            .collect()
    }

    pub fn format(&mut self, change: Change) {
        let styles = self.current_styles();
        if styles.is_empty() {
            return;
        }
        let on = !styles.iter().all(|s| change.is_on(s));
        let targets = self.format_targets();
        if let (true, Some(e)) = (targets.is_empty(), &mut self.workspace.editing) {
            // Nothing selected: the change is for what is typed next.
            let mut style = styles[0];
            change.apply(&mut style, on);
            e.typing = Some(style);
            return;
        }
        let before = self.project.clone();
        for (id, part, range) in targets {
            let Some(c) = self.project.card_mut(id) else { continue };
            let len = match part {
                Part::Quote => c.quote().unwrap_or("").chars().count(),
                Part::Note => c.note.chars().count(),
            };
            let format = match part {
                Part::Quote => &mut c.quote_format,
                Part::Note => &mut c.note_format,
            };
            format.apply(len, range, |s| change.apply(s, on));
        }
        // While editing, this becomes part of the edit's own undo step.
        if self.workspace.editing.is_none() {
            self.commit(before);
        }
    }

    /// The bar above the selected card.
    pub fn format_bar(&mut self, ctx: &egui::Context, pane: Rect) {
        self.workspace.bar = Rect::NOTHING;
        let cards = self.workspace.selected_cards().to_vec();
        if self.drag.is_some() || cards.is_empty() {
            return;
        }
        let rects = cards.iter().filter_map(|c| self.project.card(*c));
        let around = rects.map(|c| self.workspace.card_rect(pane, c)).reduce(|a, b| a.union(b));
        let Some(around) = around.filter(|r| r.intersects(pane)) else { return };

        const HEIGHT: f32 = 44.0;
        let above = around.top() - HEIGHT - 6.0;
        let y = if above > pane.top() + 4.0 { above } else { around.bottom() + 8.0 };
        let at = pos2(around.left(), y.min(pane.bottom() - HEIGHT - 44.0));
        let styles = self.current_styles();
        let editing = self.workspace.editing.is_some();
        let all = |c: Change| !styles.is_empty() && styles.iter().all(|s| c.is_on(s));

        let area = egui::Area::new(egui::Id::unique("format-bar"))
            .order(egui::Order::Middle)
            .fixed_pos(at)
            .constrain_to(pane)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!styles.is_empty(), |ui| {
                            let bold = RichText::new("B").family(bold_family());
                            for (change, label, name, key) in [
                                (Change::Bold, bold, "Bold", "B"),
                                (Change::Italic, RichText::new("I").italics(), "Italic", "I"),
                                (
                                    Change::Underline,
                                    RichText::new("U").underline(),
                                    "Underline",
                                    "U",
                                ),
                            ] {
                                let b = egui::Button::new(label.size(15.0))
                                    .selected(all(change))
                                    .min_size(vec2(28.0, 26.0));
                                let hint = format!("{name} ({COMMAND}+{key})");
                                if ui.add(b).on_hover_text(hint).clicked() {
                                    self.format(change);
                                }
                            }
                            ui.separator();
                            let smaller = egui::Button::new("A-").min_size(vec2(28.0, 26.0));
                            if ui.add(smaller).on_hover_text("Smaller text").clicked() {
                                self.format(Change::Size { larger: false });
                            }
                            let size = match styles.first() {
                                Some(f) if styles.iter().all(|s| s.size == f.size) => {
                                    format!("{}", f.size)
                                }
                                Some(_) => "Mixed".into(),
                                None => "-".into(),
                            };
                            ui.label(size).on_hover_text("Text size");
                            let larger = egui::Button::new("A+").min_size(vec2(28.0, 26.0));
                            if ui.add(larger).on_hover_text("Larger text").clicked() {
                                self.format(Change::Size { larger: true });
                            }
                        });
                        let [id] = cards[..] else { return };
                        ui.separator();
                        if editing {
                            let hint = "Select words to format only those";
                            ui.label(RichText::new(hint).small().color(theme::muted()));
                            return;
                        }
                        let (name, hint) = match self.project.card(id).map(|c| &c.kind) {
                            Some(CardKind::Picture(_)) => ("Caption", "Write under it (Enter)"),
                            _ => ("Edit", "Write, or select words to format (Enter)"),
                        };
                        if ui.button(name).on_hover_text(hint).clicked() {
                            self.workspace.edit_selected(&self.project);
                        }
                        let source = self.project.card(id).and_then(|c| c.source()).cloned();
                        if let Some(s) = source {
                            let b = ui.button("Source").on_hover_text("Or double-click the card");
                            if b.clicked() {
                                self.jump_to(&s);
                            }
                        }
                    });
                });
            });
        self.workspace.bar = area.response.rect;
    }
}
