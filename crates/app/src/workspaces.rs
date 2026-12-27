//! The list of workspaces at the right edge, and going from one to another.

use crate::{
    app::{App, Drag},
    platform::COMMAND,
    theme,
};
use eframe::egui::{
    self, pos2, vec2, Align2, CursorIcon, FontId, Key, Rect, RichText, Sense, Stroke, StrokeKind,
};
use liquidnote_core::{Id, Project, Settings};

const BUTTON: f32 = 15.0;
const LONGEST: usize = 80;

/// A name being typed in the list.
pub struct Renaming {
    id: Id,
    name: String,
    started: bool,
}

fn cards(n: usize) -> String {
    format!("{n} card{}", if n == 1 { "" } else { "s" })
}

impl App {
    pub fn show_workspace(&mut self, id: Id) {
        if self.project.workspace(id).is_none() || self.project.current == id {
            return;
        }
        self.finish_note();
        self.project.current = id;
        self.workspace.follow(id);
    }

    /// Show a card in whichever workspace it is, and select it.
    pub fn reveal_card(&mut self, id: Id) {
        let Some(workspace) = self.project.card(id).map(|c| c.workspace) else { return };
        self.show_workspace(workspace);
        self.workspace.reveal(&self.project, id);
    }

    /// The name of the workspace that a card is in, if that is not on show.
    pub fn elsewhere(&self, card: Id) -> Option<&str> {
        let c = self.project.card(card).filter(|c| c.workspace != self.project.current)?;
        self.project.workspace(c.workspace).map(|w| w.name.as_str())
    }

    pub fn show_workspace_list(&mut self, ctx: &egui::Context, show: bool) {
        self.finish_renaming();
        self.prefer(ctx, Settings { show_workspaces: show, ..self.settings.clone() });
    }

