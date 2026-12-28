//! The workspace: a canvas of notes and excerpts to arrange, group and link.

use crate::{
    app::{App, Drag},
    formatting::{self, Part},
    links::{is_near, NewLink},
    platform::COMMAND,
    theme,
};
use eframe::egui::{
    self, epaint::CubicBezierShape, pos2, vec2, Align2, Color32, CursorIcon, FontId, Key, Painter,
    Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2,
};
use liquidnote_core::{Anchor, Card, CardKind, Format, History, Id, Project, Style};
use liquidnote_pdf::RenderRequest;
use std::{collections::HashMap, ops::Range, sync::Arc};

pub const CARD_WIDTH: f32 = 280.0;
const PAD: f32 = 12.0;
/// The green bar on a card that comes from a document.
const BAR: f32 = 18.0;
/// Room for the mark that says which document.
const MARK: f32 = 12.0;
const SMALL: f32 = 11.5;
/// More characters than a source line ever has.
const LABEL: usize = 80;
const MIN_ZOOM: f32 = 0.15;
const MAX_ZOOM: f32 = 3.0;
const HALO: f32 = 10.0;

pub struct Editing {
    pub id: Id,
    /// The project before editing began, for undo.
    before: Project,
    focused: bool,
    /// Where the text cursor or selection is, in characters.
    pub part: Part,
    pub range: Range<usize>,
    /// Style chosen for what is typed next.
    pub typing: Option<Style>,
}

impl Editing {
    /// Whether the edit has done anything yet.
    pub fn changed(&self, now: &Project) -> bool {
        self.before != *now
    }
}

pub struct WorkspaceView {
    /// Workspace position at the pane's top left.
    origin: Vec2,
    zoom: f32,
    size: Vec2,
    /// Where the workspace was last drawn on screen.
    pane: Rect,
    cards: Vec<Id>,
    pub link: Option<Id>,
    /// How far along the selected link its trashcan is.
    pub trashcan: Option<f32>,
    pub editing: Option<Editing>,
    /// Where the formatting bar is on screen.
    pub bar: Rect,
    /// The workspace that this shows.
    showing: Id,
    /// Where the others were left, as origin and zoom.
    left: HashMap<Id, (Vec2, f32)>,
}

/// Leaves a margin above and left of the first card.
const START: Vec2 = vec2(-24.0, -24.0);

impl Default for WorkspaceView {
    fn default() -> Self {
        let size = vec2(600.0, 700.0);
        Self {
            origin: START,
            zoom: 1.0,
            size,
            pane: Rect::NOTHING,
            cards: vec![],
            link: None,
            trashcan: None,
            editing: None,
            bar: Rect::NOTHING,
            showing: 0,
            left: HashMap::new(),
        }
    }
}

/// The parts of a card, measured from its top left at normal size.
struct Contents {
    quote: Option<(f32, Arc<egui::Galley>)>,
    picture: Option<Rect>,
    source: Option<(f32, Arc<egui::Galley>)>,
    note: Option<(f32, Arc<egui::Galley>)>,
    note_top: f32,
    height: f32,
}

/// Where a card's contents start, from its left edge.
pub fn inset(c: &Card) -> f32 {
    if c.source().is_some() {
        BAR + 10.0
    } else {
        PAD
    }
}

fn contents(ctx: &egui::Context, p: &Project, c: &Card) -> Contents {
    let left = inset(c);
    let width = c.w - left - PAD;
    let lay = |text: &str, format: &Format, color| {
        ctx.fonts_mut(|f| f.layout_job(formatting::job(text, format, 1.0, color, width)))
    };
    let mut y = PAD;
    let mut out = Contents {
        quote: None,
        picture: None,
        source: None,
        note: None,
        note_top: 0.0,
        height: 0.0,
    };
    match &c.kind {
        CardKind::Note => {}
        CardKind::Quote { text, .. } => {
            let g = lay(text, &c.quote_format, theme::ink());
            let h = g.size().y;
            out.quote = Some((y, g));
            y += h + 5.0;
        }
        CardKind::Area { source } => {
            let b = source.parts[0].bounds();
            let h = width * b.height() / b.width().max(1.0);
            out.picture = Some(Rect::from_min_size(pos2(left, y), vec2(width, h)));
            y += h + 5.0;
        }
        CardKind::Picture(i) => {
            let h = width * i.height as f32 / i.width.max(1) as f32;
            out.picture = Some(Rect::from_min_size(pos2(left, y), vec2(width, h)));
            y += h;
        }
    }
    if let Some(s) = c.source() {
        let title = p.document(s.doc).map_or("Missing document", |d| &d.title);
        let short: String = title.chars().take(34).collect();
        let label = format!("{short}, p. {}", s.first_page() + 1);
        let g = lay(&label, &small(), theme::muted());
        let h = g.size().y;
        out.source = Some((y, g));
        y += h;
    }
    if !c.is_note() && !c.note.is_empty() {
        y += 10.0;
    }
    out.note_top = y;
    if !c.note.is_empty() || c.is_note() {
        let (text, color) = if c.note.is_empty() {
            ("Empty note", theme::muted())
        } else {
            (c.note.as_str(), theme::ink())
        };
        let g = lay(text, &c.note_format, color);
        y += g.size().y;
        out.note = Some((out.note_top, g));
    }
    out.height = y + PAD;
    out
}

