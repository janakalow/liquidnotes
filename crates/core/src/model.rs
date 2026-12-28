use crate::format::Format;
use crate::geom::Rect;
use crate::library::Content;
use crate::picture::Picture;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub type Id = u64;

/// Vertical space between pages, in points.
pub const PAGE_GAP: f32 = 14.0;
/// How close a dropped card must be to another to join it.
pub const SNAP: f32 = 16.0;
/// Space left between cards that snapped together.
pub const CARD_GAP: f32 = 6.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub id: Id,
    /// Where the file was when it was added. It may have gone since.
    pub path: PathBuf,
    pub title: String,
    /// The file as it is kept in the project. Unknown if it was never found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Content>,
}

/// Somewhere in a document: rectangles on one or more pages, in points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    pub doc: Id,
    pub parts: Vec<PagePart>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PagePart {
    pub page: usize,
    pub rects: Vec<Rect>,
}

impl PagePart {
    pub fn bounds(&self) -> Rect {
        let mut it = self.rects.iter();
        let first = it.next().copied().unwrap_or_default();
        it.fold(first, |a, r| a.union(r))
    }
}

impl Anchor {
    pub fn first_page(&self) -> usize {
        self.parts.first().map_or(0, |p| p.page)
    }
    pub fn contains(&self, page: usize, x: f32, y: f32) -> bool {
        self.parts.iter().any(|p| p.page == page && p.rects.iter().any(|r| r.contains(x, y)))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Color {
    #[default]
    Yellow,
    Green,
    Blue,
    Pink,
}

impl Color {
    pub const ALL: [Color; 4] = [Color::Yellow, Color::Green, Color::Blue, Color::Pink];
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Highlight {
    pub id: Id,
    pub anchor: Anchor,
    pub color: Color,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CardKind {
    /// The user's own words only.
    Note,
    /// A passage copied from a document.
    Quote { text: String, source: Anchor },
    /// A picture of an area of a page.
    Area { source: Anchor },
    /// A picture the user added. It has no source in a document.
    Picture(Picture),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub id: Id,
    pub kind: CardKind,
    /// The user's own words, shown on their own or under the excerpt.
    pub note: String,
    #[serde(default, skip_serializing_if = "Format::is_plain")]
    pub note_format: Format,
    /// How the text of a quote is shown. The quoted words never change.
    #[serde(default, skip_serializing_if = "Format::is_plain")]
    pub quote_format: Format,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    /// Measured by the interface once the text has been laid out.
    pub h: f32,
    #[serde(default)]
    pub group: Option<Id>,
    #[serde(default, skip_serializing_if = "is_first")]
    pub workspace: Id,
}

/// The first workspace has id 0, which no `new_id` gives. It is left out of
/// files, so projects with one workspace look as they did before there could
/// be more.
fn is_first(id: &Id) -> bool {
    *id == 0
}

/// A canvas with cards of its own. Documents belong to the whole project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: Id,
    pub name: String,
}

fn first_workspace() -> Vec<Workspace> {
    vec![Workspace { id: 0, name: "Workspace 1".into() }]
}

fn is_usual(w: &Vec<Workspace>) -> bool {
    *w == first_workspace()
}

impl Card {
    pub fn rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.x + self.w, self.y + self.h)
    }
    /// Whether this holds only the user's own words.
    pub fn is_note(&self) -> bool {
        matches!(self.kind, CardKind::Note)
    }
    /// The quoted text, if this is a quote.
    pub fn quote(&self) -> Option<&str> {
        match &self.kind {
            CardKind::Quote { text, .. } => Some(text),
            _ => None,
        }
    }
    pub fn source(&self) -> Option<&Anchor> {
        match &self.kind {
            CardKind::Note | CardKind::Picture(_) => None,
            CardKind::Quote { source, .. } | CardKind::Area { source } => Some(source),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub id: Id,
    pub from: Id,
    pub to: Id,
}

/// A line from a spot on a card to a point on a page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageLink {
    pub id: Id,
    pub card: Id,
    /// From the card's top left, at normal size.
    pub spot: (f32, f32),
    pub point: PagePoint,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PagePoint {
    pub doc: Id,
    pub page: usize,
    pub x: f32,
    pub y: f32,
}

/// A stretch of a document folded away by hand, in document y.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fold {
    pub doc: Id,
    pub start: f32,
    pub end: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    #[serde(default)]
    next_id: Id,
    pub documents: Vec<Document>,
    pub highlights: Vec<Highlight>,
    pub cards: Vec<Card>,
    pub links: Vec<Link>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub page_links: Vec<PageLink>,
    pub folds: Vec<Fold>,
    /// Never empty.
    #[serde(default = "first_workspace", skip_serializing_if = "is_usual")]
    pub workspaces: Vec<Workspace>,
    /// The workspace on show, which new cards go to.
    #[serde(default, skip_serializing_if = "is_first")]
    pub current: Id,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            next_id: 0,
            documents: vec![],
            highlights: vec![],
            cards: vec![],
            links: vec![],
            page_links: vec![],
            folds: vec![],
            workspaces: first_workspace(),
            current: 0,
        }
    }
}

