//! Links that run from a card to a point on a page, across both panes.

use crate::{
    app::{App, Drag},
    theme,
    workspace::{inset, link_dot},
};
use eframe::egui::{
    self, epaint::CubicBezierShape, pos2, vec2, Align2, Color32, CursorIcon, FontId, Painter, Pos2,
    Rect, Sense, Shape, Stroke, Vec2,
};
use liquidnote_core::{export::summary, Anchor, Id, PageLink, PagePart, PagePoint};

/// Size of the marker on the page.
const MARKER: f32 = 9.0;
const DOT: f32 = 5.0;

/// The end of a link that stays put while the other is being placed.
enum Fixed {
    /// A card, and the spot on it once that is known.
    Card(Id, Option<(f32, f32)>),
    Page(PagePoint),
}

/// A link being drawn, or an old one with an end being moved.
pub struct NewLink {
    fixed: Fixed,
    moving: Option<Id>,
}

impl NewLink {
    pub fn from_card(card: Id, spot: Option<(f32, f32)>) -> Self {
        Self { fixed: Fixed::Card(card, spot), moving: None }
    }
    pub fn from_page(point: PagePoint) -> Self {
        Self { fixed: Fixed::Page(point), moving: None }
    }
}

/// Where a link is on screen. An end that is out of view waits at the edge.
struct Shown {
    page: Pos2,
    /// Which way the linked point lies when it is out of view.
    page_out: Option<Vec2>,
    card: Pos2,
    card_out: bool,
}

impl Shown {
    fn curve(&self) -> [Pos2; 4] {
        curve(self.page, self.card)
    }
}

/// A point as a passage, to jump to or keep in view.
pub fn around(p: &PagePoint) -> Anchor {
    let r = liquidnote_core::Rect::new(p.x - 8.0, p.y - 8.0, p.x + 8.0, p.y + 8.0);
    Anchor { doc: p.doc, parts: vec![PagePart { page: p.page, rects: vec![r] }] }
}

/// The nearest place inside `r`, or its middle if it has no inside. Unlike
/// `Rect::clamp`, this accepts any rectangle.
fn nearest_in(r: Rect, p: Pos2) -> Pos2 {
    let c = r.center();
    let side = |v: f32, lo: f32, hi: f32, middle: f32| {
        if lo <= hi {
            v.max(lo).min(hi)
        } else {
            middle
        }
    };
    pos2(side(p.x, r.left(), r.right(), c.x), side(p.y, r.top(), r.bottom(), c.y))
}

/// Leaves the page to the right and reaches the card from the left.
fn curve(page: Pos2, card: Pos2) -> [Pos2; 4] {
    let pull = vec2(((card.x - page.x).abs() * 0.5).clamp(30.0, 260.0), 0.0);
    [page, page + pull, card - pull, card]
}

/// A point on a curve: 0 is its start and 1 its end.
fn along(c: &[Pos2; 4], t: f32) -> Pos2 {
    CubicBezierShape::from_points_stroke(*c, false, Color32::TRANSPARENT, Stroke::NONE).sample(t)
}

/// Whether a point is close enough to a curve to mean it.
pub fn is_near(c: &[Pos2; 4], at: Pos2) -> bool {
    let points: Vec<Pos2> = (0..=48).map(|i| along(c, i as f32 / 48.0)).collect();
    points.windows(2).any(|w| {
        let (a, step) = (w[0], w[1] - w[0]);
        let t = ((at - a).dot(step) / step.length_sq().max(0.01)).clamp(0.0, 1.0);
        (a + step * t).distance(at) < 7.0
    })
}

fn paint_curve(painter: &Painter, points: [Pos2; 4], width: f32, strength: f32) {
    let line = Stroke::new(width, theme::wash(theme::link(), strength));
    let curve = CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, line);
    painter.add(Shape::CubicBezier(curve));
}