/// An editor that looks like the card's own text.
fn frameless(edit: egui::TextEdit<'_>, width: f32) -> egui::TextEdit<'_> {
    // Otherwise Escape takes the focus before the last words have arrived.
    let keys = egui::EventFilter {
        horizontal_arrows: true,
        vertical_arrows: true,
        escape: true,
        ..Default::default()
    };
    let edit = edit.event_filter(keys);
    edit.margin(0.0).frame(egui::Frame::NONE).desired_rows(1).desired_width(width)
}

/// The format of the line that names an excerpt's source.
fn small() -> Format {
    let mut f = Format::default();
    f.apply(LABEL, 0..LABEL, |s| s.size = SMALL);
    f
}

impl WorkspaceView {
    /// Go to another workspace, as it was left.
    pub fn follow(&mut self, id: Id) {
        if self.showing == id {
            return;
        }
        self.left.insert(self.showing, (self.origin, self.zoom));
        (self.origin, self.zoom) = self.left.get(&id).copied().unwrap_or((START, 1.0));
        self.showing = id;
        self.clear_selection();
    }
    pub fn pane(&self) -> Rect {
        self.pane
    }
    fn to_screen(&self, pane: Rect, x: f32, y: f32) -> Pos2 {
        pane.min + (vec2(x, y) - self.origin) * self.zoom
    }
    pub fn zoom(&self) -> f32 {
        self.zoom
    }
    fn to_world(&self, pane: Rect, p: Pos2) -> Vec2 {
        (p - pane.min) / self.zoom + self.origin
    }
    pub fn card_rect(&self, pane: Rect, c: &Card) -> Rect {
        Rect::from_min_size(self.to_screen(pane, c.x, c.y), vec2(c.w, c.h) * self.zoom)
    }

    pub fn select(&mut self, id: Id) {
        self.cards = vec![id];
        self.link = None;
    }
    pub fn selected_cards(&self) -> &[Id] {
        &self.cards
    }
    pub fn clear_selection(&mut self) {
        self.cards.clear();
        self.link = None;
        self.trashcan = None;
    }
    pub fn take_selected(&mut self) -> (Vec<Id>, Option<Id>) {
        (std::mem::take(&mut self.cards), self.link.take())
    }

    pub fn measure(&self, ctx: &egui::Context, p: &mut Project, id: Id) {
        let Some(c) = p.card(id) else { return };
        let h = contents(ctx, p, c).height;
        if let Some(c) = p.card_mut(id) {
            c.h = h;
        }
    }

    /// Put a card in the first free place down the middle of the view.
    pub fn place_in_gap(&self, p: &mut Project, id: Id) {
        let Some(me) = p.card(id).cloned() else { return };
        let width = self.size.x / self.zoom;
        let x = self.origin.x + ((width - me.w) / 2.0).clamp(24.0, 60.0);
        let mut y = self.origin.y + 24.0;
        loop {
            let r = liquidnote_core::Rect::new(x, y, x + me.w, y + me.h).expand(20.0);
            let below = p.cards_in(me.workspace).filter(|c| c.id != id && c.rect().overlaps(&r));
            match below.map(|c| c.y + c.h).max_by(f32::total_cmp) {
                Some(b) => y = b + 24.0,
                None => break,
            }
        }
        if let Some(c) = p.card_mut(id) {
            (c.x, c.y) = (x, y);
        }
    }

    /// Centre a card on a point on screen if there is room there, or else put
    /// it in the first gap.
    pub fn place(&self, p: &mut Project, id: Id, at: Option<Pos2>) {
        let at = at.filter(|at| self.pane.contains(*at));
        if let (Some(at), Some(c)) = (at, p.card(id)) {
            let v = self.to_world(self.pane, at) - vec2(c.w, c.h) / 2.0;
            let r = liquidnote_core::Rect::new(v.x, v.y, v.x + c.w, v.y + c.h);
            if !p.here().any(|o| o.id != id && o.rect().overlaps(&r)) {
                if let Some(c) = p.card_mut(id) {
                    (c.x, c.y) = (v.x, v.y);
                }
                return;
            }
        }
        self.place_in_gap(p, id);
    }

    /// Bring a card into view and select it.
    pub fn reveal(&mut self, p: &Project, id: Id) {
        self.bring_into_view(p, id);
        self.select(id);
    }

    pub fn bring_into_view(&mut self, p: &Project, id: Id) {
        let Some(c) = p.card(id) else { return };
        let shown = self.size / self.zoom;
        let r = c.rect();
        let o = self.origin;
        if r.x0 < o.x || r.y0 < o.y || r.x1 > o.x + shown.x || r.y1 > o.y + shown.y {
            self.origin = vec2(r.x0 + r.x1, r.y0 + r.y1) / 2.0 - shown / 2.0;
        }
    }

    fn fit(&mut self, p: &Project) {
        let all = p.here().map(Card::rect).reduce(|a, b| a.union(&b));
        let Some(r) = all.map(|r| r.expand(30.0)) else { return };
        let zoom = (self.size.x / r.width()).min(self.size.y / r.height());
        self.zoom = zoom.clamp(MIN_ZOOM, 1.0);
        self.origin = vec2(r.x0 + r.x1, r.y0 + r.y1) / 2.0 - self.size / self.zoom / 2.0;
    }

    pub fn start_editing(&mut self, id: Id, before: Project) {
        self.select(id);
        self.editing = Some(Editing {
            id,
            before,
            focused: false,
            part: Part::Note,
            range: 0..0,
            typing: None,
        });
    }
    pub fn edit_selected(&mut self, p: &Project) {
        if let [id] = self.cards[..] {
            self.start_editing(id, p.clone());
        }
    }

    /// Record typing as one undo step. An empty new note is thrown away.
    pub fn finish_editing(&mut self, p: &mut Project, history: &mut History, dirty: &mut bool) {
        let Some(e) = self.editing.take() else { return };
        let empty = p.card(e.id).is_some_and(|c| c.is_note() && c.note.trim().is_empty());
        if empty {
            p.remove_card(e.id);
            self.cards.retain(|c| *c != e.id);
            if e.before.card(e.id).is_none() {
                return;
            }
        }
        if e.before != *p {
            history.record(e.before);
            *dirty = true;
        }
    }
}

impl App {
    pub fn finish_note(&mut self) {
        let mut dirty = false;
        self.workspace.finish_editing(&mut self.project, &mut self.history, &mut dirty);
        if dirty {
            self.mark_dirty();
        }
    }

    pub fn workspace_pane(&mut self, ui: &mut egui::Ui) {
        let (pane, whole) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        // Leaves room to catch the edges on either side.
        let inner = pane.shrink2(vec2(theme::EDGE, 0.0));
        let response = ui.interact(inner, whole.id.with("canvas"), Sense::click_and_drag());
        let ctx = ui.ctx().clone();
        let painter = ui.painter_at(pane);
        self.workspace.size = pane.size();
        self.workspace.pane = pane;
        painter.rect_filled(pane, 0.0, theme::canvas());
        // Undo and opening a project can also change it.
        self.workspace.follow(self.project.current);

        // Keep heights right as text, widths and notes change.
        for i in 0..self.project.cards.len() {
            let c = &self.project.cards[i];
            if c.workspace != self.project.current {
                continue;
            }
            let (id, h) = (c.id, contents(&ctx, &self.project, c).height);
            let editing = self.workspace.editing.as_ref().is_some_and(|e| e.id == id);
            if (c.h - h).abs() > 0.5 && !editing {
                self.project.set_card_height(id, h);
            }
        }

        self.workspace_wheel(&ctx, pane, &response);
        self.workspace_mouse(&ctx, pane, &response);
        self.paint_workspace(&ctx, &painter, pane);
        self.edit_note(ui, pane);
        self.format_bar(&ctx, pane);
        self.paint_drag(&ctx);
        self.workspace_buttons(ui, pane);

        self.workspace_label(&painter, pane);
        if self.project.here().next().is_none() {
            painter.text(
                pane.center(),
                Align2::CENTER_CENTER,
                "Drag selected text or a box here to collect it.\nDouble-click to write a note.",
                FontId::proportional(15.0),
                theme::muted(),
            );
        }
    }

    fn workspace_wheel(&mut self, ctx: &egui::Context, pane: Rect, r: &egui::Response) {
        // Also while a link is being drawn, to reach a card further on.
        let Some(at) = ctx.pointer_hover_pos().filter(|_| r.contains_pointer()) else { return };
        let (zoom, scroll) = ctx.input(|i| (i.zoom_delta(), i.smooth_scroll_delta()));
        let w = &mut self.workspace;
        if zoom != 1.0 {
            let held = w.to_world(pane, at);
            w.zoom = (w.zoom * zoom).clamp(MIN_ZOOM, MAX_ZOOM);
            w.origin = held - (at - pane.min) / w.zoom;
        } else {
            w.origin -= scroll / w.zoom;
        }
    }

    fn halos(&self, pane: Rect) -> Vec<(Id, Rect)> {
        let mut out: Vec<(Id, Rect)> = Vec::new();
        for c in self.project.here() {
            let Some(g) = c.group else { continue };
            let r = self.workspace.card_rect(pane, c).expand(HALO * self.workspace.zoom);
            match out.iter_mut().find(|o| o.0 == g) {
                Some(o) => o.1 = o.1.union(r),
                None => out.push((g, r)),
            }
        }
        out
    }

    pub fn link_ends(&self, pane: Rect, a: Id, b: Id) -> Option<[Pos2; 4]> {
        let ra = self.workspace.card_rect(pane, self.project.card_here(a)?);
        let rb = self.workspace.card_rect(pane, self.project.card_here(b)?);
        Some(curve(ra, rb))
    }

    fn workspace_mouse(&mut self, ctx: &egui::Context, pane: Rect, r: &egui::Response) {
        let (pressed, pan, down, shift, pointer, delta) = ctx.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.button_pressed(egui::PointerButton::Secondary)
                    || i.pointer.button_pressed(egui::PointerButton::Middle),
                i.pointer.any_down(),
                i.modifiers.shift || i.modifiers.command,
                i.pointer.interact_pos(),
                i.pointer.delta(),
            )
        });
        let Some(at) = pointer else { return };
        let zoom = self.workspace.zoom;
        let under = self
            .project
            .here()
            .rev()
            .find(|c| self.workspace.card_rect(pane, c).contains(at))
            .map(|c| c.id);
        // The link dot and the corner stick out, so test them before the card.
        let on_dot = self
            .project
            .here()
            .rev()
            .find(|c| link_dot(self.workspace.card_rect(pane, c)).distance(at) < 9.0);
        let on_dot = on_dot.map(|c| c.id).filter(|d| under.is_none_or(|u| u == *d));
        let on_corner = under.filter(|u| {
            let c = self.project.card(*u).unwrap();
            self.workspace.card_rect(pane, c).max.distance(at) < 14.0
        });
        let on_link = self
            .project
            .links
            .iter()
            .find(|l| self.link_ends(pane, l.from, l.to).is_some_and(|c| is_near(&c, at)));
        let on_link = on_link.map(|l| l.id).or_else(|| self.page_link_at(at));
        let on_halo = self.halos(pane).into_iter().rev().find(|h| h.1.contains(at)).map(|h| h.0);

        let on_bar = under.filter(|u| {
            let c = self.project.card(*u).unwrap();
            let bar = source_bar(self.workspace.card_rect(pane, c), zoom);
            c.source().is_some() && bar.contains(at)
        });

        if r.hovered() && self.drag.is_none() {
            ctx.set_cursor_icon(if on_dot.is_some() || self.link_tool {
                CursorIcon::Crosshair
            } else if on_corner.is_some() {
                CursorIcon::ResizeHorizontal
            } else if on_bar.is_some() || (on_link.is_some() && under.is_none()) {
                CursorIcon::PointingHand
            } else if under.is_some() || on_halo.is_some() {
                CursorIcon::Grab
            } else {
                CursorIcon::Default
            });
        }

        // A quick tap can press and release within one frame.
        let mine = r.is_pointer_button_down_on() || r.clicked();
        if mine && pan {
            self.drag = Some(Drag::PanWorkspace);
        } else if mine && pressed {
            self.finish_note();
            self.selection = None;
            let before = Box::new(self.project.clone());
            if self.link_tool {
                let spot = under.and_then(|u| self.spot_on(u, at));
                self.drag = under.map(|u| Drag::Link(NewLink::from_card(u, spot)));
            } else if let Some(from) = on_dot {
                self.drag = Some(Drag::Link(NewLink::from_card(from, None)));
            } else if let Some(id) = on_corner {
                self.workspace.select(id);
                self.drag = Some(Drag::Resize { id, before });
            } else if let Some(id) = under {
                let chosen = self.workspace.cards.contains(&id);
                if shift {
                    if chosen {
                        self.workspace.cards.retain(|c| *c != id);
                    } else {
                        self.workspace.cards.push(id);
                    }
                    self.workspace.link = None;
                } else {
                    if !chosen {
                        self.workspace.select(id);
                    }
                    let ids = self.workspace.cards.clone();
                    self.drag = Some(Drag::Cards { ids, before, moved: false });
                }
            } else if let Some(l) = on_link {
                self.workspace.clear_selection();
                self.workspace.link = Some(l);
            } else if let Some(g) = on_halo {
                let of_group = self.project.cards.iter().filter(|c| c.group == Some(g));
                self.workspace.cards = of_group.map(|c| c.id).collect();
                self.workspace.link = None;
                let ids = self.workspace.cards.clone();
                self.drag = Some(Drag::Cards { ids, before, moved: false });
            } else {
                self.workspace.clear_selection();
            }
        }

        if down {
            match &mut self.drag {
                Some(Drag::PanWorkspace) => {
                    // The way to where the drag began is not part of it.
                    if !pan {
                        self.workspace.origin -= delta / zoom;
                    }
                    ctx.set_cursor_icon(CursorIcon::Grabbing);
                }
                Some(Drag::Cards { ids, moved, .. }) => {
                    // Ignore the tremble of an ordinary click.
                    let far = ctx.input(|i| i.pointer.is_decidedly_dragging());
                    if far {
                        let by = if *moved {
                            delta
                        } else {
                            let start = ctx.input(|i| i.pointer.press_origin());
                            start.map_or(delta, |s| at - s)
                        };
                        *moved = true;
                        for c in &mut self.project.cards {
                            if ids.contains(&c.id) {
                                c.x += by.x / zoom;
                                c.y += by.y / zoom;
                            }
                        }
                        ctx.set_cursor_icon(CursorIcon::Grabbing);
                    }
                }
                Some(Drag::Resize { id, .. }) => {
                    let x = self.workspace.to_world(pane, at).x;
                    if let Some(c) = self.project.card_mut(*id) {
                        c.w = (x - c.x).clamp(140.0, 900.0);
                    }
                }
                _ => {}
            }
        } else {
            match self.drag.take() {
                Some(Drag::Cards { ids, before, moved: true }) => {
                    if let [id] = ids[..] {
                        self.project.drop_card(id);
                    }
                    self.commit(*before);
                }
                Some(Drag::Resize { before, .. }) => self.commit(*before),
                Some(Drag::Link(new)) => {
                    let far = ctx.input(|i| i.pointer.press_origin()).is_none_or(|o| o != at);
                    self.finish_link(ctx, new, at, under.filter(|_| pane.contains(at)), far);
                }
                Some(Drag::Excerpt) if pane.contains(at) => {
                    let w = self.workspace.to_world(pane, at);
                    self.excerpt(ctx, Some((w.x, w.y)));
                }
                _ => {}
            }
        }

        if let Some(id) = on_bar {
            r.clone().on_hover_text_at_pointer("Go to the source");
            let source = self.project.card(id).and_then(|c| c.source()).cloned();
            if let (true, false, Some(s)) = (r.clicked() && !self.link_tool, shift, source) {
                self.jump_to(&s);
            }
        } else if r.double_clicked() && !self.link_tool {
            self.drag = None;
            match under {
                Some(id) => {
                    let source = self.project.card(id).and_then(|c| c.source()).cloned();
                    match source {
                        Some(s) => self.jump_to(&s),
                        None => self.workspace.start_editing(id, self.project.clone()),
                    }
                }
                None if on_link.is_none() && on_halo.is_none() => {
                    let w = self.workspace.to_world(pane, at);
                    self.new_note(ctx, Some((w.x, w.y)));
                }
                None => {}
            }
        } else if r.clicked() && !shift && !self.link_tool {
            // Links to pages run over the cards.
            if let Some(l) = self.page_link_at(at) {
                self.choose_link(l);
            }
        }
    }

    fn paint_workspace(&mut self, ctx: &egui::Context, painter: &Painter, pane: Rect) {
        let zoom = self.workspace.zoom;
        // A dot grid gives a sense of movement on an empty canvas.
        let step = if zoom < 0.5 { 160.0 } else { 40.0 };
        let o = self.workspace.origin;
        let (cols, rows) = (pane.width() / zoom / step, pane.height() / zoom / step);
        for i in 0..=(cols as i32 + 1) {
            for j in 0..=(rows as i32 + 1) {
                let x = ((o.x / step).floor() + i as f32) * step;
                let y = ((o.y / step).floor() + j as f32) * step;
                let p = self.workspace.to_screen(pane, x, y);
                painter.circle_filled(p, 1.0, theme::grid());
            }
        }
        for (_, r) in self.halos(pane) {
            painter.rect_filled(r, 10.0 * zoom, theme::group());
        }
        for l in &self.project.links {
            let Some(points) = self.link_ends(pane, l.from, l.to) else { continue };
            let on = self.workspace.link == Some(l.id);
            let line = Stroke::new(
                if on { 3.5 } else { 2.2 },
                theme::wash(theme::link(), if on { 1.0 } else { 0.8 }),
            );
            let curve =
                CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, line);
            painter.add(Shape::CubicBezier(curve));
            for end in [points[0], points[3]] {
                painter.circle_filled(end, 4.0, theme::link());
            }
        }

        let hover = ctx.input(|i| i.pointer.hover_pos());
        let linking = self.link_tool || matches!(self.drag, Some(Drag::Link(_)));
        let editing = self.workspace.editing.as_ref().map(|e| e.id);
        for c in self.project.here() {
            let r = self.workspace.card_rect(pane, c);
            if !r.expand(20.0).intersects(pane) {
                continue;
            }
            let on = self.workspace.cards.contains(&c.id);
            let over = hover.is_some_and(|p| r.expand(9.0).contains(p));
            painter.rect_filled(r.translate(vec2(0.0, 1.5)), 4.0, Color32::from_black_alpha(18));
            painter.rect_filled(r, 4.0, theme::card());
            if c.source().is_some() {
                paint_source_bar(painter, source_bar(r, zoom), zoom);
            }
            let edge = if on || (linking && over) {
                Stroke::new(2.0, theme::accent())
            } else {
                Stroke::new(1.0, theme::edge())
            };
            painter.rect_stroke(r, 4.0, edge, StrokeKind::Middle);

            let parts = contents(ctx, &self.project, c);
            let left = inset(c);
            let at = |y: f32| r.min + vec2(left, y) * zoom;
            if let (Some((y, g)), true) = (&parts.quote, editing != Some(c.id)) {
                formatting::paint(painter, at(*y), g, &c.quote_format, zoom, theme::ink());
            }
            if let (Some(p), CardKind::Picture(picture)) = (parts.picture, &c.kind) {
                let to = Rect::from_min_size(r.min + p.min.to_vec2() * zoom, p.size() * zoom);
                let needed = to.width() * ctx.pixels_per_point();
                match self.pictures.get(ctx, c.id, picture, needed) {
                    Some(t) => {
                        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
                        painter.image(t, to, uv, Color32::WHITE);
                    }
                    None => {
                        painter.rect_filled(to, 0.0, theme::desk());
                    }
                }
            }
            if let (Some(p), Some(s)) = (parts.picture, c.source()) {
                let to = Rect::from_min_size(r.min + p.min.to_vec2() * zoom, p.size() * zoom);
                let request = area_request(s, to.width() * ctx.pixels_per_point());
                let open = self
                    .docs
                    .get(&s.doc)
                    .is_some_and(|d| matches!(d.status, crate::doc_view::Status::Ready));
                match open.then(|| self.images.get(request)).flatten() {
                    Some(t) => {
                        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
                        painter.image(t, to, uv, Color32::WHITE);
                    }
                    None => {
                        painter.rect_filled(to, 0.0, theme::desk());
                    }
                }
            }
            if let (Some((y, g)), Some(source)) = (&parts.source, c.source()) {
                let color = theme::document(self.project.document_number(source.doc));
                let start = at(*y);
                let middle = start + vec2(3.5, g.size().y / 2.0) * zoom;
                painter.circle_filled(middle, 3.5 * zoom, color);
                let text = start + vec2(MARK * zoom, 0.0);
                formatting::paint(painter, text, g, &small(), zoom, theme::muted());
            }
            if let (Some((y, g)), true) = (&parts.note, editing != Some(c.id)) {
                if !c.is_note() {
                    let line = r.min.y + (y - 5.0) * zoom;
                    let across = egui::Rangef::new(r.left() + left * zoom, r.right() - PAD * zoom);
                    painter.hline(across, line, Stroke::new(1.0, theme::edge()));
                }
                let color = if c.note.is_empty() { theme::muted() } else { theme::ink() };
                formatting::paint(painter, at(*y), g, &c.note_format, zoom, color);
            }
            if over && !linking && self.drag.is_none() {
                painter.circle_filled(link_dot(r), 6.0, theme::accent());
                painter.circle_stroke(link_dot(r), 6.0, Stroke::new(1.5, theme::card()));
                for d in [4.0, 8.0] {
                    let (a, b) = (r.max - vec2(d, 2.0), r.max - vec2(2.0, d));
                    painter.line_segment([a, b], Stroke::new(1.0, theme::muted()));
                }
            }
        }
    }

    fn edit_note(&mut self, ui: &mut egui::Ui, pane: Rect) {
        let Some(e) = &self.workspace.editing else { return };
        let (id, first, typing) = (e.id, !e.focused, e.typing);
        let Some(c) = self.project.card(id).cloned() else {
            self.workspace.editing = None;
            return;
        };
        let zoom = self.workspace.zoom;
        let parts = contents(ui.ctx(), &self.project, &c);
        let gap = if !c.is_note() && c.note.is_empty() { 10.0 } else { 0.0 };
        let top = parts.note_top + gap;
        let width = (c.w - inset(&c) - PAD) * zoom;
        let mut place = |y: f32| {
            let at = self.workspace.to_screen(pane, c.x + inset(&c), c.y + y);
            let room = Rect::from_min_size(at, vec2(width, 8000.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(room));
            child.set_clip_rect(pane);
            child
        };

        // The quoted words can be selected and formatted, but not rewritten.
        let quote_id = egui::Id::unique(("quote", id));
        let quote = parts.quote.as_ref().map(|(y, _)| {
            let mut text = c.quote().unwrap_or("");
            let mut lay = |ui: &egui::Ui, t: &dyn egui::TextBuffer, width: f32| {
                let job = formatting::job(t.as_str(), &c.quote_format, zoom, theme::ink(), width);
                ui.fonts_mut(|f| f.layout_job(job))
            };
            let edit = egui::TextEdit::multiline(&mut text).id(quote_id).layouter(&mut lay);
            frameless(edit, width).show(&mut place(*y))
        });

        let note_id = egui::Id::unique(("note", id));
        let mut text = c.note.clone();
        let followed = |t: &str| {
            let mut f = c.note_format.clone();
            f.follow_edit(&c.note, t, typing);
            f
        };
        let mut lay = |ui: &egui::Ui, t: &dyn egui::TextBuffer, width: f32| {
            let job = formatting::job(t.as_str(), &followed(t.as_str()), zoom, theme::ink(), width);
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let edit = egui::TextEdit::multiline(&mut text)
            .id(note_id)
            .hint_text("Write here")
            .layouter(&mut lay);
        let note = frameless(edit, width).show(&mut place(top));

        let changed = text != c.note;
        if changed {
            let format = followed(&text);
            if let Some(c) = self.project.card_mut(id) {
                (c.note, c.note_format) = (text, format);
            }
        }
        let height = top + note.response.rect.height() / zoom + PAD;
        self.project.set_card_height(id, height);

        let range = |o: &egui::text_edit::TextEditOutput| {
            let r = o.cursor_range.map(|r| r.as_sorted_char_range());
            r.map_or(0..0, |r| r.start.0..r.end.0)
        };
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            ui.memory_mut(|m| [note_id, quote_id].map(|id| m.surrender_focus(id)));
            self.finish_note();
            return;
        }
        let in_quote = quote.as_ref().filter(|q| q.response.has_focus());
        let now = match in_quote {
            Some(q) => Some((Part::Quote, range(q))),
            None => note.response.has_focus().then(|| (Part::Note, range(&note))),
        };
        let bar = self.workspace.bar;
        let Some(e) = &mut self.workspace.editing else { return };
        e.focused = true;
        if let Some((part, range)) = now {
            if changed || part != e.part || range != e.range {
                e.typing = None;
            }
            (e.part, e.range) = (part, range);
        } else if first {
            note.response.request_focus();
        } else if ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| bar.contains(p)) {
            // Using the bar must not end the edit or lose the selection.
            let id = if e.part == Part::Quote { quote_id } else { note_id };
            let range = egui::text::CCursorRange::two(
                egui::text::CCursor::new(e.range.start),
                egui::text::CCursor::new(e.range.end),
            );
            if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), id) {
                state.cursor.set_char_range(Some(range));
                state.store(ui.ctx(), id);
            }
            ui.memory_mut(|m| m.request_focus(id));
        } else {
            self.finish_note();
        }
    }

    /// What is being carried or drawn across the workspace.
    fn paint_drag(&mut self, ctx: &egui::Context) {
        let Some(at) = ctx.input(|i| i.pointer.interact_pos()) else { return };
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("drag"));
        let top = ctx.layer_painter(layer);
        match &self.drag {
            Some(Drag::Link(new)) => self.paint_new_link(ctx, &top, new, at),
            Some(Drag::Excerpt) if ctx.input(|i| i.pointer.is_decidedly_dragging()) => {
                ctx.set_cursor_icon(CursorIcon::Grabbing);
                let Some((source, text)) = self.passage() else { return };
                if text.is_empty() {
                    return self.paint_dragged_area(ctx, &top, &source, at);
                }
                let mut short: String = text.chars().take(90).collect();
                if short.len() < text.len() {
                    short += "...";
                }
                let g = top.layout(short, FontId::proportional(13.0), theme::ink(), 220.0);
                let r = Rect::from_min_size(at + vec2(12.0, 10.0), g.size() + vec2(18.0, 14.0));
                top.rect_filled(r, 4.0, theme::label());
                top.rect_stroke(r, 4.0, Stroke::new(1.5, theme::accent()), StrokeKind::Middle);
                top.galley(r.min + vec2(9.0, 7.0), g, theme::ink());
            }
            _ => {}
        }
    }

    /// The whole of a dragged area, at the size and place it will land.
    fn paint_dragged_area(
        &mut self,
        ctx: &egui::Context,
        top: &Painter,
        source: &Anchor,
        at: Pos2,
    ) {
        let area = source.parts[0].bounds();
        let page = source.first_page();
        let zoom = self.workspace.zoom.clamp(0.5, 1.5);
        let width = (area_width(source) - BAR - 10.0 - PAD) * zoom;
        let size = vec2(width, width * area.height() / area.width().max(1.0));
        let to = Rect::from_min_size(at - vec2(width / 2.0, 0.0), size);

        let card = to.expand(6.0);
        top.rect_filled(card.translate(vec2(0.0, 3.0)), 4.0, Color32::from_black_alpha(40));
        top.rect_filled(card, 4.0, theme::card());
        // Asked for now, the sharp picture is also ready for the card. Until it
        // comes, the same part of the page on screen stands in for it.
        let sharp = self.images.get(area_request(source, width * ctx.pixels_per_point()));
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        if let Some(t) = sharp {
            top.image(t, to, whole, Color32::WHITE);
        } else if let (Some(t), Some(d)) =
            (self.images.page(source.doc, page), self.docs.get(&source.doc))
        {
            let (w, h) = d.sizes[page];
            let part =
                Rect::from_min_max(pos2(area.x0 / w, area.y0 / h), pos2(area.x1 / w, area.y1 / h));
            top.image(t, to, part, Color32::WHITE);
        }
        top.rect_stroke(card, 4.0, Stroke::new(1.5, theme::accent()), StrokeKind::Middle);
    }

    fn workspace_buttons(&mut self, ui: &mut egui::Ui, pane: Rect) {
        let at = Rect::from_min_size(pane.right_bottom() - vec2(360.0, 40.0), vec2(350.0, 30.0));
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.scope_builder(egui::UiBuilder::new().max_rect(at).layout(layout), |ui| {
            if ui.button("Fit all").on_hover_text("Show every card").clicked() {
                self.workspace.fit(&self.project);
            }
            let percent = format!("{:.0}%", self.workspace.zoom * 100.0);
            if ui.button(percent).on_hover_text("Back to normal size").clicked() {
                self.workspace.zoom = 1.0;
            }
            if ui.button("Paste").on_hover_text(paste_hint()).clicked() {
                self.paste(ui.ctx());
            }
            let link = egui::Button::selectable(self.link_tool, "Link").frame_when_inactive(true);
            let hint = "Draw a line from a card to a place in a PDF, or to another card (L)";
            if ui.add(link).on_hover_text(hint).clicked() {
                self.link_tool = !self.link_tool;
            }
            if ui.button("Note").on_hover_text("N").clicked() {
                self.new_note(ui.ctx(), None);
            }
        });
    }
}