impl Project {
    // ---- Workspaces ----

    /// Whether there is only the workspace that every project starts with.
    pub fn has_usual_workspaces(&self) -> bool {
        is_usual(&self.workspaces)
    }

    pub fn workspace(&self, id: Id) -> Option<&Workspace> {
        self.workspaces.iter().find(|w| w.id == id)
    }

    /// The cards of one workspace, from the back to the front.
    pub fn cards_in(&self, workspace: Id) -> impl DoubleEndedIterator<Item = &Card> {
        self.cards.iter().filter(move |c| c.workspace == workspace)
    }

    /// The cards of the workspace on show.
    pub fn here(&self) -> impl DoubleEndedIterator<Item = &Card> {
        self.cards_in(self.current)
    }

    /// A card, if it is in the workspace on show.
    pub fn card_here(&self, id: Id) -> Option<&Card> {
        self.card(id).filter(|c| c.workspace == self.current)
    }

    /// Add an empty workspace with a free name, and show it.
    pub fn add_workspace(&mut self) -> Id {
        let id = self.new_id();
        let mut n = self.workspaces.len() + 1;
        while self.workspaces.iter().any(|w| w.name == format!("Workspace {n}")) {
            n += 1;
        }
        self.workspaces.push(Workspace { id, name: format!("Workspace {n}") });
        self.current = id;
        id
    }

    /// Remove a workspace with its cards and their links. The last one stays.
    pub fn remove_workspace(&mut self, id: Id) {
        let Some(at) = self.workspaces.iter().position(|w| w.id == id) else { return };
        if self.workspaces.len() == 1 {
            return;
        }
        let cards: Vec<Id> = self.cards_in(id).map(|c| c.id).collect();
        for c in cards {
            self.remove_card(c);
        }
        self.workspaces.remove(at);
        if self.current == id {
            self.current = self.workspaces[at.min(self.workspaces.len() - 1)].id;
        }
    }

    /// Move cards to another workspace, below what is there. They keep their
    /// places among themselves, their links, and the groups that move whole.
    pub fn move_cards(&mut self, ids: &[Id], to: Id) {
        if self.workspace(to).is_none() {
            return;
        }
        let moving = |c: &Card| ids.contains(&c.id) && c.workspace != to;
        let bounds = |cards: Vec<Rect>| cards.into_iter().reduce(|a, b| a.union(&b));
        let there = bounds(self.cards_in(to).map(Card::rect).collect());
        let mine = bounds(self.cards.iter().filter(|c| moving(c)).map(Card::rect).collect());
        let Some(mine) = mine else { return };
        let (dx, dy) = there.map_or((0.0, 0.0), |t| (t.x0 - mine.x0, t.y1 + 40.0 - mine.y0));
        // What stays behind may still be a group, so the moved part is another.
        let mut groups: Vec<(Id, Id)> = Vec::new();
        for i in 0..self.cards.len() {
            if !moving(&self.cards[i]) {
                continue;
            }
            let group = self.cards[i].group.map(|g| {
                groups.iter().find(|x| x.0 == g).map(|x| x.1).unwrap_or_else(|| {
                    let new = self.new_id();
                    groups.push((g, new));
                    new
                })
            });
            let c = &mut self.cards[i];
            (c.x, c.y, c.workspace, c.group) = (c.x + dx, c.y + dy, to, group);
        }
        self.dissolve_single_groups();
    }

