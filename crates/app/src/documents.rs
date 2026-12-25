//! The list of documents, and which of them are open above one another.

use crate::{
    app::{App, Drag, Focus, Selection},
    doc_view::Status,
    platform::{self, ALT, COMMAND},
    theme,
};
use eframe::egui::{
    self, pos2, vec2, Align2, CursorIcon, FontId, Rect, RichText, Sense, Stroke, StrokeKind,
};
use liquidnote_core::Id;

/// How many documents can be open at once.
const MOST: usize = 5;
const HEADER: f32 = 28.0;
const DIVIDER: f32 = 7.0;
const LEAST_HEIGHT: f32 = 110.0;

/// One open document. Shares are relative heights.
pub struct View {
    pub doc: Id,
    share: f32,
}

/// Where a document dragged from the list would land.
struct Landing {
    index: usize,
    line: f32,
}

impl App {
    // ---- Which documents are open ----

    pub fn is_open(&self, doc: Id) -> bool {
        self.views.iter().any(|v| v.doc == doc)
    }

    /// Show a document in place of the one last used, unless it is open already.
    pub fn show(&mut self, doc: Id) {
        if !self.is_open(doc) {
            let active = self.active;
            match self.views.iter_mut().find(|v| Some(v.doc) == active) {
                Some(v) => v.doc = doc,
                None => self.views.push(View { doc, share: 1.0 }),
            }
        }
        self.active = Some(doc);
        self.drop_unseen_selection();
    }

    /// Open a document between others, at a position from the top.
    fn show_at(&mut self, ctx: &egui::Context, doc: Id, mut index: usize) {
        if let Some(old) = self.views.iter().position(|v| v.doc == doc) {
            let view = self.views.remove(old);
            if old < index {
                index -= 1;
            }
            self.views.insert(index, view);
        } else if self.views.len() == MOST {
            self.say(ctx, format!("Up to {MOST} documents can be open at once. Close one first."));
            return;
        } else {
            let share =
                self.views.iter().map(|v| v.share).sum::<f32>() / self.views.len().max(1) as f32;
            let share = if share > 0.0 { share } else { 1.0 };
            self.views.insert(index, View { doc, share });
        }
        self.active = Some(doc);
    }

    fn show_below(&mut self, ctx: &egui::Context, doc: Id) {
        let at = self.views.iter().position(|v| Some(v.doc) == self.active);
        self.show_at(ctx, doc, at.map_or(self.views.len(), |i| i + 1));
    }

    fn close_view(&mut self, doc: Id) {
        self.views.retain(|v| v.doc != doc);
        self.check_views();
    }

    /// Close views of documents that are gone, and keep at least one open.
    pub fn check_views(&mut self) {
        self.views.retain(|v| self.project.document(v.doc).is_some());
        if self.views.is_empty() {
            if let Some(d) = self.project.documents.first() {
                self.views.push(View { doc: d.id, share: 1.0 });
            }
        }
        if !self.active.is_some_and(|a| self.is_open(a)) {
            self.active = self.views.first().map(|v| v.doc);
        }
        self.drop_unseen_selection();
    }

    fn drop_unseen_selection(&mut self) {
        let doc = match &self.selection {
            Some(Selection::Text { doc, .. } | Selection::Area { doc, .. }) => Some(*doc),
            Some(Selection::Highlight(_)) => self.passage().map(|p| p.0.doc),
            None => return,
        };
        if !doc.is_some_and(|d| self.is_open(d)) {
            self.selection = None;
        }
    }

    // ---- The list ----