/// A disc with an arrowhead that points `way`.
fn paint_marker(painter: &Painter, at: Pos2, radius: f32, way: Vec2, color: Color32) {
    painter.circle_filled(at, radius, color);
    let (tip, side) = (way * radius * 0.35, way.rot90() * radius * 0.45);
    let head = vec![at - tip + side, at + tip, at - tip - side];
    painter.add(Shape::line(head, Stroke::new(1.6, Color32::WHITE)));
}

impl App {
    fn shown(&self, l: &PageLink) -> Option<Shown> {
        let pane = self.workspace.pane();
        // A project that was opened just now has not been drawn yet.
        if !pane.is_positive() {
            return None;
        }
        let c = self.project.card_here(l.card)?;
        let rect = self.workspace.card_rect(pane, c);
        let spot = rect.min + vec2(l.spot.0, l.spot.1) * self.workspace.zoom();
        // The card may have become smaller since.
        let spot = nearest_in(rect.shrink(DOT), spot);
        let card = nearest_in(pane, spot);

        let (point, view) = self.docs.get(&l.point.doc)?.on_screen(&l.point)?;
        let page = nearest_in(view.shrink(MARKER), point);
        let off = point - page;
        let page_out = (!view.contains(point)).then(|| {
            if off.y.abs() >= off.x.abs() {
                vec2(0.0, off.y.signum())
            } else {
                vec2(off.x.signum(), 0.0)
            }
        });
        let page = if page_out.is_some() { page } else { point };
        Some(Shown { page, page_out, card, card_out: card != spot })
    }

    /// The link whose line is under a place in the workspace.
    pub fn page_link_at(&self, at: Pos2) -> Option<Id> {
        let hit = self.project.page_links.iter().rev().find(|l| {
            let s = self.shown(l);
            s.is_some_and(|s| !(s.card_out && s.page_out.is_some()) && is_near(&s.curve(), at))
        });
        hit.map(|l| l.id)
    }

    /// A place on screen as a spot on a card.
    pub fn spot_on(&self, card: Id, at: Pos2) -> Option<(f32, f32)> {
        let c = self.project.card(card)?;
        let v =
            (at - self.workspace.card_rect(self.workspace.pane(), c).min) / self.workspace.zoom();
        Some((v.x, v.y))
    }

    /// Beside the first free line of a card, for a link drawn from its edge.
    fn usual_spot(&self, card: Id) -> (f32, f32) {
        let Some(c) = self.project.card(card) else { return (0.0, 0.0) };
        let taken = |y: f32| {
            let mut mine = self.project.page_links.iter().filter(|l| l.card == card);
            mine.any(|l| (l.spot.1 - y).abs() < 6.0)
        };
        let mut y = 20.0;
        while taken(y) && y + 16.0 < c.h {
            y += 16.0;
        }
        (inset(c) - 5.0, y)
    }

    /// The page point under a place on screen, in whichever document is there.
    fn page_under(&self, at: Pos2) -> Option<PagePoint> {
        self.docs.iter().find_map(|(id, d)| d.point_at(*id, at))
    }

    /// Let go of a link at `at`, over a card or not.
    pub fn finish_link(
        &mut self,
        ctx: &egui::Context,
        new: NewLink,
        at: Pos2,
        card: Option<Id>,
        far: bool,
    ) {
        match (new.fixed, card, self.page_under(at)) {
            (Fixed::Card(a, _), Some(b), _) if new.moving.is_none() => {
                if a == b {
                    return;
                }
                self.edit(|p| p.link(a, b));
            }
            (Fixed::Card(c, spot), None, Some(point)) => {
                let spot = spot.unwrap_or_else(|| self.usual_spot(c));
                self.set_page_link(new.moving, c, spot, point);
            }
            (Fixed::Page(point), Some(c), _) => {
                let spot = self.spot_on(c, at).unwrap_or_default();
                self.set_page_link(new.moving, c, spot, point);
            }
            _ => {
                if far {
                    self.say(ctx, "Let go over a card, or over a place on a page.");
                }
                return;
            }
        }
        self.link_tool = false;
        self.selection = None;
        self.workspace.clear_selection();
    }