    /// Stay where the user is after going from `old` to this project, unless
    /// what changed is in another workspace.
    pub(crate) fn show_change_from(&mut self, old: &Project) {
        let new = self.workspaces.iter().find(|w| old.workspace(w.id).is_none());
        let differs = |id: Id| {
            let links = |p: &Project| -> Vec<Id> {
                let from = |c: Id| p.card(c).is_some_and(|c| c.workspace == id);
                let cards = p.links.iter().filter(|l| from(l.from)).map(|l| l.id);
                cards.chain(p.page_links.iter().filter(|l| from(l.card)).map(|l| l.id)).collect()
            };
            !self.cards_in(id).eq(old.cards_in(id)) || links(self) != links(old)
        };
        let stay = self.workspace(old.current).map(|w| w.id);
        self.current = if let Some(w) = new {
            w.id
        } else if let Some(s) = stay.filter(|s| differs(*s)) {
            s
        } else if let Some(w) = self.workspaces.iter().find(|w| differs(w.id)) {
            w.id
        } else {
            stay.unwrap_or(self.current)
        };
    }

    // ---- Everything else ----

    pub fn new_id(&mut self) -> Id {
        self.next_id += 1;
        self.next_id
    }

    /// Put right anything that the rest of the app could not work with. A
    /// project that is sound is not changed.
    pub fn repair(&mut self) {
        let sound = |r: &Rect| [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite());
        let docs: Vec<Id> = self.documents.iter().map(|d| d.id).collect();
        let anchor = |a: &Anchor| {
            docs.contains(&a.doc)
                && !a.parts.is_empty()
                && a.parts.iter().all(|p| !p.rects.is_empty() && p.rects.iter().all(sound))
        };
        self.highlights.retain(|h| anchor(&h.anchor));
        let mut places: Vec<Id> = Vec::new();
        self.workspaces.retain(|w| {
            let new = !places.contains(&w.id);
            places.push(w.id);
            new
        });
        if self.workspaces.is_empty() {
            self.workspaces = first_workspace();
        }
        let places: Vec<Id> = self.workspaces.iter().map(|w| w.id).collect();
        if !places.contains(&self.current) {
            self.current = places[0];
        }
        for c in &mut self.cards {
            if !places.contains(&c.workspace) {
                c.workspace = places[0];
            }
            for (v, usual) in
                [(&mut c.x, 0.0), (&mut c.y, 0.0), (&mut c.w, 280.0), (&mut c.h, 60.0)]
            {
                if !v.is_finite() {
                    *v = usual;
                }
            }
            // The words are worth keeping even if where they came from is lost.
            if c.source().is_some_and(|s| !anchor(s)) {
                let quote = c.quote().unwrap_or("").to_string();
                if !quote.is_empty() {
                    let gap = if c.note.is_empty() { "" } else { "\n\n" };
                    c.note = quote + gap + &c.note;
                    c.note_format = Format::default();
                    c.quote_format = Format::default();
                }
                c.kind = CardKind::Note;
            }
        }
        let cards: Vec<Id> = self.cards.iter().map(|c| c.id).collect();
        self.links.retain(|l| cards.contains(&l.from) && cards.contains(&l.to));
        self.page_links.retain(|l| {
            let p = &l.point;
            let numbers = [l.spot.0, l.spot.1, p.x, p.y];
            cards.contains(&l.card)
                && docs.contains(&p.doc)
                && numbers.iter().all(|v| v.is_finite())
        });
        self.folds.retain(|f| docs.contains(&f.doc) && f.start.is_finite() && f.end.is_finite());
        let ids = docs.iter().chain(&cards).copied();
        let ids = ids.chain(places);
        let ids = ids.chain(self.highlights.iter().map(|h| h.id));
        let ids = ids.chain(self.links.iter().map(|l| l.id));
        let ids = ids.chain(self.page_links.iter().map(|l| l.id));
        let ids = ids.chain(self.cards.iter().filter_map(|c| c.group));
        self.next_id = ids.fold(self.next_id, Id::max);
    }

