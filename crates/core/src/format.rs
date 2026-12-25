//! Bold, italic, underline and size for stretches of a text.

use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Text size when nothing else has been chosen, in points at normal zoom.
pub const DEFAULT_SIZE: f32 = 14.0;
/// The sizes that "smaller" and "larger" step through.
pub const SIZES: [f32; 13] =
    [8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 32.0, 40.0, 48.0, 64.0];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub size: f32,
}

impl Default for Style {
    fn default() -> Self {
        Self { bold: false, italic: false, underline: false, size: DEFAULT_SIZE }
    }
}

impl Style {
    /// The next size up or down from this one.
    pub fn next_size(&self, larger: bool) -> f32 {
        if larger {
            SIZES.into_iter().find(|s| *s > self.size).unwrap_or(self.size)
        } else {
            SIZES.into_iter().rev().find(|s| *s < self.size).unwrap_or(self.size)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Run {
    /// In characters.
    len: usize,
    #[serde(flatten)]
    style: Style,
}

/// The styles of a text, kept beside it. Text past the last run is plain, so
/// an empty `Format` is plain text, as in projects saved before this existed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Format(Vec<Run>);

impl Format {
    pub fn is_plain(&self) -> bool {
        self.0.is_empty()
    }

    fn expand(&self, len: usize) -> Vec<Style> {
        let runs = self.0.iter().flat_map(|r| std::iter::repeat_n(r.style, r.len));
        runs.chain(std::iter::repeat(Style::default())).take(len).collect()
    }

    fn collect(styles: impl IntoIterator<Item = Style>) -> Self {
        let mut runs: Vec<Run> = Vec::new();
        for style in styles {
            match runs.last_mut() {
                Some(r) if r.style == style => r.len += 1,
                _ => runs.push(Run { len: 1, style }),
            }
        }
        if runs.last().is_some_and(|r| r.style == Style::default()) {
            runs.pop();
        }
        Self(runs)
    }

    /// The style of each character in a range.
    pub fn styles(&self, range: Range<usize>) -> Vec<Style> {
        self.expand(range.end).split_off(range.start.min(range.end))
    }

    /// The format of a stretch of the text on its own.
    pub fn slice(&self, range: Range<usize>) -> Self {
        Self::collect(self.styles(range))
    }

    /// The style that text typed at a position takes: that of the character
    /// before it, or of the first character at the very start.
    pub fn style_before(&self, index: usize) -> Style {
        self.styles(0..index.max(1))[index.saturating_sub(1)]
    }

    /// Change the style of a range of a text of `len` characters.
    pub fn apply(&mut self, len: usize, range: Range<usize>, change: impl Fn(&mut Style)) {
        let mut styles = self.expand(len);
        let end = range.end.min(len);
        styles[range.start.min(end)..end].iter_mut().for_each(change);
        *self = Self::collect(styles);
    }

    /// Follow an edit from `old` to `new`. New text takes `typing`, or else the
    /// style of the text it was added to.
    pub fn follow_edit(&mut self, old: &str, new: &str, typing: Option<Style>) {
        let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
        let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let most = a.len().min(b.len()) - start;
        let same = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y);
        let tail = same.take(most).count();
        let style = typing.unwrap_or_else(|| {
            // Typing over a selection takes the style of what it replaces.
            let replaced = a.len() - tail > start;
            self.style_before(if replaced { start + 1 } else { start })
        });
        let mut styles = self.expand(a.len());
        let added = b.len() - tail - start;
        styles.splice(start..a.len() - tail, std::iter::repeat_n(style, added));
        *self = Self::collect(styles);
    }

    /// The text cut into stretches of one style.
    pub fn pieces<'a>(&self, text: &'a str) -> Vec<(&'a str, Style)> {
        let mut out = Vec::new();
        let mut rest = text;
        for r in &self.0 {
            let cut = rest.char_indices().nth(r.len).map_or(rest.len(), |c| c.0);
            let (piece, after) = rest.split_at(cut);
            if !piece.is_empty() {
                out.push((piece, r.style));
            }
            rest = after;
        }
        if !rest.is_empty() {
            out.push((rest, Style::default()));
        }
        out
    }

    /// The text with Markdown marks. Markdown has no text sizes.
    pub fn markdown(&self, text: &str) -> String {
        let mut out = String::new();
        // Sizes are dropped first, so they do not split a bold stretch in two.
        let plain = Self::collect(
            self.expand(text.chars().count())
                .into_iter()
                .map(|s| Style { size: DEFAULT_SIZE, ..s }),
        );
        for (piece, s) in plain.pieces(text) {
            for line in piece.split_inclusive('\n') {
                // Marks must touch the words, so spaces go outside them.
                let words = line.trim();
                if words.is_empty() {
                    out.push_str(line);
                    continue;
                }
                let at = line.len() - line.trim_start().len();
                let mark = match (s.bold, s.italic) {
                    (true, true) => "***",
                    (true, false) => "**",
                    (false, true) => "*",
                    (false, false) => "",
                };
                let (open, close) = if s.underline { ("<u>", "</u>") } else { ("", "") };
                out.push_str(&line[..at]);
                out.extend([open, mark, words, mark, close]);
                out.push_str(&line[at + words.len()..]);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold(s: &mut Style) {
        s.bold = true;
    }

    fn shown(f: &Format, text: &str) -> String {
        let piece = |(t, s): (&str, Style)| if s.bold { format!("[{t}]") } else { t.to_string() };
        f.pieces(text).into_iter().map(piece).collect()
    }

    #[test]
    fn styles_apply_to_part_of_a_text_and_come_off_again() {
        let mut f = Format::default();
        f.apply(9, 3..5, bold);
        assert_eq!(shown(&f, "灌溉时间 plot"), "灌溉时[间 ]plot");
        f.apply(9, 0..9, |s| s.bold = false);
        assert!(f.is_plain());
    }

    #[test]
    fn styles_follow_typing_and_deleting() {
        let mut f = Format::default();
        f.apply(11, 4..7, bold);
        let mut text = "one two six".to_string();
        let mut edit = |new: &str, typing| {
            f.follow_edit(&text, new, typing);
            text = new.into();
            shown(&f, new)
        };
        assert_eq!(edit("one twoo six", None), "one [twoo] six");
        assert_eq!(edit("A one twoo six", None), "A one [twoo] six");
        assert_eq!(edit("A one six", None), "A one six");
        let b = Style { bold: true, ..Default::default() };
        assert_eq!(edit("A one six!", Some(b)), "A one six[!]");
        assert_eq!(edit("A one six!?", None), "A one six[!?]");
        assert_eq!(edit("", None), "");
        assert_eq!(edit("new", None), "new");
    }

    #[test]
    fn markdown_marks_touch_the_words() {
        let mut f = Format::default();
        f.apply(12, 3..8, bold);
        f.apply(12, 4..5, |s| s.size = 20.0);
        f.apply(12, 9..12, |s| (s.italic, s.underline) = (true, true));
        assert_eq!(f.markdown("one two  six"), "one **two**  <u>*six*</u>");
        let mut f = Format::default();
        f.apply(3, 0..3, bold);
        assert_eq!(f.markdown("a\nb"), "**a**\n**b**");
    }

    #[test]
    fn sizes_step_up_and_down() {
        let s = Style::default();
        assert_eq!((s.next_size(true), s.next_size(false)), (16.0, 12.0));
        assert_eq!(Style { size: 64.0, ..s }.next_size(true), 64.0);
    }
}
