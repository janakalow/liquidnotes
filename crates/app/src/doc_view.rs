//! The document pane: reading, selecting, highlighting and folding.

use crate::{
    app::{App, Drag, Focus, Selection},
    theme,
};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Key, Modifiers, Painter, Pos2, Sense,
    Stroke, StrokeKind,
};
use liquidnote_core::{
    fold::hide_all_but,
    model::{page_offsets, Fold},
    Anchor, Color, FoldLayout, Id, PageText, Rect, TextPos,
};
use liquidnote_pdf::RenderRequest;

/// Width of the strip on the left where folds are drawn, in screen points.
const STRIP: f32 = 24.0;
/// Height of a fold bar on screen.
const BAR: f32 = 22.0;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 5.0;
/// Seconds a passage stays lit after jumping to it.
const FLASH: f64 = 1.6;

#[derive(Default)]
pub enum Status {
    #[default]
    Loading,
    Ready,
    Failed(String),
}

#[derive(Default)]
pub struct DocState {
    pub status: Status,
    pub sizes: Vec<(f32, f32)>,
    offsets: Vec<f32>,
    total: f32,
    pub texts: Vec<Option<PageText>>,
    layout: FoldLayout,
    hidden: Vec<(f32, f32)>,
    /// Folds opened by hand while Focus is on, in document y.
    revealed: Vec<(f32, f32)>,
    /// View y at the top of the pane.
    scroll: f32,
    scroll_x: f32,
    /// Screen points per PDF point; 0 until the pane's width is known.
    zoom: f32,
    jump: Option<Anchor>,
    flash: Option<(Anchor, f64)>,
}

impl DocState {
    pub fn opened(&mut self, sizes: Vec<(f32, f32)>) {
        (self.offsets, self.total) = page_offsets(sizes.iter().map(|s| s.1));
        self.texts = vec![None; sizes.len()];
        self.sizes = sizes;
        self.status = Status::Ready;
    }

    fn page_at(&self, doc_y: f32) -> usize {
        self.offsets.partition_point(|o| *o <= doc_y).saturating_sub(1)
    }

    /// Move a fold's edge off the middle of a line of text.
    fn between_lines(&self, doc_y: f32) -> f32 {
        let page = self.page_at(doc_y);
        let Some(Some(text)) = self.texts.get(page) else { return doc_y };
        let y = doc_y - self.offsets[page];
        let mut lines = text.chars.iter().map(|c| c.rect).filter(|r| !r.is_empty());
        match lines.find(|r| r.y0 < y && y < r.y1) {
            Some(r) if y - r.y0 < r.y1 - y => self.offsets[page] + r.y0,
            Some(r) => self.offsets[page] + r.y1,
            None => doc_y,
        }
    }

    fn widest(&self) -> f32 {
        self.sizes.iter().fold(1.0, |w, s| s.0.max(w))
    }

    /// The document y ranges an anchor covers.
    fn spans<'a>(&'a self, a: &'a Anchor) -> impl Iterator<Item = (f32, f32)> + 'a {
        a.parts.iter().filter_map(|p| {
            let (o, b) = (self.offsets.get(p.page)?, p.bounds());
            Some((o + b.y0, o + b.y1))
        })
    }
}

/// Where things are on screen this frame.
#[derive(Clone, Copy)]
struct Frame {
    rect: egui::Rect,
    zoom: f32,
    scroll: f32,
    scroll_x: f32,
}

