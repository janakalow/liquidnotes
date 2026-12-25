use crate::text::PageText;
use std::ops::Range;

/// Find `query` on a page, ignoring case and how the text is broken into lines.
pub fn find(text: &PageText, query: &str) -> Vec<Range<usize>> {
    let needle: Vec<char> = squash(query.trim().chars().enumerate().map(|(i, c)| (c, i)))
        .into_iter()
        .map(|(c, _)| c)
        .collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let hay = squash(text.chars.iter().enumerate().map(|(i, c)| (c.c, i)));
    let mut out = Vec::new();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if hay[i..i + needle.len()].iter().map(|h| h.0).eq(needle.iter().copied()) {
            out.push(hay[i].1..hay[i + needle.len() - 1].1 + 1);
            i += needle.len();
        } else {
            i += 1;
        }
    }
    out
}

/// Lower-case, turn runs of whitespace into one space, and drop line-end
/// hyphens, keeping each character's original index.
fn squash(chars: impl Iterator<Item = (char, usize)>) -> Vec<(char, usize)> {
    let mut out: Vec<(char, usize)> = Vec::new();
    let mut after_hyphen = false;
    for (c, i) in chars {
        if matches!(c, '\u{2}' | '\u{ad}') {
            after_hyphen = true;
        } else if c.is_whitespace() {
            if !after_hyphen && out.last().is_some_and(|l| l.0 != ' ') {
                out.push((' ', i));
            }
        } else if c != '\0' {
            after_hyphen = false;
            out.extend(c.to_lowercase().map(|l| (l, i)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::page;

    #[test]
    fn ignores_case_and_line_breaks() {
        let p = page(&["The Quick", "brown fox, the quick"]);
        let hits = find(&p, "quick  BROWN");
        assert_eq!(hits.len(), 1);
        assert_eq!(p.quote(hits[0].start, hits[0].end), "Quick brown");
        assert_eq!(find(&p, "the").len(), 2);
    }

    #[test]
    fn finds_words_split_by_a_line_end_hyphen() {
        let p = page(&["inter\u{2}", "esting"]);
        assert_eq!(find(&p, "interesting").len(), 1);
    }

    #[test]
    fn blank_query_finds_nothing() {
        assert!(find(&page(&["abc"]), "  ").is_empty());
    }
}