/// How wide a card for an area of a page starts out.
pub fn area_width(source: &Anchor) -> f32 {
    source.parts[0].bounds().width().clamp(140.0, 420.0)
}

/// The picture of an area, to be drawn `width` pixels wide.
fn area_request(source: &Anchor, width: f32) -> RenderRequest {
    let area = source.parts[0].bounds();
    // Steps, so that zooming does not redraw it for every notch.
    let scale = 2f32.powf((width / area.width().max(1.0)).log2().ceil()).clamp(0.5, 8.0);
    RenderRequest { doc: source.doc, page: source.first_page(), crop: Some(area), scale }
}

fn source_bar(card: Rect, zoom: f32) -> Rect {
    card.with_max_x(card.left() + BAR * zoom)
}

/// A green bar with a triangle that points to the document.
fn paint_source_bar(painter: &Painter, bar: Rect, zoom: f32) {
    let corners = egui::CornerRadius { nw: 4, sw: 4, ne: 0, se: 0 };
    painter.rect_filled(bar, corners, theme::SOURCE);
    let (c, size) = (bar.center(), vec2(3.5, 6.0) * zoom);
    let triangle =
        vec![c + vec2(-size.x, 0.0), c + vec2(size.x, -size.y), c + vec2(size.x, size.y)];
    painter.add(Shape::convex_polygon(triangle, Color32::WHITE, Stroke::NONE));
}

fn paste_hint() -> String {
    format!("Add a copied picture ({COMMAND}+V)")
}

pub fn link_dot(r: Rect) -> Pos2 {
    r.right_center()
}

/// A gentle curve between the facing sides of two cards.
fn curve(a: Rect, b: Rect) -> [Pos2; 4] {
    let apart = vec2(
        (b.left() - a.right()).max(a.left() - b.right()),
        (b.top() - a.bottom()).max(a.top() - b.bottom()),
    );
    let (start, end, way) = if apart.x >= apart.y {
        if b.center().x > a.center().x {
            (a.right_center(), b.left_center(), vec2(1.0, 0.0))
        } else {
            (a.left_center(), b.right_center(), vec2(-1.0, 0.0))
        }
    } else if b.center().y > a.center().y {
        (a.center_bottom(), b.center_top(), vec2(0.0, 1.0))
    } else {
        (a.center_top(), b.center_bottom(), vec2(0.0, -1.0))
    };
    let pull = (start.distance(end) * 0.4).min(120.0);
    [start, start + way * pull, end - way * pull, end]
}
