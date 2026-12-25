//! Folding: hiding stretches of a document so distant passages sit together.
//!
//! "Document y" runs down all pages laid out one after another. "View y" is the
//! same thing after hidden stretches have been replaced by a thin bar.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub doc_start: f32,
    pub doc_end: f32,
    pub view_start: f32,
    pub view_end: f32,
    pub hidden: bool,
}

#[derive(Clone, Debug, Default)]
pub struct FoldLayout {
    pub segments: Vec<Segment>,
    pub view_height: f32,
}

/// Sort and join ranges that overlap or touch.
pub fn merge(mut ranges: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    ranges.retain(|r| r.1 > r.0);
    ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f32, f32)> = Vec::new();
    for r in ranges {
        match out.last_mut() {
            Some(last) if r.0 <= last.1 => last.1 = last.1.max(r.1),
            _ => out.push(r),
        }
    }
    out
}

/// The hidden ranges that leave only `keep` visible, with `context` either side.
pub fn hide_all_but(total: f32, keep: &[(f32, f32)], context: f32) -> Vec<(f32, f32)> {
    let keep = merge(
        keep.iter().map(|r| ((r.0 - context).max(0.0), (r.1 + context).min(total))).collect(),
    );
    let mut hidden = Vec::new();
    let mut y = 0.0;
    for (a, b) in keep {
        if a > y {
            hidden.push((y, a));
        }
        y = b;
    }
    if y < total {
        hidden.push((y, total));
    }
    hidden
}

impl FoldLayout {
    /// `bar` is the height a fold takes in the view. Ranges no taller than the
    /// bar stay visible, since folding them would save nothing.
    pub fn new(total: f32, hidden: Vec<(f32, f32)>, bar: f32) -> Self {
        let clamped =
            hidden.into_iter().map(|(a, b)| (a.clamp(0.0, total), b.clamp(0.0, total))).collect();
        let mut segments = Vec::new();
        let (mut doc, mut view) = (0.0, 0.0);
        for (a, b) in merge(clamped) {
            if b - a <= bar {
                continue;
            }
            if a > doc {
                let h = a - doc;
                segments.push(Segment {
                    doc_start: doc,
                    doc_end: a,
                    view_start: view,
                    view_end: view + h,
                    hidden: false,
                });
                view += h;
            }
            segments.push(Segment {
                doc_start: a,
                doc_end: b,
                view_start: view,
                view_end: view + bar,
                hidden: true,
            });
            view += bar;
            doc = b;
        }
        if total > doc {
            segments.push(Segment {
                doc_start: doc,
                doc_end: total,
                view_start: view,
                view_end: view + total - doc,
                hidden: false,
            });
            view += total - doc;
        }
        Self { segments, view_height: view }
    }

    /// Positions inside a fold map to the fold bar.
    pub fn to_view(&self, doc_y: f32) -> f32 {
        for s in &self.segments {
            if doc_y <= s.doc_end {
                return if s.hidden {
                    let t = (doc_y - s.doc_start) / (s.doc_end - s.doc_start);
                    s.view_start + t.max(0.0) * (s.view_end - s.view_start)
                } else {
                    s.view_start + doc_y - s.doc_start
                };
            }
        }
        self.view_height
    }

    pub fn to_doc(&self, view_y: f32) -> f32 {
        for s in &self.segments {
            if view_y <= s.view_end {
                let t = (view_y - s.view_start) / (s.view_end - s.view_start).max(f32::EPSILON);
                return s.doc_start + t * (s.doc_end - s.doc_start);
            }
        }
        self.segments.last().map_or(0.0, |s| s.doc_end)
    }

    pub fn is_hidden(&self, doc_y: f32) -> bool {
        self.segments.iter().any(|s| s.hidden && doc_y > s.doc_start && doc_y < s.doc_end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_brings_distant_passages_together() {
        let l = FoldLayout::new(1000.0, vec![(100.0, 900.0)], 10.0);
        assert_eq!(l.view_height, 210.0);
        assert_eq!(l.to_view(50.0), 50.0);
        assert_eq!(l.to_view(900.0), 110.0);
        assert_eq!(l.to_view(950.0), 160.0);
        assert!(l.is_hidden(500.0) && !l.is_hidden(950.0));
    }

    #[test]
    fn view_and_document_positions_round_trip() {
        let l =
            FoldLayout::new(1000.0, vec![(100.0, 300.0), (250.0, 400.0), (700.0, 1000.0)], 10.0);
        for y in [0.0, 40.0, 100.0, 250.0, 400.0, 650.0, 700.0, 900.0, 1000.0] {
            assert!((l.to_doc(l.to_view(y)) - y).abs() < 0.1, "{y}");
        }
    }

    #[test]
    fn overlapping_folds_become_one() {
        let l = FoldLayout::new(500.0, vec![(200.0, 300.0), (100.0, 250.0)], 5.0);
        assert_eq!(l.segments.iter().filter(|s| s.hidden).count(), 1);
    }

    #[test]
    fn tiny_folds_are_ignored() {
        let l = FoldLayout::new(500.0, vec![(100.0, 104.0)], 10.0);
        assert_eq!(l.view_height, 500.0);
    }

    #[test]
    fn focus_keeps_only_hits_and_their_context() {
        let h = hide_all_but(1000.0, &[(100.0, 110.0), (130.0, 140.0), (800.0, 810.0)], 20.0);
        assert_eq!(h, vec![(0.0, 80.0), (160.0, 780.0), (830.0, 1000.0)]);
        assert_eq!(hide_all_but(100.0, &[(0.0, 100.0)], 5.0), vec![]);
    }
}