    fn set_page_link(&mut self, old: Option<Id>, card: Id, spot: (f32, f32), point: PagePoint) {
        self.edit(|p| match p.page_links.iter_mut().find(|l| Some(l.id) == old) {
            Some(l) => (l.card, l.spot, l.point) = (card, spot, point),
            None => {
                p.link_to_page(card, spot, point);
            }
        });
    }

    pub fn paint_new_link(&self, ctx: &egui::Context, top: &Painter, new: &NewLink, at: Pos2) {
        ctx.set_cursor_icon(CursorIcon::Crosshair);
        let over_page = self.page_under(at).is_some();
        let pane = self.workspace.pane();
        match &new.fixed {
            Fixed::Card(id, spot) => {
                let Some(c) = self.project.card(*id) else { return };
                let r = self.workspace.card_rect(pane, c);
                let start = match spot {
                    None if !over_page => link_dot(r),
                    _ => {
                        let (x, y) = spot.unwrap_or_else(|| self.usual_spot(*id));
                        r.min + vec2(x, y) * self.workspace.zoom()
                    }
                };
                let points = if at.x < start.x { curve(at, start) } else { curve(start, at) };
                paint_curve(top, points, 2.5, 0.8);
                top.circle_filled(start, DOT, theme::link());
                if over_page {
                    paint_marker(top, at, MARKER, vec2(-1.0, 0.0), theme::link());
                } else {
                    top.circle_filled(at, DOT, theme::link());
                }
            }
            Fixed::Page(p) => {
                let place = self.docs.get(&p.doc).and_then(|d| d.on_screen(p));
                let Some((start, view)) = place else { return };
                let start = nearest_in(view, start);
                paint_curve(top, curve(start, at), 2.5, 0.8);
                paint_marker(top, start, MARKER, vec2(-1.0, 0.0), theme::link());
                top.circle_filled(at, DOT, theme::link());
            }
        }
    }

    /// Draw the links over both panes, and let their ends be used.
    pub fn page_links(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        let pane = self.workspace.pane();
        let moving = match &self.drag {
            Some(Drag::Link(n)) => n.moving,
            _ => None,
        };
        let links = self.project.page_links.clone();
        for l in links.iter().filter(|l| Some(l.id) != moving) {
            let on = self.workspace.link == Some(l.id)
                || self.workspace.selected_cards().contains(&l.card);
            let title = self.project.document(l.point.doc).map_or("", |d| &d.title);
            let place = format!("Linked to {title}, p. {}", l.point.page + 1);
            if self.elsewhere(l.card).is_some() {
                self.marker_for_elsewhere(ui, l);
                continue;
            }
            let Some(s) = self.shown(l) else {
                self.lone_dot(ui, l, &place);
                continue;
            };
            if s.card_out && s.page_out.is_some() {
                continue;
            }
            let whole = !s.card_out && s.page_out.is_none();
            // Lines that lead out of view are barely there, unless chosen.
            let (strength, dot) = match (whole, on) {
                (true, true) => (1.0, 1.0),
                (true, false) => (0.8, 1.0),
                (false, true) => (0.4, 0.8),
                (false, false) => (0.1, 0.35),
            };
            paint_curve(ui.painter(), s.curve(), if on && whole { 3.5 } else { 2.5 }, strength);

            let color = theme::wash(theme::link(), if whole { 1.0 } else { strength * 1.5 });
            let (radius, way) = match s.page_out {
                None => (MARKER, vec2(-1.0, 0.0)),
                Some(way) => (MARKER - 2.0, way),
            };
            paint_marker(ui.painter(), s.page, radius, way, color);
            let r = Rect::from_center_size(s.page, Vec2::splat(MARKER * 2.0 + 2.0));
            let marker = ui.interact(r, egui::Id::unique(("link-page", l.id)), end_sense());
            let hint = match (s.page_out, self.project.card(l.card)) {
                (None, Some(c)) => {
                    format!("Linked to “{}”\nClick to see it, or drag to move this end", {
                        summary(&self.project, c)
                    })
                }
                _ => format!("{place}\nClick to go there"),
            };
            if marker.drag_started() && s.page_out.is_none() {
                let fixed = Fixed::Card(l.card, Some(l.spot));
                self.drag = Some(Drag::Link(NewLink { fixed, moving: Some(l.id) }));
            } else if marker.clicked() {
                self.choose_link(l.id);
                match s.page_out {
                    None => self.workspace.bring_into_view(&self.project, l.card),
                    Some(_) => self.jump_to(&around(&l.point)),
                }
            }
            hover_end(marker, &hint);

            ui.painter().circle_filled(s.card, DOT, theme::wash(theme::link(), dot));
            if !s.card_out {
                self.card_end(ui, l, s.card, &place, s.page_out.is_some());
            }
        }
        self.link_bar(ctx);
        if self.link_tool && self.drag.is_none() {
            let text = "Drag from a card to a place in the PDF, or to another card. Esc to stop.";
            let font = FontId::proportional(14.0);
            let painter = ui.painter_at(pane);
            let g = painter.layout(text.into(), font, Color32::WHITE, pane.width() - 50.0);
            let r = Align2::CENTER_TOP.anchor_size(pane.center_top() + vec2(0.0, 16.0), g.size());
            painter.rect_filled(r.expand2(vec2(12.0, 7.0)), 6.0, theme::ON_PAGE);
            painter.galley(r.min, g, Color32::WHITE);
        }
    }