impl Frame {
    fn new(rect: egui::Rect, d: &DocState) -> Self {
        Self { rect, zoom: d.zoom, scroll: d.scroll, scroll_x: d.scroll_x }
    }
    fn page_left(&self, width: f32) -> f32 {
        let room = self.rect.width() - STRIP;
        self.rect.left() + STRIP + ((room - width * self.zoom) / 2.0).max(8.0) - self.scroll_x
    }
    fn view_to_screen(&self, view_y: f32) -> f32 {
        self.rect.top() + (view_y - self.scroll) * self.zoom
    }
    fn screen_to_view(&self, y: f32) -> f32 {
        self.scroll + (y - self.rect.top()) / self.zoom
    }
    /// The page under a point, and the position on it.
    fn locate(&self, d: &DocState, p: Pos2) -> (usize, f32, f32) {
        let doc_y = d.layout.to_doc(self.screen_to_view(p.y));
        let page = d.page_at(doc_y);
        let x = (p.x - self.page_left(d.sizes[page].0)) / self.zoom;
        (page, x, doc_y - d.offsets[page])
    }
}

impl App {
    /// Show a passage, unfolding it if need be.
    pub fn jump_to(&mut self, a: &Anchor) {
        self.active = Some(a.doc);
        if let Some(d) = self.docs.get_mut(&a.doc) {
            d.jump = Some(a.clone());
        }
    }

    fn finish_jump(&mut self, id: Id, height: f32, now: f64) {
        let d = self.docs.get_mut(&id).unwrap();
        let Some(a) = d.jump.take() else { return };
        let spans: Vec<_> = d.spans(&a).collect();
        let Some(&(top, _)) = spans.first() else { return };
        let touches = |s: f32, e: f32| spans.iter().any(|x| x.0 < e && x.1 > s);
        if self.focus != Focus::Off && touches_hidden(d, &spans) {
            d.revealed.extend(spans.iter().map(|s| (s.0 - 24.0, s.1 + 24.0)));
        }
        d.flash = Some((a, now));
        if self.focus == Focus::Off
            && self.project.folds.iter().any(|f| f.doc == id && touches(f.start, f.end))
        {
            self.edit(|p| p.folds.retain(|f| f.doc != id || !touches(f.start, f.end)));
        }
        self.relayout(id, height, 0.5);
        let d = self.docs.get_mut(&id).unwrap();
        d.scroll = d.layout.to_view(top) - height / d.zoom * 0.3;
    }

    /// Rebuild the folds, holding still whatever is at `hold` (0 top, 1 bottom).
    fn relayout(&mut self, id: Id, height: f32, hold: f32) {
        let hidden = self.hidden(id);
        let d = self.docs.get_mut(&id).unwrap();
        let bar = BAR / d.zoom;
        let old = &d.layout;
        let same_bar = old
            .segments
            .iter()
            .find(|s| s.hidden)
            .is_none_or(|s| (s.view_end - s.view_start - bar).abs() < 0.001);
        if hidden == d.hidden && same_bar && !old.segments.is_empty() {
            return;
        }
        let new = FoldLayout::new(d.total, hidden.clone(), bar);
        if !old.segments.is_empty() {
            let offset = height * hold / d.zoom;
            let held = old.to_doc(d.scroll + offset);
            d.scroll = new.to_view(held) - offset;
        }
        d.layout = new;
        d.hidden = hidden;
    }

    fn hidden(&self, id: Id) -> Vec<(f32, f32)> {
        let d = &self.docs[&id];
        let mut keep: Vec<(f32, f32)> = match self.focus {
            Focus::Off => {
                let folds = self.project.folds.iter().filter(|f| f.doc == id);
                return folds.map(|f| (f.start, f.end)).collect();
            }
            Focus::Highlights => {
                let highlights = self.project.highlights.iter().map(|h| &h.anchor);
                let excerpts = self.project.cards.iter().filter_map(|c| c.source());
                highlights
                    .chain(excerpts)
                    .filter(|a| a.doc == id)
                    .flat_map(|a| d.spans(a))
                    .collect()
            }
            Focus::Search => {
                let mut keep = Vec::new();
                for h in self.hits.iter().filter(|h| h.doc == id) {
                    if let Some(Some(t)) = d.texts.get(h.page) {
                        let o = d.offsets[h.page];
                        let rects = t.rects(h.range.start, h.range.end);
                        keep.extend(rects.iter().map(|r| (o + r.y0, o + r.y1)));
                    }
                }
                keep
            }
        };
        // With nothing to focus on, show everything rather than a blank pane.
        if keep.is_empty() {
            return Vec::new();
        }
        for k in &mut keep {
            *k = (k.0 - self.context, k.1 + self.context);
        }
        keep.extend(&d.revealed);
        hide_all_but(d.total, &keep, 0.0)
    }

