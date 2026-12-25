//! The preferences window, and the switch between light and dark.

use crate::{app::App, platform, theme};
use eframe::egui::{self, vec2, RichText, Sense, Stroke};
use liquidnote_core::{LinkColor, Settings};

const MINUTES: [u32; 6] = [1, 2, 5, 10, 15, 30];

fn minutes(n: u32) -> String {
    if n == 1 {
        "1 minute".into()
    } else {
        format!("{n} minutes")
    }
}

impl App {
    /// Use new preferences at once, and remember them.
    pub fn prefer(&mut self, ctx: &egui::Context, new: Settings) {
        if new == self.settings {
            return;
        }
        if new.dark != self.settings.dark {
            theme::apply(ctx, new.dark);
        }
        theme::set_link(new.link_color);
        self.settings = new;
        if let Some(Err(e)) = platform::settings_file().map(|f| self.settings.save(&f)) {
            self.say(ctx, format!("Your preferences could not be remembered: {e}"));
        }
    }

    pub fn show_list(&mut self, ctx: &egui::Context, show: bool) {
        self.prefer(ctx, Settings { show_list: show, ..self.settings.clone() });
    }

    /// Shows the mode that a click changes to.
    pub fn theme_switch(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        let (r, b) = ui.allocate_exact_size(vec2(30.0, 26.0), Sense::click());
        let p = ui.painter();
        let line = if b.hovered() { theme::accent() } else { theme::edge() };
        p.rect(r, 5.0, theme::button(), Stroke::new(1.0, line), egui::StrokeKind::Inside);
        let c = r.center();
        if dark {
            p.circle_filled(c, 4.0, theme::ink());
            for i in 0..8 {
                let way = egui::Vec2::angled(i as f32 * std::f32::consts::TAU / 8.0);
                p.line_segment([c + way * 6.0, c + way * 8.5], Stroke::new(1.5, theme::ink()));
            }
        } else {
            p.circle_filled(c, 7.0, theme::ink());
            p.circle_filled(c + vec2(3.5, -2.5), 6.0, theme::button());
        }
        let hint = if dark { "Switch to light mode" } else { "Switch to dark mode" };
        if b.on_hover_text(hint).clicked() {
            let ctx = ui.ctx().clone();
            self.prefer(&ctx, Settings { dark: !dark, ..self.settings.clone() });
        }
    }

    pub fn preferences(&mut self, ctx: &egui::Context) {
        if !self.show_preferences {
            return;
        }
        let mut new = self.settings.clone();
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("preferences")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading("Preferences");
            ui.add_space(10.0);
            egui::Grid::new("preferences").num_columns(2).spacing([28.0, 14.0]).show(ui, |ui| {
                ui.label("Appearance");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut new.dark, false, "Light mode");
                    ui.selectable_value(&mut new.dark, true, "Dark mode");
                });
                ui.end_row();
                ui.label("Link colour");
                ui.horizontal(|ui| {
                    for c in LinkColor::ALL {
                        // Room on the left for a disc of the colour.
                        let b =
                            egui::Button::selectable(new.link_color == c, format!("      {c:?}"));
                        let b = ui.add(b);
                        let at = b.rect.left_center() + vec2(15.0, 0.0);
                        ui.painter().circle_filled(at, 7.0, theme::link_color(c));
                        if b.clicked() {
                            new.link_color = c;
                        }
                    }
                });
                ui.end_row();
                ui.label("Autosave");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut new.autosave, "Save every");
                    ui.add_enabled_ui(new.autosave, |ui| {
                        egui::ComboBox::from_id_salt("minutes")
                            .selected_text(minutes(new.autosave_minutes))
                            .show_ui(ui, |ui| {
                                for n in MINUTES {
                                    ui.selectable_value(&mut new.autosave_minutes, n, minutes(n));
                                }
                            });
                    });
                });
                ui.end_row();
            });
            ui.add_space(8.0);
            let note = if new.autosave {
                "A project is only saved by itself once it has a file of its own. If LiquidNote \
                 stops unexpectedly, it offers your unsaved work back."
            } else {
                "Only you save your projects. If LiquidNote stops unexpectedly, it still offers your \
                 unsaved work back."
            };
            ui.label(RichText::new(note).small().color(theme::muted()));
            ui.add_space(12.0);
            close = ui.button("Done").clicked();
        });
        if close || modal.should_close() {
            self.show_preferences = false;
        }
        self.prefer(ctx, new);
    }
}