    /// The page end of a link whose card is in another workspace.
    fn marker_for_elsewhere(&mut self, ui: &egui::Ui, l: &PageLink) {
        let place = self.docs.get(&l.point.doc).and_then(|d| d.on_screen(&l.point));
        let Some((at, view)) = place else { return };
        if !view.shrink(MARKER).contains(at) {
            return;
        }
        let (Some(name), Some(c)) = (self.elsewhere(l.card), self.project.card(l.card)) else {
            return;
        };
        let hint = format!(
            "Linked to “{}”\nin the workspace “{name}”. Click to go there",
            summary(&self.project, c)
        );
        paint_marker(ui.painter(), at, MARKER, vec2(-1.0, 0.0), theme::wash(theme::link(), 0.45));
        let r = Rect::from_center_size(at, Vec2::splat(MARKER * 2.0 + 2.0));
        let marker = ui.interact(r, egui::Id::unique(("link-page", l.id)), end_sense());
        if marker.clicked() {
            self.reveal_card(l.card);
            self.choose_link(l.id);
        }
        hover_end(marker, &hint);
    }

    /// The link of a card to a document that is not open.
    fn lone_dot(&mut self, ui: &egui::Ui, l: &PageLink, place: &str) {
        let pane = self.workspace.pane();
        let Some(c) = self.project.card_here(l.card) else { return };
        let r = self.workspace.card_rect(pane, c);
        let at = nearest_in(r, r.min + vec2(l.spot.0, l.spot.1) * self.workspace.zoom());
        if pane.contains(at) {
            ui.painter().circle_filled(at, DOT, theme::link());
            self.card_end(ui, l, at, place, true);
        }
    }

    fn card_end(&mut self, ui: &egui::Ui, l: &PageLink, at: Pos2, place: &str, away: bool) {
        let r = Rect::from_center_size(at, Vec2::splat(DOT * 2.0 + 6.0));
        let dot = ui.interact(r, egui::Id::unique(("link-card", l.id)), end_sense());
        if dot.drag_started() {
            let fixed = Fixed::Page(l.point);
            self.drag = Some(Drag::Link(NewLink { fixed, moving: Some(l.id) }));
        } else if dot.clicked() {
            self.choose_link(l.id);
            let folded = self.docs.get(&l.point.doc).is_some_and(|d| d.is_folded(&l.point));
            if away || folded {
                self.jump_to(&around(&l.point));
            }
        }
        hover_end(dot, &format!("{place}\nClick to go there, or drag to move this end"));
    }

