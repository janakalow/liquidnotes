use crate::geom::Rect;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextChar {
    pub c: char,
    pub rect: Rect,
}

/// The characters of one page, in reading order.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PageText {
    pub chars: Vec<TextChar>,
}

/// A caret position: before character `index` of `page`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextPos {
    pub page: usize,
    pub index: usize,
}

impl PageText {
    /// Caret nearest a point. Rows are weighted so that a point level with a
    /// line picks that line even when another line's text is closer sideways.
    pub fn caret_at(&self, x: f32, y: f32) -> usize {
        let mut best = (f32::MAX, 0);
        for (i, ch) in self.chars.iter().enumerate() {
            if ch.rect.is_empty() {
                continue;
            }
            let dy = (ch.rect.y0 - y).max(y - ch.rect.y1).max(0.0);
            let dx = (ch.rect.x0 - x).max(x - ch.rect.x1).max(0.0);
            let score = dy * 20.0 + dx;
            if score < best.0 {
                let after = x > (ch.rect.x0 + ch.rect.x1) / 2.0;
                best = (score, i + after as usize);
            }
        }
        best.1
    }

    /// Whether a point is on (or within `slack` of) some character.
    pub fn hit(&self, x: f32, y: f32, slack: f32) -> bool {
        self.chars.iter().any(|c| !c.rect.is_empty() && c.rect.distance(x, y) <= slack)
    }

    pub fn word_at(&self, index: usize) -> (usize, usize) {
        let is_word = |i: usize| {
            self.chars
                .get(i)
                .is_some_and(|c| c.c.is_alphanumeric() || matches!(c.c, '_' | '\'' | '\u{2019}'))
        };
        let i = if is_word(index) { index } else { index.saturating_sub(1) };
        if !is_word(i) {
            return (index, index);
        }
        let (mut a, mut b) = (i, i + 1);
        while a > 0 && is_word(a - 1) {
            a -= 1;
        }
        while is_word(b) {
            b += 1;
        }
        (a, b)
    }

    /// One rectangle per line covered by the range.
    pub fn rects(&self, start: usize, end: usize) -> Vec<Rect> {
        let mut out: Vec<Rect> = Vec::new();
        let end = end.min(self.chars.len());
        for ch in &self.chars[start.min(end)..end] {
            if ch.rect.is_empty() || matches!(ch.c, '\r' | '\n') {
                continue;
            }
            if let Some(last) = out.last_mut() {
                let overlap = last.y1.min(ch.rect.y1) - last.y0.max(ch.rect.y0);
                let same_line = overlap > 0.5 * last.height().min(ch.rect.height());
                let gap = ch.rect.x0 - last.x1;
                if same_line && gap > -ch.rect.width() && gap < 4.0 * last.height() {
                    *last = last.union(&ch.rect);
                    continue;
                }
            }
            out.push(ch.rect);
        }
        out
    }

    /// The range as flowing text: line breaks become spaces, and words split
    /// by a hyphen at a line end are joined again.
    pub fn quote(&self, start: usize, end: usize) -> String {
        let end = end.min(self.chars.len());
        reflow(self.chars[start.min(end)..end].iter().map(|c| c.c))
    }
}

pub fn reflow(chars: impl Iterator<Item = char>) -> String {
    let mut out = String::new();
    // PDFium reports a hyphen that breaks a word across lines as U+0002.
    let mut chars = chars.filter(|c| *c != '\r' && *c != '\0').peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{2}' | '\u{ad}' => while chars.next_if(|n| n.is_whitespace()).is_some() {},
            c if c.is_whitespace() => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c => out.push(c),
        }
    }
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
pub(crate) fn page(lines: &[&str]) -> PageText {
    let mut chars = Vec::new();
    for (row, line) in lines.iter().enumerate() {
        for (col, c) in line.chars().enumerate() {
            let (x, y) = (col as f32 * 10.0, row as f32 * 20.0);
            chars.push(TextChar { c, rect: Rect::new(x, y, x + 10.0, y + 14.0) });
        }
        if row + 1 < lines.len() {
            for c in ['\r', '\n'] {
                chars.push(TextChar { c, rect: Rect::default() });
            }
        }
    }
    PageText { chars }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caret_follows_the_line_under_the_pointer() {
        let p = page(&["a long first line", "short"]);
        // Far right of the second line: end of "short", not the longer line above.
        let i = p.caret_at(160.0, 27.0);
        assert_eq!(p.quote(0, i), "a long first line short");
    }

    #[test]
    fn one_rect_per_line() {
        let p = page(&["one two", "three"]);
        let r = p.rects(4, p.chars.len());
        assert_eq!(r, vec![Rect::new(40.0, 0.0, 70.0, 14.0), Rect::new(0.0, 20.0, 50.0, 34.0)]);
    }

    #[test]
    fn quotes_rejoin_split_words() {
        assert_eq!(reflow("  inter\u{2}\r\nesting\r\n  text \n".chars()), "interesting text");
        assert_eq!(reflow("well-\nknown".chars()), "well- known");
    }

    #[test]
    fn word_selection() {
        let p = page(&["don't stop"]);
        assert_eq!(p.word_at(2), (0, 5));
        assert_eq!(p.word_at(5), (0, 5));
        assert_eq!(p.word_at(10), (6, 10));
    }
}