    /// Never hand out an id again that `other` has already used.
    pub(crate) fn keep_ids_of(&mut self, other: &Project) {
        self.next_id = self.next_id.max(other.next_id);
    }

    pub fn add_document(&mut self, path: PathBuf) -> Id {
        self.add_pdf(path, None)
    }

    /// Add a document, unless it is there already. A file that has changed
    /// since it was added is another document.
    pub fn add_pdf(&mut self, path: PathBuf, content: Option<Content>) -> Id {
        let same = |d: &&Document| match (d.content, content) {
            (Some(a), Some(b)) => a == b,
            _ => d.path == path,
        };
        if let Some(d) = self.documents.iter().find(same) {
            return d.id;
        }
        let id = self.new_id();
        let title = path
            .file_stem()
            .map_or_else(|| "Untitled".into(), |s| s.to_string_lossy().into_owned());
        self.documents.push(Document { id, path, title, content });
        id
    }

    /// Remove a document with its highlights, folds and excerpts.
    pub fn remove_document(&mut self, doc: Id) {
        self.documents.retain(|d| d.id != doc);
        self.highlights.retain(|h| h.anchor.doc != doc);
        self.folds.retain(|f| f.doc != doc);
        self.page_links.retain(|l| l.point.doc != doc);
        let cards: Vec<Id> = self
            .cards
            .iter()
            .filter(|c| c.source().is_some_and(|s| s.doc == doc))
            .map(|c| c.id)
            .collect();
        for c in cards {
            self.remove_card(c);
        }
    }

    pub fn document(&self, id: Id) -> Option<&Document> {
        self.documents.iter().find(|d| d.id == id)
    }

    /// Counts documents in the order they were added. Unlike a place in the
    /// list, this stays the same when the list is put in another order.
    pub fn document_number(&self, id: Id) -> usize {
        self.documents.iter().filter(|d| d.id < id).count()
    }

    /// Move a document to a gap in the list; gap 0 is above the first.
    pub fn move_document(&mut self, id: Id, mut gap: usize) {
        let Some(from) = self.documents.iter().position(|d| d.id == id) else { return };
        if from < gap {
            gap -= 1;
        }
        let d = self.documents.remove(from);
        self.documents.insert(gap.min(self.documents.len()), d);
    }

    pub fn add_highlight(&mut self, anchor: Anchor, color: Color, text: String) -> Id {
        let id = self.new_id();
        self.highlights.push(Highlight { id, anchor, color, text });
        id
    }

    pub fn add_card(&mut self, kind: CardKind, x: f32, y: f32, w: f32) -> Id {
        let id = self.new_id();
        self.cards.push(Card {
            id,
            kind,
            note: String::new(),
            note_format: Format::default(),
            quote_format: Format::default(),
            x,
            y,
            w,
            h: 60.0,
            group: None,
            workspace: self.current,
        });
        id
    }

    pub fn card(&self, id: Id) -> Option<&Card> {
        self.cards.iter().find(|c| c.id == id)
    }

    pub fn card_mut(&mut self, id: Id) -> Option<&mut Card> {
        self.cards.iter_mut().find(|c| c.id == id)
    }

    pub fn remove_card(&mut self, id: Id) {
        self.cards.retain(|c| c.id != id);
        self.links.retain(|l| l.from != id && l.to != id);
        self.page_links.retain(|l| l.card != id);
        self.dissolve_single_groups();
    }