    pub fn choose_link(&mut self, id: Id) {
        self.finish_note();
        self.selection = None;
        self.workspace.clear_selection();
        self.workspace.link = Some(id);
    }

    /// What can be done with the selected link, of either kind.
    fn link_bar(&mut self, ctx: &egui::Context) {
        let Some(id) = self.workspace.link.filter(|_| self.drag.is_none()) else { return };
        let pane = self.workspace.pane();
        let p = &self.project;
        let curve = if let Some(l) = p.page_links.iter().find(|l| l.id == id) {
            // Without a line to be beside, it goes beside the dot on the card.
            let dot = || {
                let r = self.workspace.card_rect(pane, p.card(l.card)?);
                Some([r.min + vec2(l.spot.0, l.spot.1) * self.workspace.zoom(); 4])
            };
            self.shown(l).map(|s| s.curve()).or_else(dot)
        } else {
            let l = p.links.iter().find(|l| l.id == id);
            l.and_then(|l| self.link_ends(pane, l.from, l.to))
        };
        let Some(curve) = curve else { return };
        // It appears where the link was clicked, and stays at that part of it.
        let pointer = ctx.input(|i| i.pointer.interact_pos());
        let t = *self.workspace.trashcan.get_or_insert_with(|| {
            let steps = (1..20).map(|i| i as f32 / 20.0);
            let far = |t: &f32| pointer.map_or(0.0, |p| along(&curve, *t).distance(p));
            steps.min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(0.5)
        });
        let at = along(&curve, t) + vec2(10.0, 10.0);
        let at = pos2(at.x, at.y.min(pane.bottom() - 90.0).max(pane.top()));
        egui::Area::new(egui::Id::unique("link-bar"))
            .order(egui::Order::Middle)
            .fixed_pos(at)
            .constrain_to(ctx.content_rect())
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    if trashcan(ui).on_hover_text("Remove this link (Delete)").clicked() {
                        self.edit(|p| p.remove_link(id));
                        self.workspace.link = None;
                    }
                });
            });
    }
}

/// A button with a picture of a trashcan.
fn trashcan(ui: &mut egui::Ui) -> egui::Response {
    let (r, b) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    let (p, c) = (ui.painter(), r.center());
    if b.hovered() {
        p.rect_filled(r, 4.0, theme::chosen());
    }
    let line = Stroke::new(1.7, theme::ink());
    let at = |x: f32, y: f32| c + vec2(x, y);
    p.line_segment([at(-8.0, -6.0), at(8.0, -6.0)], line);
    let handle = vec![at(-3.0, -6.0), at(-3.0, -9.0), at(3.0, -9.0), at(3.0, -6.0)];
    p.add(Shape::line(handle, line));
    let can = vec![at(-6.0, -6.0), at(-5.0, 9.0), at(5.0, 9.0), at(6.0, -6.0)];
    p.add(Shape::line(can, line));
    for x in [-2.0, 2.0] {
        p.line_segment([at(x, -2.5), at(x, 5.5)], Stroke::new(1.4, theme::ink()));
    }
    b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Remove link"));
    b.on_hover_cursor(CursorIcon::PointingHand)
}

fn end_sense() -> Sense {
    Sense::click_and_drag()
}

fn hover_end(r: egui::Response, hint: &str) {
    r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_place_is_found_in_any_rectangle() {
        let r = Rect::from_min_max(pos2(0.0, 0.0), pos2(10.0, 4.0));
        assert_eq!(nearest_in(r, pos2(20.0, 2.0)), pos2(10.0, 2.0));
        // Turned inside out by shrinking, or not drawn yet.
        assert_eq!(nearest_in(r.shrink(3.0), pos2(20.0, 9.0)), pos2(7.0, 2.0));
        nearest_in(Rect::NOTHING, pos2(1.0, 1.0));
    }
}