    pub fn workspace_list(&mut self, ui: &mut egui::Ui) {
        ui.add_space(2.0);
        ui.label(RichText::new("Workspaces").strong());
        ui.add_space(4.0);
        let add = egui::Button::new("+  Add workspace").min_size(vec2(ui.available_width(), 30.0));
        if ui.add(add).on_hover_text("A new, empty workspace for the same PDFs").clicked() {
            self.finish_renaming();
            self.finish_note();
            let id = self.edit(Project::add_workspace);
            self.start_renaming(id);
        }
        ui.add_space(6.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let ids: Vec<Id> = self.project.workspaces.iter().map(|w| w.id).collect();
            for id in ids {
                self.workspace_row(ui, id);
            }
            if self.project.workspaces.len() > 1 {
                ui.add_space(8.0);
                let hint = "Drag cards onto a name to move them there.";
                ui.label(RichText::new(hint).small().color(theme::muted()));
            }
        });
    }

    fn workspace_row(&mut self, ui: &mut egui::Ui, id: Id) {
        let Some(name) = self.project.workspace(id).map(|w| w.name.clone()) else { return };
        let current = self.project.current == id;
        let (r, row) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
        let p = ui.painter_at(r.expand(1.0));
        let target = self.drop_on_workspace(ui.ctx(), id, r.intersect(ui.clip_rect()));
        let fill = if current {
            ui.visuals().selection.bg_fill
        } else if row.hovered() || target {
            theme::desk()
        } else {
            egui::Color32::TRANSPARENT
        };
        p.rect_filled(r, 5.0, fill);
        if target {
            p.rect_stroke(r, 5.0, Stroke::new(2.0, theme::accent()), StrokeKind::Inside);
        }

        let more = Rect::from_center_size(pos2(r.right() - 15.0, r.center().y), vec2(26.0, 36.0));
        let text = Rect::from_min_max(r.min + vec2(10.0, 5.0), pos2(more.left() - 2.0, r.bottom()));
        let mut cut = false;
        if self.renaming.as_ref().is_some_and(|n| n.id == id) {
            self.rename_field(ui, text);
        } else {
            let font = FontId::proportional(14.0);
            let mut job =
                egui::text::LayoutJob::simple_singleline(name.clone(), font, theme::ink());
            job.wrap = egui::text::TextWrapping::truncate_at_width(text.width());
            let g = p.layout_job(job);
            cut = g.elided;
            p.galley(text.min, g, theme::ink());
            let count = cards(self.project.cards_in(id).count());
            let small = FontId::proportional(11.5);
            p.text(text.min + vec2(0.0, 19.0), Align2::LEFT_TOP, count, small, theme::muted());
        }

        let dots = ui.interact(more, ui.scope_id().with(("more", id)), Sense::click());
        let color = if dots.hovered() { theme::accent() } else { theme::muted() };
        for y in [-6.0, 0.0, 6.0] {
            p.circle_filled(more.center() + vec2(0.0, y), 2.0, color);
        }
        egui::Popup::menu(&dots).show(|ui| {
            if ui.button("Rename").clicked() {
                self.start_renaming(id);
            }
            let several = self.project.workspaces.len() > 1;
            let delete = ui.add_enabled(several, egui::Button::new("Delete..."));
            if delete.on_disabled_hover_text("A project needs one workspace").clicked() {
                self.finish_renaming();
                if self.project.cards_in(id).next().is_some() {
                    self.deleting = Some(id);
                } else {
                    self.delete_workspace(ui.ctx(), id);
                }
            }
        });
        dots.on_hover_text("Rename or delete");

        if row.double_clicked() {
            self.start_renaming(id);
        } else if row.clicked() {
            self.show_workspace(id);
        }
        let row = row.on_hover_cursor(CursorIcon::PointingHand);
        if cut {
            row.on_hover_text(name);
        }
    }

    /// Take cards or a selected passage that are let go on a row. Returns
    /// whether something is held over it.
    fn drop_on_workspace(&mut self, ctx: &egui::Context, id: Id, row: Rect) -> bool {
        let carrying = match &self.drag {
            Some(Drag::Cards { moved, .. }) => *moved && self.project.current != id,
            Some(Drag::Excerpt) => true,
            _ => false,
        };
        let (at, down) = ctx.input(|i| (i.pointer.interact_pos(), i.pointer.any_down()));
        if !carrying || !at.is_some_and(|p| row.contains(p)) {
            return false;
        }
        if down {
            return true;
        }
        match self.drag.take() {
            Some(Drag::Cards { ids, before, .. }) => {
                // Where they were before the drag, so that they keep their
                // places among themselves.
                self.project = (*before).clone();
                self.project.move_cards(&ids, id);
                let p = &self.project;
                let here = |c: Id| p.card(c).is_some_and(|c| c.workspace == id);
                let parted = p.links.iter().any(|l| here(l.from) != here(l.to));
                let name = p.workspace(id).map_or("", |w| &w.name);
                let mut text = format!("Moved {} to “{name}”.", cards(ids.len()));
                if parted {
                    text += " Links to cards elsewhere show again when they are together.";
                }
                self.workspace.clear_selection();
                self.commit(*before);
                self.say(ctx, text);
            }
            Some(Drag::Excerpt) => {
                self.show_workspace(id);
                self.excerpt(ctx, None);
            }
            _ => {}
        }
        false
    }

    // ---- Names ----

    fn start_renaming(&mut self, id: Id) {
        self.finish_renaming();
        let name = self.project.workspace(id).map(|w| w.name.clone());
        self.renaming = name.map(|name| Renaming { id, name, started: false });
    }

    /// Keep the name typed so far, unless it is empty.
    pub fn finish_renaming(&mut self) {
        let Some(new) = self.renaming.take() else { return };
        let name = new.name.trim().to_string();
        if !name.is_empty() {
            self.edit(|p| {
                if let Some(w) = p.workspaces.iter_mut().find(|w| w.id == new.id) {
                    w.name = name;
                }
            });
        }
    }

    fn rename_field(&mut self, ui: &mut egui::Ui, r: Rect) {
        let Some(new) = &mut self.renaming else { return };
        let id = egui::Id::unique("workspace-name");
        let field = egui::TextEdit::singleline(&mut new.name).id(id).char_limit(LONGEST);
        let field = ui.put(r.with_max_y(r.top() + 28.0), field);
        if !new.started {
            new.started = true;
            let all = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(new.name.chars().count()),
            );
            let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), id);
            field.request_focus();
            field.scroll_to_me(None);
        } else if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.renaming = None;
        } else if !field.has_focus() {
            self.finish_renaming();
        }
    }

    // ---- Deleting ----

    fn delete_workspace(&mut self, ctx: &egui::Context, id: Id) {
        let Some(name) = self.project.workspace(id).map(|w| w.name.clone()) else { return };
        self.finish_note();
        self.edit(|p| p.remove_workspace(id));
        self.workspace.follow(self.project.current);
        self.say(ctx, format!("Deleted “{name}”. Undo brings it back."));
    }

    pub fn confirm_deleting(&mut self, ctx: &egui::Context) {
        let Some(id) = self.deleting else { return };
        let Some(name) = self.project.workspace(id).map(|w| w.name.clone()) else {
            self.deleting = None;
            return;
        };
        let count = cards(self.project.cards_in(id).count());
        egui::Modal::new(egui::Id::unique("delete-workspace")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading("Delete this workspace?");
            ui.label(format!("“{name}” and its {count} will be deleted. The PDFs stay."));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Delete").clicked() {
                    self.deleting = None;
                    self.delete_workspace(ctx, id);
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    self.deleting = None;
                }
            });
        });
    }

    // ---- The round buttons ----

    /// Open and close the lists at either side. Each button sits on the inner
    /// edge of its list, both at the same height. `left` is the edge of the
    /// list of documents, if there is one.
    pub fn list_buttons(&mut self, ui: &mut egui::Ui, left: Option<f32>) {
        let pane = self.workspace.pane();
        if !pane.is_positive() {
            return;
        }
        let y = (pane.bottom() - 78.0).max(pane.top() + 30.0);
        // Beside a closed list, the whole button stays inside the window.
        let inside = |open: bool| if open { 0.0 } else { BUTTON + 7.0 };

        let open = self.settings.show_workspaces;
        let at = pos2(pane.right() - inside(open), y);
        let verb = if open { "Hide" } else { "Show" };
        let hint = format!("{verb} the workspaces ({COMMAND}+Shift+Right)");
        if round_button(ui, "workspaces", at, open).on_hover_text(hint).clicked() {
            self.show_workspace_list(ui.ctx(), !open);
        }

        let Some(left) = left else { return };
        let open = self.settings.show_list;
        let at = pos2(left + inside(open), y);
        let verb = if open { "Hide" } else { "Show" };
        let hint = format!("{verb} the documents ({COMMAND}+Shift+Left)");
        if round_button(ui, "documents", at, !open).on_hover_text(hint).clicked() {
            self.show_list(ui.ctx(), !open);
        }
    }

    /// Says which workspace this is while the list is closed.
    pub fn workspace_label(&self, painter: &egui::Painter, pane: Rect) {
        if self.settings.show_workspaces || self.project.workspaces.len() < 2 {
            return;
        }
        let Some(w) = self.project.workspace(self.project.current) else { return };
        let font = FontId::proportional(13.0);
        let mut job =
            egui::text::LayoutJob::simple_singleline(w.name.clone(), font, theme::muted());
        job.wrap = egui::text::TextWrapping::truncate_at_width((pane.width() - 40.0).max(20.0));
        let g = painter.layout_job(job);
        let r = Rect::from_min_size(pane.min + vec2(14.0, 10.0), g.size());
        painter.rect_filled(r.expand2(vec2(8.0, 4.0)), 5.0, theme::label());
        painter.galley(r.min, g, theme::muted());
    }
}

/// A disc with a triangle that points right or left. Drawn after the panes, it
/// is above them and above the edge between them.
fn round_button(ui: &egui::Ui, id: &str, at: egui::Pos2, right: bool) -> egui::Response {
    let r = Rect::from_center_size(at, egui::Vec2::splat(BUTTON * 2.0 + 2.0));
    let b = ui.interact(r, egui::Id::unique(("round", id)), Sense::click());
    let color = if b.hovered() { theme::ink() } else { theme::accent() };
    let way = if right { 1.0 } else { -1.0 };
    ui.painter().circle_filled(at, BUTTON, color);
    let corners = [(6.0, 0.0), (-4.0, -6.0), (-4.0, 6.0)];
    let triangle = corners.map(|(x, y)| at + vec2(x * way, y)).to_vec();
    ui.painter().add(egui::Shape::convex_polygon(triangle, theme::card(), Stroke::NONE));
    b.on_hover_cursor(CursorIcon::PointingHand)
}