    pub fn document_keys(&mut self, ctx: &egui::Context) {
        let Some(d) = self.active.and_then(|a| self.docs.get_mut(&a)) else { return };
        if d.zoom == 0.0 {
            return;
        }
        let page = ctx.content_rect().height() * 0.8 / d.zoom;
        ctx.input_mut(|i| {
            let mut plain = |k| i.consume_key(Modifiers::NONE, k);
            for (key, by) in [
                (Key::PageDown, page),
                (Key::PageUp, -page),
                (Key::ArrowDown, 40.0),
                (Key::ArrowUp, -40.0),
                (Key::Home, f32::NEG_INFINITY),
            ] {
                if plain(key) {
                    d.scroll = (d.scroll + by).max(0.0);
                }
            }
            if plain(Key::End) {
                d.scroll = d.layout.view_height;
            }
            if i.consume_key(Modifiers::COMMAND, Key::Num0) {
                d.zoom = 0.0; // Fit to width again.
            }
        });
    }

    pub fn document_pane(&mut self, ui: &mut egui::Ui) {
        ui.painter().rect_filled(ui.max_rect(), 0.0, theme::DESK);
        if self.project.documents.is_empty() {
            self.welcome(ui);
            return;
        }
        self.tabs(ui);
        let Some(id) = self.active else { return };
        match &self.docs[&id].status {
            Status::Ready => self.pages(ui, id),
            Status::Loading => {
                ui.centered_and_justified(|ui| ui.spinner());
            }
            Status::Failed(e) => {
                let title = self.project.document(id).map_or("", |d| &d.title);
                let text = format!("“{title}” could not be opened: {e}.");
                let (mut locate, mut remove) = (false, false);
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.35);
                    ui.label(text);
                    ui.add_space(10.0);
                    locate = ui.button("Find the file...").clicked();
                    remove = ui.button("Remove it from the project").clicked();
                });
                if locate {
                    self.locate(id);
                } else if remove {
                    self.remove_document(id);
                }
            }
        }
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.35);
            ui.heading("Add a PDF to start reading");
            ui.add_space(4.0);
            ui.label("Choose one or more files, or drop them here.");
            ui.add_space(12.0);
            if ui.button("Add PDFs...").clicked() {
                let files = crate::platform::pick_pdfs();
                self.open_files(ui.ctx(), files);
            }
        });
    }

    fn tabs(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| {
            egui::ScrollArea::horizontal().show(ui, |ui| {
                ui.horizontal(|ui| {
                    for d in &self.project.documents {
                        let on = self.active == Some(d.id);
                        let hits = self.hits.iter().filter(|h| h.doc == d.id).count();
                        let mut name: String = d.title.chars().take(32).collect();
                        if name.len() < d.title.len() {
                            name.push_str("...");
                        }
                        if hits > 0 {
                            name += &format!(" ({hits})");
                        }
                        let tab = ui
                            .add(egui::Button::selectable(on, name))
                            .on_hover_text(d.path.display().to_string());
                        if tab.clicked() {
                            self.active = Some(d.id);
                            self.selection = None;
                        }
                        tab.context_menu(|ui| {
                            if ui.button("Remove from project, with its excerpts").clicked() {
                                remove = Some(d.id);
                            }
                        });
                    }
                });
            });
        });
        if let Some(d) = remove {
            self.remove_document(d);
        }
    }

    fn pages(&mut self, ui: &mut egui::Ui, id: Id) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let height = rect.height();
        {
            let d = self.docs.get_mut(&id).unwrap();
            if d.zoom == 0.0 {
                let fit = (rect.width() - STRIP - 24.0) / d.widest();
                d.zoom = fit.clamp(MIN_ZOOM, 2.0);
            }
            if self.focus == Focus::Off {
                d.revealed.clear();
            }
        }
        self.relayout(id, height, 0.5);
        if self.docs[&id].jump.is_some() {
            self.finish_jump(id, height, now);
        }
        self.wheel(&ctx, id, rect, &response);

        let d = self.docs.get_mut(&id).unwrap();
        let most = (d.layout.view_height - height * 0.6 / d.zoom).max(0.0);
        d.scroll = d.scroll.clamp(0.0, most);
        let spare = (d.widest() * d.zoom + 24.0 - (rect.width() - STRIP)).max(0.0);
        d.scroll_x = d.scroll_x.clamp(0.0, spare);

        let frame = Frame::new(rect, d);
        self.document_mouse(&ctx, id, frame, &response);
        let in_strip = |p: Pos2| p.x < rect.left() + STRIP;
        if response.hover_pos().is_some_and(in_strip) && self.focus == Focus::Off {
            response.clone().on_hover_text("Drag down to fold this part away");
        }
        let painter = ui.painter_at(rect);
        self.paint_pages(&ctx, &painter, id, frame);
        self.paint_scrollbar(ui, id, frame);
        self.selection_bar(&ctx, id, frame);
    }

    fn wheel(&mut self, ctx: &egui::Context, id: Id, rect: egui::Rect, r: &egui::Response) {
        let Some(at) = r.hover_pos() else { return };
        let (zoom, scroll, alt) =
            ctx.input(|i| (i.zoom_delta(), i.smooth_scroll_delta(), i.modifiers.alt));
        if alt && self.focus != Focus::Off {
            if scroll.y != 0.0 {
                self.context = (self.context + scroll.y * 0.4).clamp(0.0, 300.0);
                self.relayout(id, rect.height(), (at.y - rect.top()) / rect.height());
            }
            return;
        }
        let d = self.docs.get_mut(&id).unwrap();
        if zoom != 1.0 {
            // Keep the spot under the pointer where it is.
            let before = Frame::new(rect, d);
            let (page, x, y) = before.locate(d, at);
            let doc_y = d.offsets[page] + y;
            d.zoom = (d.zoom * zoom).clamp(MIN_ZOOM, MAX_ZOOM);
            self.relayout(id, rect.height(), 0.0);
            let d = self.docs.get_mut(&id).unwrap();
            d.scroll = d.layout.to_view(doc_y) - (at.y - rect.top()) / d.zoom;
            let after = Frame::new(rect, d);
            d.scroll_x += after.page_left(d.sizes[page].0) + x * d.zoom - at.x;
        } else if scroll != egui::Vec2::ZERO {
            d.scroll -= scroll.y / d.zoom;
            d.scroll_x -= scroll.x;
        }
    }

    fn document_mouse(&mut self, ctx: &egui::Context, id: Id, f: Frame, r: &egui::Response) {
        let (pressed, middle, down, alt, shift, pointer) = ctx.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.button_pressed(egui::PointerButton::Middle),
                i.pointer.any_down(),
                i.modifiers.alt,
                i.modifiers.shift,
                i.pointer.interact_pos(),
            )
        });
        let Some(at) = pointer else { return };
        let mine = r.is_pointer_button_down_on();
        let d = &self.docs[&id];
        let (page, x, y) = f.locate(d, at);
        let doc_y = d.offsets[page] + y;
        let in_strip = at.x < f.rect.left() + STRIP;
        let bar = d.layout.segments.iter().find(|s| {
            let v = f.screen_to_view(at.y);
            s.hidden && v >= s.view_start && v <= s.view_end
        });
        let bar = bar.map(|s| (s.doc_start, s.doc_end));
        let text = d.texts[page].as_ref();
        let caret = text.map(|t| TextPos { page, index: t.caret_at(x, y) });
        let on_text = text.is_some_and(|t| t.hit(x, y, 3.0));
        let on_selection =
            matches!(self.selection, Some(Selection::Text { .. } | Selection::Area { .. }))
                && self.passage().is_some_and(|(a, _)| a.doc == id && a.contains(page, x, y));

        if r.hovered() && self.drag.is_none() {
            ctx.set_cursor_icon(if bar.is_some() {
                CursorIcon::PointingHand
            } else if in_strip {
                CursorIcon::ResizeVertical
            } else if on_selection {
                CursorIcon::Grab
            } else if alt {
                CursorIcon::Crosshair
            } else if on_text {
                CursorIcon::Text
            } else {
                CursorIcon::Default
            });
        }

        if mine && middle {
            self.drag = Some(Drag::PanDocument);
        } else if mine && pressed {
            self.workspace.clear_selection();
            if let Some(b) = bar {
                self.open_fold(id, b);
            } else if in_strip {
                if self.focus == Focus::Off {
                    self.drag = Some(Drag::Fold { from: doc_y });
                }
            } else if on_selection {
                self.drag = Some(Drag::Excerpt);
            } else if alt {
                self.selection = None;
                self.drag = Some(Drag::SelectArea { page, start: (x, y) });
            } else if let (true, Some(Selection::Text { doc, from, .. }), Some(to)) =
                (shift, &self.selection, caret)
            {
                if *doc == id {
                    let from = *from;
                    self.selection = Some(Selection::Text { doc: id, from, to });
                    self.drag = Some(Drag::SelectText { from });
                }
            } else {
                self.selection = None;
                self.drag = caret.map(|from| Drag::SelectText { from });
            }
        }

        if down {
            match &self.drag {
                Some(Drag::SelectText { from }) => {
                    let from = *from;
                    if let Some(to) = caret {
                        if from != to {
                            self.selection = Some(Selection::Text { doc: id, from, to });
                        }
                    }
                    self.scroll_at_edge(ctx, id, f, at);
                }
                Some(Drag::SelectArea { page: start_page, start }) => {
                    let d = &self.docs[&id];
                    let size = d.sizes[*start_page];
                    let y = doc_y - d.offsets[*start_page];
                    let rect = Rect::new(
                        start.0.clamp(0.0, size.0),
                        start.1.clamp(0.0, size.1),
                        x.clamp(0.0, size.0),
                        y.clamp(0.0, size.1),
                    );
                    if rect.width() > 4.0 && rect.height() > 4.0 {
                        self.selection = Some(Selection::Area { doc: id, page: *start_page, rect });
                    }
                }
                Some(Drag::Fold { .. }) => self.scroll_at_edge(ctx, id, f, at),
                Some(Drag::PanDocument) => {
                    let by = ctx.input(|i| i.pointer.delta());
                    let d = self.docs.get_mut(&id).unwrap();
                    d.scroll -= by.y / d.zoom;
                    d.scroll_x -= by.x;
                    ctx.set_cursor_icon(CursorIcon::Grabbing);
                }
                _ => {}
            }
        } else if let Some(Drag::Fold { from }) = self.drag {
            let (start, end) = (from.min(doc_y), from.max(doc_y));
            if (end - start) * f.zoom > BAR {
                let d = &self.docs[&id];
                let (start, end) = (d.between_lines(start), d.between_lines(end));
                self.edit(|p| {
                    // A fold drawn over others replaces them.
                    let (mut s, mut e) = (start, end);
                    p.folds.retain(|o| {
                        let joins = o.doc == id && o.start <= e && o.end >= s;
                        if joins {
                            (s, e) = (s.min(o.start), e.max(o.end));
                        }
                        !joins
                    });
                    p.folds.push(Fold { doc: id, start: s, end: e });
                });
            }
            self.drag = None;
        }

        if r.double_clicked() && !in_strip {
            if let Some(t) = self.docs[&id].texts[page].as_ref().filter(|_| on_text) {
                let (a, b) = t.word_at(t.caret_at(x, y));
                if a < b {
                    self.selection = Some(Selection::Text {
                        doc: id,
                        from: TextPos { page, index: a },
                        to: TextPos { page, index: b },
                    });
                }
            }
        } else if r.clicked() && !in_strip && self.selection.is_none() {
            let under = self.project.highlights.iter().rev();
            let mut under = under.filter(|h| h.anchor.doc == id && h.anchor.contains(page, x, y));
            if let Some(h) = under.next() {
                self.selection = Some(Selection::Highlight(h.id));
            } else {
                // Clicking an excerpted passage shows its card.
                let card =
                    self.project.cards.iter().find(|c| {
                        c.source().is_some_and(|s| s.doc == id && s.contains(page, x, y))
                    });
                if let Some(c) = card {
                    let c = c.id;
                    self.workspace.reveal(&self.project, c);
                }
            }
        }
    }

    fn open_fold(&mut self, id: Id, (start, end): (f32, f32)) {
        if self.focus == Focus::Off {
            self.edit(|p| p.folds.retain(|f| f.doc != id || f.start >= end || f.end <= start));
        } else if let Some(d) = self.docs.get_mut(&id) {
            d.revealed.push((start, end));
        }
    }

    fn scroll_at_edge(&mut self, ctx: &egui::Context, id: Id, f: Frame, at: Pos2) {
        let over =
            (at.y - (f.rect.bottom() - 20.0)).max(0.0) - (f.rect.top() + 20.0 - at.y).max(0.0);
        if over != 0.0 {
            let d = self.docs.get_mut(&id).unwrap();
            let dt = ctx.input(|i| i.stable_dt).min(0.05);
            d.scroll += over.clamp(-60.0, 60.0) * 14.0 * dt / d.zoom;
            ctx.request_repaint();
        }
    }

    fn paint_pages(&mut self, ctx: &egui::Context, painter: &Painter, id: Id, f: Frame) {
        let scale = f.zoom * ctx.pixels_per_point();
        let d = &self.docs[&id];
        let bottom = f.screen_to_view(f.rect.bottom());
        let selected = self.passage().filter(|(a, _)| a.doc == id).map(|p| p.0);
        let now = ctx.input(|i| i.time);
        let flash = d.flash.as_ref().and_then(|(a, since)| {
            let left = 1.0 - (now - since) / FLASH;
            (left > 0.0).then_some((a, left as f32))
        });
        if flash.is_some() {
            ctx.request_repaint();
        }

        for s in &d.layout.segments {
            if s.view_end < f.scroll || s.view_start > bottom {
                continue;
            }
            let (top, end) = (f.view_to_screen(s.view_start), f.view_to_screen(s.view_end));
            let area = egui::Rect::from_x_y_ranges(f.rect.x_range(), top..=end);
            if s.hidden {
                paint_fold(painter, area, d.page_at(s.doc_start + 1.0), d.page_at(s.doc_end - 1.0));
                continue;
            }
            let painter = painter.with_clip_rect(area.intersect(f.rect));
            let visible_top = s.doc_start + (f.scroll - s.view_start).max(0.0);
            let visible_end = s.doc_start + bottom.min(s.view_end) - s.view_start;
            for page in d.page_at(visible_top)..=d.page_at(visible_end) {
                let (w, h) = d.sizes[page];
                let min = pos2(f.page_left(w), top + (d.offsets[page] - s.doc_start) * f.zoom);
                let sheet = egui::Rect::from_min_size(min, vec2(w, h) * f.zoom);
                let place = |r: &Rect| {
                    egui::Rect::from_min_max(
                        min + vec2(r.x0, r.y0) * f.zoom,
                        min + vec2(r.x1, r.y1) * f.zoom,
                    )
                };
                painter.rect_filled(sheet, 0.0, Color32::WHITE);
                let request = RenderRequest { doc: id, page, crop: None, scale };
                if let Some(t) = self.images.get(request) {
                    let uv = egui::Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
                    painter.image(t, sheet, uv, Color32::WHITE);
                }
                painter.rect_stroke(sheet, 0.0, Stroke::new(1.0, theme::EDGE), StrokeKind::Outside);

                let paint = |a: &Anchor, c: Color32| {
                    for part in a.parts.iter().filter(|p| p.page == page) {
                        for r in &part.rects {
                            painter.rect_filled(place(r), 1.0, c);
                        }
                    }
                };
                for c in self.project.cards.iter().filter_map(|c| c.source()) {
                    if c.doc == id {
                        paint(c, theme::wash(theme::ACCENT, 0.13));
                    }
                }
                for h in self.project.highlights.iter().filter(|h| h.anchor.doc == id) {
                    paint(&h.anchor, theme::wash(theme::highlight(h.color), 0.36));
                }
                if let Some(t) = &d.texts[page] {
                    for (i, h) in self.hits.iter().enumerate() {
                        if h.doc == id && h.page == page {
                            for r in t.rects(h.range.start, h.range.end) {
                                let on = self.hit == Some(i);
                                let wash = theme::wash(Color32::from_rgb(255, 140, 0), 0.35);
                                painter.rect_filled(place(&r), 1.0, wash);
                                if on {
                                    let line = Stroke::new(1.5, Color32::from_rgb(190, 90, 0));
                                    painter.rect_stroke(place(&r), 1.0, line, StrokeKind::Outside);
                                }
                            }
                        }
                    }
                }
                if let Some((a, left)) = flash {
                    paint(a, theme::wash(theme::ACCENT, 0.4 * left));
                }
                if let Some(a) = &selected {
                    paint(a, theme::wash(Color32::from_rgb(40, 130, 200), 0.3));
                    if matches!(self.selection, Some(Selection::Area { .. })) {
                        for part in a.parts.iter().filter(|p| p.page == page) {
                            let line = Stroke::new(1.5, theme::ACCENT);
                            let r = place(&part.rects[0]);
                            painter.rect_stroke(r, 0.0, line, StrokeKind::Middle);
                        }
                    }
                }
            }
        }

        // The strip, and the fold being drawn on it.
        let strip = f.rect.with_max_x(f.rect.left() + STRIP);
        painter.vline(strip.right(), f.rect.y_range(), Stroke::new(1.0, theme::EDGE));
        if let (Some(Drag::Fold { from }), Some(at)) =
            (&self.drag, ctx.input(|i| i.pointer.interact_pos()))
        {
            let y = f.view_to_screen(d.layout.to_view(*from));
            let range = y.min(at.y)..=y.max(at.y);
            let area = egui::Rect::from_x_y_ranges(f.rect.x_range(), range.clone());
            painter.rect_filled(area, 0.0, theme::wash(theme::ACCENT, 0.12));
            let bar = egui::Rect::from_x_y_ranges(strip.x_range(), range);
            painter.rect_filled(bar, 0.0, theme::wash(theme::ACCENT, 0.5));
        } else if ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| strip.contains(p)) {
            painter.rect_filled(strip, 0.0, theme::wash(theme::ACCENT, 0.12));
        }

        let middle = (f.scroll + bottom.min(d.layout.view_height)) / 2.0;
        let page = d.page_at(d.layout.to_doc(middle));
        let label = format!("Page {} of {}", page + 1, d.sizes.len());
        let galley = painter.layout_no_wrap(label, FontId::proportional(12.0), theme::INK);
        let at = Align2::CENTER_BOTTOM
            .anchor_size(f.rect.center_bottom() - vec2(0.0, 10.0), galley.size());
        painter.rect_filled(at.expand2(vec2(9.0, 4.0)), 6.0, Color32::from_white_alpha(235));
        painter.galley(at.min, galley, theme::INK);
    }

    fn paint_scrollbar(&mut self, ui: &egui::Ui, id: Id, f: Frame) {
        let d = self.docs.get_mut(&id).unwrap();
        let shown = f.rect.height() / d.zoom;
        if d.layout.view_height <= shown {
            return;
        }
        let track = f.rect.with_min_x(f.rect.right() - 12.0);
        let r = ui.interact(track, ui.scope_id().with("scrollbar"), Sense::click_and_drag());
        let per_view = track.height() / d.layout.view_height;
        let handle_height = (shown * per_view).max(28.0);
        if r.is_pointer_button_down_on() {
            if let Some(p) = r.interact_pointer_pos() {
                let t =
                    (p.y - track.top() - handle_height / 2.0) / (track.height() - handle_height);
                d.scroll = t.clamp(0.0, 1.0) * (d.layout.view_height - shown);
                self.drag = None;
            }
        }
        let t = (d.scroll / (d.layout.view_height - shown)).clamp(0.0, 1.0);
        let top = track.top() + t * (track.height() - handle_height);
        let handle =
            egui::Rect::from_min_size(pos2(track.left() + 3.0, top), vec2(7.0, handle_height));
        let strong = r.hovered() || r.dragged();
        ui.painter().rect_filled(handle, 3.5, if strong { theme::MUTED } else { theme::EDGE });
    }

    /// Actions beside whatever is selected.
    fn selection_bar(&mut self, ctx: &egui::Context, id: Id, f: Frame) {
        if ctx.input(|i| i.pointer.any_down()) && self.drag.is_some() {
            return;
        }
        let Some((a, text)) = self.passage().filter(|(a, _)| a.doc == id) else { return };
        let d = &self.docs[&id];
        let (first, last) = (&a.parts[0], a.parts.last().unwrap());
        let bottom = d.layout.to_view(d.offsets[last.page] + last.bounds().y1);
        let left = f.page_left(d.sizes[first.page].0) + last.bounds().x0 * f.zoom;
        let y = f.view_to_screen(bottom) + 8.0;
        if y < f.rect.top() || y > f.rect.bottom() + 8.0 {
            return;
        }
        let at = pos2(left.max(f.rect.left() + STRIP + 4.0), y.min(f.rect.bottom() - 44.0));
        egui::Area::new(egui::Id::unique("selection-bar"))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .constrain_to(f.rect)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("Excerpt").on_hover_text("E, or drag it across").clicked() {
                            self.excerpt(ctx, None);
                        }
                        if text.is_empty() {
                            return;
                        }
                        for c in Color::ALL {
                            let (r, dot) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                            ui.painter().circle_filled(r.center(), 8.0, theme::highlight(c));
                            if dot.hovered() || c == self.color {
                                let line = Stroke::new(1.5, theme::INK);
                                ui.painter().circle_stroke(r.center(), 9.5, line);
                            }
                            if dot.on_hover_text(format!("Highlight in {c:?} (H)")).clicked() {
                                self.highlight(c);
                            }
                        }
                        if ui.button("Copy").clicked() {
                            self.copy(ctx);
                        }
                        if let Some(Selection::Highlight(h)) = self.selection {
                            if ui.button("Remove").on_hover_text("Delete").clicked() {
                                self.edit(|p| p.highlights.retain(|x| x.id != h));
                                self.selection = None;
                            }
                        }
                    });
                });
            });
    }
}

fn touches_hidden(d: &DocState, spans: &[(f32, f32)]) -> bool {
    spans.iter().any(|s| d.layout.is_hidden((s.0 + s.1) / 2.0))
}

fn paint_fold(painter: &Painter, area: egui::Rect, first: usize, last: usize) {
    painter.rect_filled(area, 0.0, theme::FOLD);
    for y in [area.top() + 0.5, area.bottom() - 0.5] {
        painter.hline(area.x_range(), y, Stroke::new(1.0, theme::MUTED));
    }
    let text = if first == last {
        format!("Part of page {} folded", first + 1)
    } else {
        format!("Folded from page {} to page {}", first + 1, last + 1)
    };
    let font = FontId::proportional(12.0);
    painter.text(area.center(), Align2::CENTER_CENTER, text, font, theme::INK);
}
