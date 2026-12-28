//! The document pane: reading, selecting, highlighting and folding.

use crate::{
    app::{App, Drag, Focus, Selection},
    links::NewLink,
    theme,
};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Key, Modifiers, Painter, Pos2, Sense,
    Stroke, StrokeKind,
};
use liquidnote_core::{
    fold::hide_all_but,
    model::{page_offsets, Fold},
    Anchor, Card, Color, FoldLayout, Id, PagePoint, PageText, Rect, TextPos,
};
use liquidnote_pdf::RenderRequest;

/// Width of the strip on the left where folds are drawn, in screen points.
const STRIP: f32 = 24.0;
/// Height of a fold bar on screen.
const BAR: f32 = 22.0;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 5.0;
/// How near to words, in points, a drag must start to select them.
const TEXT_REACH: f32 = 9.0;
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
    /// How wide the pane was when the pages were last fitted to it.
    fitted: f32,
    jump: Option<Anchor>,
    flash: Option<(Anchor, f64)>,
    /// Where the pages were last drawn, while the document is in view.
    frame: Option<Frame>,
}

impl DocState {
    pub fn opened(&mut self, sizes: Vec<(f32, f32)>) {
        (self.offsets, self.total) = page_offsets(sizes.iter().map(|s| s.1));
        self.texts = vec![None; sizes.len()];
        self.sizes = sizes;
        self.status = Status::Ready;
    }

    pub fn out_of_view(&mut self) {
        self.frame = None;
    }

    /// Where a point on a page is on screen, which may be outside the pane
    /// that is also returned. A folded point is at its fold.
    pub fn on_screen(&self, p: &PagePoint) -> Option<(Pos2, egui::Rect)> {
        let (f, size) = (self.frame.as_ref()?, self.sizes.get(p.page)?);
        let y = f.view_to_screen(self.layout.to_view(self.offsets[p.page] + p.y));
        Some((pos2(f.page_left(size.0) + p.x * f.zoom, y), f.rect))
    }

    pub fn is_folded(&self, p: &PagePoint) -> bool {
        self.offsets.get(p.page).is_some_and(|o| self.layout.is_hidden(o + p.y))
    }