    /// Record a card's measured height. If it grew or shrank, the cards under
    /// it in the same group move with its bottom edge.
    pub fn set_card_height(&mut self, id: Id, h: f32) {
        let Some(c) = self.card_mut(id) else { return };
        let (old, change) = (c.rect(), h - c.h);
        c.h = h;
        let Some(group) = c.group else { return };
        for o in &mut self.cards {
            let r = o.rect();
            let below = r.y0 >= old.y1 - 1.0 && r.x0 < old.x1 && old.x0 < r.x1;
            if o.id != id && o.group == Some(group) && below {
                o.y += change;
            }
        }
    }

    /// Link two cards, unless they already are or are the same card.
    pub fn link(&mut self, a: Id, b: Id) -> Option<Id> {
        let exists =
            self.links.iter().any(|l| (l.from == a && l.to == b) || (l.from == b && l.to == a));
        if a == b || exists {
            return None;
        }
        let id = self.new_id();
        self.links.push(Link { id, from: a, to: b });
        Some(id)
    }

    pub fn link_to_page(&mut self, card: Id, spot: (f32, f32), point: PagePoint) -> Id {
        let id = self.new_id();
        self.page_links.push(PageLink { id, card, spot, point });
        id
    }

    /// Remove a link of either kind.
    pub fn remove_link(&mut self, id: Id) {
        self.links.retain(|l| l.id != id);
        self.page_links.retain(|l| l.id != id);
    }

    /// Settle a card the user has just let go of. Near another card it snaps
    /// alongside and joins its group; otherwise it leaves any group it was in.
    pub fn drop_card(&mut self, id: Id) {
        let Some(me) = self.card(id).cloned() else { return };
        let near = me.rect().expand(SNAP);
        let target = self
            .cards_in(me.workspace)
            .filter(|c| c.id != id && c.rect().overlaps(&near))
            .min_by(|a, b| centre_gap(&me, a).total_cmp(&centre_gap(&me, b)))
            .cloned();
        let Some(t) = target else {
            if let Some(c) = self.card_mut(id) {
                c.group = None;
            }
            self.dissolve_single_groups();
            return;
        };

        // The nearest of the four sides of the target.
        let slots = [
            (t.x, t.y + t.h + CARD_GAP),
            (t.x, t.y - me.h - CARD_GAP),
            (t.x + t.w + CARD_GAP, t.y),
            (t.x - me.w - CARD_GAP, t.y),
        ];
        let free = |x: f32, y: f32| {
            let r = Rect::new(x, y, x + me.w, y + me.h);
            !self.cards_in(me.workspace).any(|c| c.id != id && c.rect().overlaps(&r))
        };
        let place = slots
            .into_iter()
            .filter(|s| free(s.0, s.1))
            .min_by(|a, b| {
                let d = |s: &(f32, f32)| (s.0 - me.x).hypot(s.1 - me.y);
                d(a).total_cmp(&d(b))
            })
            .unwrap_or_else(|| {
                // Every side is taken: go below everything in that column.
                let mut y = t.y + t.h + CARD_GAP;
                while !free(t.x, y) {
                    y += 10.0;
                }
                (t.x, y)
            });

        let group = t.group.unwrap_or_else(|| self.new_id());
        if let Some(c) = self.card_mut(t.id) {
            c.group = Some(group);
        }
        if let Some(c) = self.card_mut(id) {
            (c.x, c.y) = place;
            c.group = Some(group);
        }
        self.dissolve_single_groups();
    }

    fn dissolve_single_groups(&mut self) {
        let groups: Vec<Id> = self.cards.iter().filter_map(|c| c.group).collect();
        for c in &mut self.cards {
            if c.group.is_some_and(|g| groups.iter().filter(|x| **x == g).count() < 2) {
                c.group = None;
            }
        }
    }
}

fn centre_gap(a: &Card, b: &Card) -> f32 {
    let (ra, rb) = (a.rect(), b.rect());
    rb.distance((ra.x0 + ra.x1) / 2.0, (ra.y0 + ra.y1) / 2.0)
}