    pub fn document_list(&mut self, ui: &mut egui::Ui) {
        let panel = ui.max_rect().expand(8.0);
        ui.horizontal(|ui| {
            if circle_button(ui, false, 12.0).on_hover_text("Hide this list (F9)").clicked() {
                self.show_list(ui.ctx(), false);
            }
            ui.label(RichText::new("Documents").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let hint = format!("Choose one or more files ({COMMAND}+O), or drop them here");
                if ui.button("Add PDFs...").on_hover_text(hint).clicked() {
                    self.open_files(ui.ctx(), platform::pick_pdfs());
                }
            });
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let docs: Vec<Id> = self.project.documents.iter().map(|d| d.id).collect();
            let mut rows = Vec::new();
            for id in docs {
                rows.extend(self.list_row(ui, id));
            }
            self.reorder(ui, panel, &rows);
            if self.project.documents.len() > 1 {
                ui.add_space(8.0);
                let hint = "Drag to change the order, or onto the pages to read two together.";
                ui.label(RichText::new(hint).small().color(theme::muted()));
            }
        });
    }

    /// While a document is dragged over the list, show the gap it would go to,
    /// and move it there when it is let go.
    fn reorder(&mut self, ui: &egui::Ui, panel: Rect, rows: &[Rect]) {
        let Some(Drag::Document(id)) = self.drag else { return };
        let Some(at) = ui.ctx().input(|i| i.pointer.interact_pos()) else { return };
        let (Some(first), Some(last)) = (rows.first(), rows.last()) else { return };
        if !panel.contains(at) {
            return;
        }
        let gap = rows.iter().filter(|r| r.center().y < at.y).count();
        if ui.ctx().input(|i| i.pointer.any_down()) {
            let space = ui.spacing().item_spacing.y / 2.0;
            let y = rows.get(gap).map_or(last.bottom() + space, |r| r.top() - space);
            ui.painter().hline(first.x_range(), y, Stroke::new(3.0, theme::accent()));
            // Scroll a long list when held at either end of it.
            let seen = ui.clip_rect();
            let speed = 400.0 * ui.ctx().input(|i| i.stable_dt.min(0.1));
            if at.y < seen.top() + 24.0 {
                ui.scroll_with_delta(vec2(0.0, speed));
                ui.ctx().request_repaint();
            } else if at.y > seen.bottom() - 24.0 {
                ui.scroll_with_delta(vec2(0.0, -speed));
                ui.ctx().request_repaint();
            }
        } else {
            self.drag = None;
            self.edit(|p| p.move_document(id, gap));
        }
    }

    /// Returns where the row is, unless the document is gone.
    fn list_row(&mut self, ui: &mut egui::Ui, id: Id) -> Option<Rect> {
        let d = self.project.document(id)?;
        let (title, path) = (d.title.clone(), d.path.display().to_string());
        let open = self.is_open(id);
        let (r, row) =
            ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click_and_drag());
        let p = ui.painter_at(r);
        let fill = if self.active == Some(id) {
            ui.visuals().selection.bg_fill
        } else if open {
            theme::group()
        } else if row.hovered() {
            theme::desk()
        } else {
            egui::Color32::TRANSPARENT
        };
        p.rect_filled(r, 5.0, fill);
        p.rect_filled(
            Rect::from_min_size(r.min + vec2(5.0, 8.0), vec2(4.0, 26.0)),
            2.0,
            theme::document(self.project.document_number(id)),
        );

        // Shows this document below the current one.
        let icon = Rect::from_center_size(pos2(r.right() - 17.0, r.top() + 20.0), vec2(14.0, 16.0));
        let split = (!open).then(|| {
            let b =
                ui.interact(icon.expand(6.0), ui.scope_id().with(("split", id)), Sense::click());
            let line = Stroke::new(1.4, if b.hovered() { theme::accent() } else { theme::muted() });
            p.rect_stroke(icon, 1.0, line, StrokeKind::Middle);
            p.hline(icon.x_range(), icon.center().y, line);
            b.on_hover_text("Open below the current document")
        });

        let width = r.width() - if open { 24.0 } else { 48.0 };
        let mut job = egui::text::LayoutJob::simple_singleline(
            title,
            FontId::proportional(14.0),
            theme::ink(),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(width);
        p.galley(r.min + vec2(16.0, 6.0), p.layout_job(job), theme::ink());

        let state = &self.docs[&id];
        let found = self.hits.iter().filter(|h| h.doc == id).count();
        let about = match &state.status {
            Status::Loading => "Opening...".to_string(),
            Status::Failed(_) => "Could not be opened".into(),
            Status::Ready => {
                let pages = state.sizes.len();
                let s = |n| if n == 1 { "" } else { "s" };
                let mut t = format!("{pages} page{}", s(pages));
                if found > 0 {
                    t += &format!(", {found} result{}", s(found));
                }
                t
            }
        };
        let small = FontId::proportional(11.5);
        p.text(r.min + vec2(16.0, 25.0), Align2::LEFT_TOP, about, small, theme::muted());

        // Where in the document the search results are, first page to last.
        if found > 0 {
            let track = Rect::from_min_size(
                pos2(r.left() + 16.0, r.bottom() - 7.0),
                vec2(r.width() - 26.0, 4.0),
            );
            p.rect_filled(track, 2.0, theme::edge());
            let mut last = usize::MAX;
            for h in self.hits.iter().filter(|h| h.doc == id) {
                if h.page != last {
                    last = h.page;
                    let t = (h.page as f32 + 0.5) / state.sizes.len().max(1) as f32;
                    let at = pos2(track.left() + t * track.width(), track.center().y);
                    p.rect_filled(Rect::from_center_size(at, vec2(3.0, 6.0)), 0.0, theme::FOUND);
                }
            }
        }

        if split.is_some_and(|s| s.clicked()) {
            self.show_below(ui.ctx(), id);
        } else if row.clicked() {
            self.show(id);
        } else if row.drag_started_by(egui::PointerButton::Primary) {
            self.drag = Some(Drag::Document(id));
        }
        let mut remove = false;
        row.on_hover_text(path).context_menu(|ui| {
            if ui.add_enabled(!open, egui::Button::new("Open below the current one")).clicked() {
                self.show_below(ui.ctx(), id);
            }
            remove = ui.button("Remove from project, with its excerpts").clicked();
        });
        if remove {
            self.remove_document(id);
            return None;
        }
        Some(r)
    }

    // ---- The open documents ----

    pub fn document_pane(&mut self, ui: &mut egui::Ui) {
        ui.painter().rect_filled(ui.max_rect(), 0.0, theme::desk());
        if self.project.documents.is_empty() {
            self.welcome(ui);
            return;
        }
        self.reading_tools(ui);
        let area = ui.available_rect_before_wrap();
        self.dividers(ui, area);
        let rects = self.view_rects(area);
        let docs: Vec<Id> = self.views.iter().map(|v| v.doc).collect();
        let several = docs.len() > 1;
        for (id, rect) in docs.into_iter().zip(&rects) {
            // Something in an earlier view may have closed this one.
            if self.is_open(id) {
                let mut child =
                    ui.new_child(egui::UiBuilder::new().max_rect(*rect).id_salt(("view", id)));
                child.set_clip_rect(rect.intersect(ui.clip_rect()));
                child.spacing_mut().item_spacing.y = 0.0;
                self.view_header(&mut child, id, several);
                if self.is_open(id) {
                    self.document(&mut child, id);
                }
            }
        }
        self.land_document(ui, &rects);
    }

    fn view_rects(&self, area: Rect) -> Vec<Rect> {
        let room = area.height() - DIVIDER * (self.views.len() as f32 - 1.0);
        let total: f32 = self.views.iter().map(|v| v.share).sum();
        let mut y = area.top();
        let rect = |v: &View| {
            let h = room * v.share / total;
            let r = Rect::from_x_y_ranges(area.x_range(), y..=y + h);
            y += h + DIVIDER;
            r
        };
        self.views.iter().map(rect).collect()
    }

    fn dividers(&mut self, ui: &mut egui::Ui, area: Rect) {
        let rects = self.view_rects(area);
        let total: f32 = self.views.iter().map(|v| v.share).sum();
        for i in 1..rects.len() {
            let (above, below) = (rects[i - 1], rects[i]);
            let bar = Rect::from_x_y_ranges(area.x_range(), above.bottom()..=below.top());
            let r = ui.interact(bar, ui.scope_id().with(("divider", i)), Sense::drag());
            let on = r.hovered() || r.dragged();
            ui.painter().rect_filled(bar, 0.0, if on { theme::accent() } else { theme::edge() });
            if on {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
            }
            if let (true, Some(p)) = (r.dragged(), r.interact_pointer_pos()) {
                let both = above.height() + below.height();
                let least = LEAST_HEIGHT.min(both / 2.0);
                let height = (p.y - DIVIDER / 2.0 - above.top()).min(both - least).max(least);
                let per_point = total / rects.iter().map(|r| r.height()).sum::<f32>();
                self.views[i - 1].share = height * per_point;
                self.views[i].share = (both - height) * per_point;
            }
        }
    }

    fn view_header(&mut self, ui: &mut egui::Ui, id: Id, several: bool) {
        let title = self.project.document(id).map_or(String::new(), |d| d.title.clone());
        let color = theme::document(self.project.document_number(id));
        let (r, header) =
            ui.allocate_exact_size(vec2(ui.available_width(), HEADER), Sense::click());
        let on = several && self.active == Some(id);
        let p = ui.painter_at(r);
        p.rect_filled(r, 0.0, if on { ui.visuals().selection.bg_fill } else { theme::group() });
        p.rect_filled(r.with_max_x(r.left() + 4.0), 0.0, color);
        let mut job = egui::text::LayoutJob::simple_singleline(
            title,
            FontId::proportional(13.5),
            theme::ink(),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 90.0);
        let g = p.layout_job(job);
        p.galley(pos2(r.left() + 14.0, r.center().y - g.size().y / 2.0), g, theme::ink());
        if header.clicked() {
            self.active = Some(id);
        }
        if several {
            let at =
                Rect::from_min_max(pos2(r.right() - 64.0, r.top() + 3.0), r.max - vec2(6.0, 3.0));
            if ui.put(at, egui::Button::new("Close").small()).clicked() {
                self.close_view(id);
            }
        }
    }

    /// Show where a document dragged from the list will go, and put it there.
    fn land_document(&mut self, ui: &egui::Ui, rects: &[Rect]) {
        let Some(Drag::Document(id)) = self.drag else { return };
        let ctx = ui.ctx();
        let Some(at) = ctx.input(|i| i.pointer.interact_pos()) else { return };
        let landing = rects.iter().enumerate().find(|(_, r)| r.contains(at)).map(|(i, r)| {
            let below = at.y > r.center().y;
            Landing { index: i + below as usize, line: if below { r.bottom() } else { r.top() } }
        });
        if ctx.input(|i| i.pointer.any_down()) {
            let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("drag-document"));
            let top = ctx.layer_painter(layer);
            if let (Some(l), Some(first)) = (&landing, rects.first()) {
                let r = Rect::from_x_y_ranges(first.x_range(), l.line - 3.0..=l.line + 3.0);
                top.rect_filled(r, 0.0, theme::accent());
            }
            let title = self.project.document(id).map_or("", |d| &d.title).to_string();
            let g = top.layout_no_wrap(title, FontId::proportional(13.0), theme::ink());
            let r = Rect::from_min_size(at + vec2(12.0, 10.0), g.size() + vec2(18.0, 12.0));
            top.rect_filled(r, 4.0, theme::label());
            top.rect_stroke(r, 4.0, Stroke::new(1.5, theme::accent()), StrokeKind::Middle);
            top.galley(r.min + vec2(9.0, 6.0), g, theme::ink());
            ctx.set_cursor_icon(CursorIcon::Grabbing);
        } else {
            self.drag = None;
            if let Some(l) = landing {
                self.show_at(ctx, id, l.index);
            }
        }
    }

    /// The controls above the pages: how to select, and what to show.
    fn reading_tools(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 6));
        frame.fill(ui.visuals().panel_fill).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                if !self.settings.show_list {
                    if circle_button(ui, true, 12.0)
                        .on_hover_text("Show the list of documents (F9)")
                        .clicked()
                    {
                        self.show_list(ui.ctx(), true);
                    }
                    ui.separator();
                }
                ui.label("Select:");
                let text = egui::Button::selectable(!self.box_tool, "Text");
                let hint = "Drag over words. Starting on a figure or blank paper draws a box.";
                if ui.add(text).on_hover_text(hint).clicked() {
                    self.box_tool = false;
                }
                let area = egui::Button::selectable(self.box_tool, "Box");
                let hint = format!("Drag a box around anything on the page (B, or {ALT}+drag)");
                if ui.add(area).on_hover_text(hint).clicked() {
                    self.box_tool = true;
                }
                ui.separator();
                ui.label("Focus:");
                for (mode, name, hint) in [
                    (Focus::Off, "Off", "Show the whole document"),
                    (Focus::Highlights, "Highlights", "Fold away all but highlights and excerpts"),
                    (Focus::Search, "Search results", "Fold away all but the search results"),
                ] {
                    let on = mode != Focus::Search || !self.hits.is_empty();
                    let label = egui::Button::selectable(self.focus == mode, name);
                    if ui.add_enabled(on, label).on_hover_text(hint).clicked() {
                        self.focus = mode;
                    }
                }
                if self.focus != Focus::Off {
                    ui.add(egui::Slider::new(&mut self.context, 0.0..=300.0).show_value(false))
                        .on_hover_text(format!("How much surrounding text to show ({ALT}+wheel)"));
                }
            });
        });
    }
}

/// A circle with a triangle that points left or right.
pub fn circle_button(ui: &mut egui::Ui, right: bool, radius: f32) -> egui::Response {
    let (r, b) = ui.allocate_exact_size(egui::Vec2::splat(radius * 2.0 + 2.0), Sense::click());
    let color = if b.hovered() { theme::ink() } else { theme::accent() };
    let (c, way) = (r.center(), if right { 1.0 } else { -1.0 });
    ui.painter().circle_filled(c, radius, color);
    let k = radius / 12.0;
    let corners = [(5.0, 0.0), (-3.0, -5.0), (-3.0, 5.0)];
    let triangle = corners.map(|(x, y)| c + vec2(x * way, y) * k).to_vec();
    ui.painter().add(egui::Shape::convex_polygon(triangle, theme::card(), Stroke::NONE));
    b
}