    /// The point on a page under a place on screen.
    pub fn point_at(&self, doc: Id, at: Pos2) -> Option<PagePoint> {
        let f = self.frame.as_ref().filter(|f| f.rect.contains(at))?;
        if self.layout.is_hidden(self.layout.to_doc(f.screen_to_view(at.y))) {
            return None;
        }
        let (page, x, y) = f.locate(self, at);
        let (w, h) = self.sizes[page];
        Some(PagePoint { doc, page, x: x.clamp(0.0, w), y: y.clamp(0.0, h) })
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
        self.show(a.doc);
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
                let points = self.project.page_links.iter().map(|l| crate::links::around(&l.point));
                let points: Vec<_> = points.collect();
                highlights
                    .chain(excerpts)
                    .chain(&points)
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

    /// One open document, filling the rest of its view.
    pub fn document(&mut self, ui: &mut egui::Ui, id: Id) {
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
                    self.locate(ui.ctx(), id);
                } else if remove {
                    self.remove_document(id);
                }
            }
        }
    }

    pub fn welcome(&mut self, ui: &mut egui::Ui) {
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

    fn pages(&mut self, ui: &mut egui::Ui, id: Id) {
        let (rect, whole) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        // Beside the open list, the outermost part belongs to the list's edge.
        let edge = if self.settings.show_list { theme::EDGE } else { 0.0 };
        let inner = rect.with_min_x(rect.left() + edge);
        let response = ui.interact(inner, whole.id.with("pages"), Sense::click_and_drag());
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let height = rect.height();
        {
            let d = self.docs.get_mut(&id).unwrap();
            if self.focus == Focus::Off {
                d.revealed.clear();
            }
        }
        self.fit_width(id, rect);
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
        d.frame = Some(frame);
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

    /// Whenever the pane has another width, make the pages fill it, and leave
    /// what is at its top there. Zooming by hand lasts until then.
    fn fit_width(&mut self, id: Id, rect: egui::Rect) {
        let d = self.docs.get_mut(&id).unwrap();
        if d.zoom != 0.0 && (d.fitted - rect.width()).abs() < 0.5 {
            return;
        }
        let first = d.zoom == 0.0;
        let top = d.layout.to_doc(d.scroll);
        // Even the widest pages must fit, so this may go below MIN_ZOOM.
        d.zoom = ((rect.width() - STRIP - 24.0) / d.widest()).clamp(0.05, MAX_ZOOM);
        d.fitted = rect.width();
        d.scroll_x = 0.0;
        if !first {
            self.relayout(id, rect.height(), 0.0);
            let d = self.docs.get_mut(&id).unwrap();
            d.scroll = d.layout.to_view(top);
        }
    }

    fn wheel(&mut self, ctx: &egui::Context, id: Id, rect: egui::Rect, r: &egui::Response) {
        // Also while a link is being drawn, to reach a point further on.
        let Some(at) = ctx.pointer_hover_pos().filter(|_| r.contains_pointer()) else { return };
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
            d.zoom = (d.zoom * zoom).clamp(MIN_ZOOM.min(d.zoom), MAX_ZOOM);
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
        // A quick tap can press and release within one frame.
        let mine = r.is_pointer_button_down_on() || r.clicked();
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
        // Dragging from words selects them; from anywhere else it draws a box.
        let draws_box = self.box_tool || alt || !text.is_some_and(|t| t.hit(x, y, TEXT_REACH));
        let on_selection =
            matches!(self.selection, Some(Selection::Text { .. } | Selection::Area { .. }))
                && self.passage().is_some_and(|(a, _)| a.doc == id && a.contains(page, x, y));

        // A drag that starts on a line still selects the words under it.
        let on_link = self.page_link_at(at).filter(|_| bar.is_none() && !in_strip);
        if r.hovered() && self.drag.is_none() {
            ctx.set_cursor_icon(if self.link_tool {
                CursorIcon::Crosshair
            } else if bar.is_some() {
                CursorIcon::PointingHand
            } else if in_strip {
                CursorIcon::ResizeVertical
            } else if on_link.is_some() {
                CursorIcon::PointingHand
            } else if on_selection {
                CursorIcon::Grab
            } else if draws_box {
                CursorIcon::Crosshair
            } else {
                CursorIcon::Text
            });
        }

        if mine && (middle || pressed) {
            self.drag_doc = Some(id);
            self.active = Some(id);
        }
        if mine && pressed {
            // A drag would leave a note or the search box taking the keys.
            ctx.memory_mut(|m| m.focused().into_iter().for_each(|f| m.surrender_focus(f)));
        }
        if mine && middle {
            self.drag = Some(Drag::PanDocument);
        } else if mine && pressed && self.link_tool {
            let point = self.docs[&id].point_at(id, at);
            self.drag = point.map(|p| Drag::Link(NewLink::from_page(p)));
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
            } else if let (true, Some(Selection::Text { doc, from, .. }), Some(to)) =
                (shift && !self.box_tool, &self.selection, caret)
            {
                if *doc == id {
                    let from = *from;
                    self.selection = Some(Selection::Text { doc: id, from, to });
                    self.drag = Some(Drag::SelectText { from });
                }
            } else if draws_box {
                self.selection = None;
                self.drag = Some(Drag::SelectArea { page, start: (x, y) });
            } else {
                self.selection = None;
                self.drag = caret.map(|from| Drag::SelectText { from });
            }
        }

        if down && matches!(self.drag, Some(Drag::Link(_))) && f.rect.contains(at) {
            self.scroll_at_edge(ctx, id, f, at);
        }

        // Only the view where a drag began follows it.
        let ours = self.drag_doc == Some(id);
        if down && ours {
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
                    let x = (at.x - f.page_left(size.0)) / f.zoom;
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
        } else if let (true, Some(Drag::Fold { from })) = (ours, &self.drag) {
            let from = *from;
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

        if r.double_clicked() && !in_strip && !self.link_tool {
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
        } else if let (true, Some(l)) = (r.clicked() && !self.link_tool, on_link) {
            self.choose_link(l);
        } else if r.clicked() && !in_strip && self.selection.is_none() && !self.link_tool {
            let under = self.project.highlights.iter().rev();
            let mut under = under.filter(|h| h.anchor.doc == id && h.anchor.contains(page, x, y));
            if let Some(h) = under.next() {
                self.selection = Some(Selection::Highlight(h.id));
            } else {
                // Clicking an excerpted passage shows its card.
                let from_here =
                    |c: &&Card| c.source().is_some_and(|s| s.doc == id && s.contains(page, x, y));
                let p = &self.project;
                let card = p.here().find(from_here).or_else(|| p.cards.iter().find(from_here));
                if let Some(c) = card.map(|c| c.id) {
                    self.reveal_card(c);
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
                painter.rect_stroke(
                    sheet,
                    0.0,
                    Stroke::new(1.0, theme::edge()),
                    StrokeKind::Outside,
                );

                let paint = |a: &Anchor, c: Color32| {
                    for part in a.parts.iter().filter(|p| p.page == page) {
                        for r in &part.rects {
                            painter.rect_filled(place(r), 1.0, c);
                        }
                    }
                };
                for c in self.project.cards.iter().filter_map(|c| c.source()) {
                    if c.doc == id {
                        paint(c, theme::wash(theme::ON_PAGE, 0.13));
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
                                let wash = theme::wash(theme::FOUND, 0.35);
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
                    paint(a, theme::wash(theme::ON_PAGE, 0.4 * left));
                }
                if let Some(a) = &selected {
                    paint(a, theme::wash(Color32::from_rgb(40, 130, 200), 0.3));
                    if matches!(self.selection, Some(Selection::Area { .. })) {
                        for part in a.parts.iter().filter(|p| p.page == page) {
                            let line = Stroke::new(1.5, theme::ON_PAGE);
                            let r = place(&part.rects[0]);
                            painter.rect_stroke(r, 0.0, line, StrokeKind::Middle);
                        }
                    }
                }
            }
        }

        // The strip, and the fold being drawn on it.
        let strip = f.rect.with_max_x(f.rect.left() + STRIP);
        painter.vline(strip.right(), f.rect.y_range(), Stroke::new(1.0, theme::edge()));
        if let (Some(Drag::Fold { from }), Some(at)) =
            (&self.drag, ctx.input(|i| i.pointer.interact_pos()))
        {
            let y = f.view_to_screen(d.layout.to_view(*from));
            let range = y.min(at.y)..=y.max(at.y);
            let area = egui::Rect::from_x_y_ranges(f.rect.x_range(), range.clone());
            painter.rect_filled(area, 0.0, theme::wash(theme::accent(), 0.12));
            let bar = egui::Rect::from_x_y_ranges(strip.x_range(), range);
            painter.rect_filled(bar, 0.0, theme::wash(theme::accent(), 0.5));
        } else if ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| strip.contains(p)) {
            painter.rect_filled(strip, 0.0, theme::wash(theme::accent(), 0.12));
        }

        let middle = (f.scroll + bottom.min(d.layout.view_height)) / 2.0;
        let page = d.page_at(d.layout.to_doc(middle));
        let label = format!("Page {} of {}", page + 1, d.sizes.len());
        let galley = painter.layout_no_wrap(label, FontId::proportional(12.0), theme::ink());
        let at = Align2::CENTER_BOTTOM
            .anchor_size(f.rect.center_bottom() - vec2(0.0, 10.0), galley.size());
        painter.rect_filled(at.expand2(vec2(9.0, 4.0)), 6.0, theme::label());
        painter.galley(at.min, galley, theme::ink());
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
        ui.painter().rect_filled(handle, 3.5, if strong { theme::muted() } else { theme::edge() });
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
                        let button = egui::Button::new("Excerpt").sense(Sense::click_and_drag());
                        let r = ui.add(button);
                        if r.drag_started() {
                            self.drag = Some(Drag::Excerpt);
                        } else if r.clicked() {
                            self.excerpt(ctx, None);
                        }
                        r.on_hover_text("Drag to the workspace, or click (E)");
                        if text.is_empty() {
                            return;
                        }
                        for c in Color::ALL {
                            let (r, dot) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                            ui.painter().circle_filled(r.center(), 8.0, theme::highlight(c));
                            if dot.hovered() || c == self.color {
                                let line = Stroke::new(1.5, theme::ink());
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
    painter.rect_filled(area, 0.0, theme::fold());
    for y in [area.top() + 0.5, area.bottom() - 0.5] {
        painter.hline(area.x_range(), y, Stroke::new(1.0, theme::muted()));
    }
    let text = if first == last {
        format!("Part of page {} folded", first + 1)
    } else {
        format!("Folded from page {} to page {}", first + 1, last + 1)
    };
    let font = FontId::proportional(12.0);
    painter.text(area.center(), Align2::CENTER_CENTER, text, font, theme::ink());
}