/// Where each page starts in document y, and the total height.
pub fn page_offsets(heights: impl IntoIterator<Item = f32>) -> (Vec<f32>, f32) {
    let mut y = 0.0;
    let mut out = Vec::new();
    for h in heights {
        out.push(y);
        y += h + PAGE_GAP;
    }
    (out, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(p: &mut Project, x: f32, y: f32) -> Id {
        p.add_card(CardKind::Note, x, y, 200.0)
    }

    #[test]
    fn cards_snap_together_and_come_apart() {
        let mut p = Project::default();
        let a = note(&mut p, 0.0, 0.0);
        let b = note(&mut p, 5.0, 70.0);
        p.drop_card(b);
        let (ca, cb) = (p.card(a).unwrap(), p.card(b).unwrap());
        assert!(ca.group.is_some() && ca.group == cb.group);
        assert_eq!((cb.x, cb.y), (0.0, 60.0 + CARD_GAP));

        p.card_mut(b).unwrap().y = 500.0;
        p.drop_card(b);
        assert!(p.cards.iter().all(|c| c.group.is_none()));
    }

    #[test]
    fn a_growing_card_pushes_its_group_down() {
        let mut p = Project::default();
        let a = note(&mut p, 0.0, 0.0);
        let b = note(&mut p, 0.0, 70.0);
        p.drop_card(b);
        let y = p.card(b).unwrap().y;
        p.set_card_height(a, 100.0);
        assert_eq!(p.card(b).unwrap().y, y + 40.0);
    }

    #[test]
    fn a_dropped_card_never_covers_another() {
        let mut p = Project::default();
        for i in 0..12 {
            let c = note(&mut p, (i % 3) as f32 * 20.0, (i % 4) as f32 * 15.0);
            p.drop_card(c);
        }
        for a in &p.cards {
            for b in &p.cards {
                assert!(a.id == b.id || !a.rect().overlaps(&b.rect()));
            }
        }
    }

    #[test]
    fn removing_a_card_removes_its_links() {
        let mut p = Project::default();
        let (a, b) = (note(&mut p, 0.0, 0.0), note(&mut p, 900.0, 0.0));
        assert!(p.link(a, b).is_some());
        assert!(p.link(b, a).is_none() && p.link(a, a).is_none());
        p.remove_card(a);
        assert!(p.links.is_empty());
    }

    #[test]
    fn workspaces_keep_their_cards_apart() {
        let mut p = Project::default();
        let (a, b) = (note(&mut p, 0.0, 0.0), note(&mut p, 0.0, 200.0));
        let second = p.add_workspace();
        assert_eq!(p.workspaces[1].name, "Workspace 2");
        let c = note(&mut p, 5.0, 5.0);
        p.drop_card(c);
        assert!(p.card(c).unwrap().group.is_none(), "the card under it is elsewhere");
        p.link(a, c);

        // Three cards in a group, of which two leave.
        let d = note(&mut p, 0.0, 400.0);
        p.move_cards(&[d], 0);
        for i in [a, b, d] {
            p.card_mut(i).unwrap().group = Some(77);
        }
        p.move_cards(&[a, b], second);
        assert_eq!(p.card(d).unwrap().group, None);
        let (ca, cb) = (p.card(a).unwrap(), p.card(b).unwrap());
        assert!(ca.group.is_some() && ca.group == cb.group && ca.group != Some(77));
        assert_eq!(cb.y - ca.y, 200.0);
        assert!(p.cards_in(second).all(|x| x.id == c || x.y > p.card(c).unwrap().rect().y1));

        p.remove_workspace(second);
        assert_eq!((p.current, p.cards.len(), p.links.len()), (0, 1, 0));
        p.remove_workspace(0);
        assert_eq!(p.workspaces.len(), 1);
    }

    #[test]
    fn repair_never_loses_a_card_whose_workspace_is_gone() {
        let mut p = Project::default();
        let a = note(&mut p, 0.0, 0.0);
        p.add_workspace();
        let sound = p.clone();
        p.repair();
        assert_eq!(p, sound);
        p.card_mut(a).unwrap().workspace = 50;
        p.current = 51;
        p.workspaces.push(p.workspaces[1].clone());
        p.repair();
        assert!(p.card_here(a).is_some() && p.workspaces.len() == 2);
        p.workspaces.clear();
        p.repair();
        assert!(p.card_here(a).is_some() && p.workspaces.len() == 1);
    }

    #[test]
    fn page_links_go_with_their_card_or_document() {
        let mut p = Project::default();
        let d = p.add_document("a.pdf".into());
        let (a, b) = (note(&mut p, 0.0, 0.0), note(&mut p, 900.0, 0.0));
        let point = PagePoint { doc: d, page: 1, x: 5.0, y: 6.0 };
        p.link_to_page(a, (1.0, 2.0), point);
        let kept = p.link_to_page(b, (1.0, 2.0), point);
        let gone = p.link_to_page(b, (3.0, 2.0), point);
        p.remove_card(a);
        p.remove_link(gone);
        assert_eq!(p.page_links.iter().map(|l| l.id).collect::<Vec<_>>(), [kept]);
        p.remove_document(d);
        assert!(p.page_links.is_empty() && p.card(b).is_some());
    }

    #[test]
    fn repair_keeps_sound_projects_and_saves_words_from_unsound_ones() {
        let mut p = Project::default();
        let d = p.add_document("a.pdf".into());
        let rects = vec![Rect::new(1.0, 2.0, 3.0, 4.0)];
        let source = Anchor { doc: d, parts: vec![PagePart { page: 0, rects }] };
        let q = p.add_card(CardKind::Quote { text: "Words".into(), source }, 0.0, 0.0, 200.0);
        let n = note(&mut p, 900.0, 0.0);
        p.link(q, n);
        p.link_to_page(n, (1.0, 2.0), PagePoint { doc: d, page: 0, x: 1.0, y: 2.0 });
        let sound = p.clone();
        p.repair();
        assert_eq!(p, sound);

        if let CardKind::Quote { source, .. } = &mut p.card_mut(q).unwrap().kind {
            source.parts.clear();
        }
        p.links.push(Link { id: 70, from: q, to: 99 });
        p.page_links[0].point.doc = 98;
        p.repair();
        assert_eq!(p.card(q).unwrap().note, "Words");
        assert!(p.card(q).unwrap().is_note());
        assert!(p.links.len() == 1 && p.page_links.is_empty());
        assert!(p.new_id() > q);
    }

    #[test]
    fn documents_move_between_gaps_and_keep_their_number() {
        let mut p = Project::default();
        let [a, b, c] = ["a", "b", "c"].map(|n| p.add_document(n.into()));
        let order = |p: &Project| p.documents.iter().map(|d| d.id).collect::<Vec<_>>();
        p.move_document(a, 3);
        assert_eq!(order(&p), [b, c, a]);
        p.move_document(a, 0);
        assert_eq!(order(&p), [a, b, c]);
        p.move_document(b, 1);
        p.move_document(b, 2);
        assert_eq!(order(&p), [a, b, c]);
        p.move_document(c, 1);
        assert_eq!(order(&p), [a, c, b]);
        assert_eq!([a, b, c].map(|d| p.document_number(d)), [0, 1, 2]);
    }

    #[test]
    fn removing_a_document_takes_its_excerpts() {
        let mut p = Project::default();
        let d = p.add_document("a.pdf".into());
        assert_eq!(p.add_document("a.pdf".into()), d);
        let anchor = Anchor { doc: d, parts: vec![] };
        p.add_highlight(anchor.clone(), Color::Blue, "x".into());
        p.add_card(CardKind::Area { source: anchor }, 0.0, 0.0, 10.0);
        let n = note(&mut p, 0.0, 0.0);
        p.remove_document(d);
        assert_eq!(p.cards.iter().map(|c| c.id).collect::<Vec<_>>(), vec![n]);
        assert!(p.highlights.is_empty() && p.documents.is_empty());
    }
}
