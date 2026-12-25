use crate::model::Project;

const LIMIT: usize = 200;

/// Undo by keeping earlier copies of the project. Projects hold text and
/// coordinates, and copies share their pictures, so the copies are small.
#[derive(Default)]
pub struct History {
    undo: Vec<Project>,
    redo: Vec<Project>,
}

impl History {
    /// Call with the state *before* a change.
    pub fn record(&mut self, before: Project) {
        if self.undo.len() == LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(before);
        self.redo.clear();
    }
    pub fn undo(&mut self, now: &mut Project) -> bool {
        let Some(mut p) = self.undo.pop() else { return false };
        p.keep_ids_of(now);
        p.show_change_from(now);
        self.redo.push(std::mem::replace(now, p));
        true
    }
    pub fn redo(&mut self, now: &mut Project) -> bool {
        let Some(mut p) = self.redo.pop() else { return false };
        p.keep_ids_of(now);
        p.show_change_from(now);
        self.undo.push(std::mem::replace(now, p));
        true
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::CardKind;

    #[test]
    fn undo_then_redo() {
        let (mut h, mut p) = (History::default(), Project::default());
        h.record(p.clone());
        p.add_card(CardKind::Note, 0.0, 0.0, 10.0);
        let after = p.clone();
        assert!(h.undo(&mut p) && p.cards.is_empty());
        assert!(h.redo(&mut p) && p == after);
        assert!(!h.redo(&mut p));
    }

    #[test]
    fn undo_shows_the_workspace_that_changes() {
        let (mut h, mut p) = (History::default(), Project::default());
        h.record(p.clone());
        let second = p.add_workspace();
        p.current = 0;
        h.record(p.clone());
        p.add_card(CardKind::Note, 0.0, 0.0, 10.0);
        p.current = second;
        h.undo(&mut p);
        assert_eq!(p.current, 0);
        p.current = second;
        h.redo(&mut p);
        assert!(p.current == 0 && p.cards.len() == 1);
        // A change that is in no workspace leaves the view alone.
        p.current = second;
        h.record(p.clone());
        p.add_document("a.pdf".into());
        p.current = 0;
        h.undo(&mut p);
        assert_eq!(p.current, 0);
        // Removed workspaces come back into view.
        h.record(p.clone());
        p.remove_workspace(second);
        h.undo(&mut p);
        assert_eq!(p.current, second);
    }
}
