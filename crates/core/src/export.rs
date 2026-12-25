use crate::model::{Card, CardKind, Id, Project};
use std::fmt::Write;

/// The name a picture's file gets beside the exported text.
fn picture_name(c: &Card, format: &str) -> String {
    format!("picture-{}.{format}", c.id)
}

/// The files that the exported text refers to.
pub fn pictures(p: &Project) -> Vec<(String, &[u8])> {
    let files = p.cards.iter().filter_map(|c| match &c.kind {
        CardKind::Picture(i) => Some((picture_name(c, &i.format), &*i.data)),
        _ => None,
    });
    files.collect()
}

/// The workspaces as Markdown: groups together, top to bottom, with sources.
/// `folder` is where the files of [`pictures`] will be, seen from the text.
pub fn markdown(p: &Project, title: &str, folder: &str) -> String {
    let mut out = format!("# {title}\n");
    for w in &p.workspaces {
        if p.workspaces.len() > 1 {
            let _ = write!(out, "\n## {}\n", w.name);
        }
        write_cards(&mut out, p, w.id, folder);
    }
    if !p.highlights.is_empty() {
        out.push_str("\n## Highlights\n\n");
        for d in &p.documents {
            let mut hs: Vec<_> = p.highlights.iter().filter(|h| h.anchor.doc == d.id).collect();
            hs.sort_by_key(|h| h.anchor.first_page());
            for h in hs {
                let _ =
                    writeln!(out, "- {} ({}, p. {})", h.text, d.title, h.anchor.first_page() + 1);
            }
        }
    }
    out
}

fn write_cards(out: &mut String, p: &Project, workspace: Id, folder: &str) {
    let mut blocks: Vec<Vec<&Card>> = Vec::new();
    for c in p.cards_in(workspace) {
        match blocks.iter_mut().find(|b| c.group.is_some() && b[0].group == c.group) {
            Some(b) => b.push(c),
            None => blocks.push(vec![c]),
        }
    }
    let key = |c: &Card| (c.y, c.x);
    for b in &mut blocks {
        b.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap());
    }
    blocks.sort_by(|a, b| key(a[0]).partial_cmp(&key(b[0])).unwrap());

    for (i, block) in blocks.iter().enumerate() {
        if i > 0 {
            out.push_str("\n---\n");
        }
        for c in block {
            write_card(out, p, c, folder);
        }
    }
}

fn write_card(out: &mut String, p: &Project, c: &Card, folder: &str) {
    out.push('\n');
    let cite = c.source().map(|s| {
        let title = p.document(s.doc).map_or("Unknown document", |d| &d.title);
        format!("{title}, p. {}", s.first_page() + 1)
    });
    match (&c.kind, cite) {
        (CardKind::Quote { text, .. }, Some(cite)) => {
            let _ = writeln!(out, "> {}\n>\n> — {cite}", c.quote_format.markdown(text));
        }
        (CardKind::Area { .. }, Some(cite)) => {
            let _ = writeln!(out, "[Figure from {cite}]");
        }
        (CardKind::Picture(i), _) => {
            let _ = writeln!(out, "![Picture](<{folder}/{}>)", picture_name(c, &i.format));
        }
        _ => {}
    }
    if !c.note.trim().is_empty() {
        if !c.is_note() {
            out.push('\n');
        }
        let _ = writeln!(out, "{}", c.note_format.markdown(&c.note).trim());
    }
    for l in p.links.iter().filter(|l| l.from == c.id) {
        if let Some(t) = p.card(l.to) {
            let _ = writeln!(out, "\nLinked to: {}", summary(p, t));
        }
    }
    for l in p.page_links.iter().filter(|l| l.card == c.id) {
        let title = p.document(l.point.doc).map_or("Unknown document", |d| &d.title);
        let _ = writeln!(out, "\nLinked to: {title}, p. {}", l.point.page + 1);
    }
}

/// A few words that identify a card.
pub fn summary(p: &Project, c: &Card) -> String {
    let text = match &c.kind {
        CardKind::Quote { text, .. } => text.clone(),
        CardKind::Area { source } if c.note.trim().is_empty() => {
            let title = p.document(source.doc).map_or("document", |d| &d.title);
            format!("figure from {title}, p. {}", source.first_page() + 1)
        }
        CardKind::Picture(_) if c.note.trim().is_empty() => "picture".into(),
        _ => c.note.trim().replace('\n', " "),
    };
    if text.chars().count() > 60 {
        text.chars().take(57).collect::<String>() + "..."
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Anchor, PagePart};

    #[test]
    fn excerpts_keep_their_page_reference() {
        let mut p = Project::default();
        let doc = p.add_document("Paper.pdf".into());
        let source = Anchor { doc, parts: vec![PagePart { page: 4, rects: vec![] }] };
        let q = p.add_card(CardKind::Quote { text: "Key fact".into(), source }, 0.0, 90.0, 10.0);
        let n = p.add_card(CardKind::Note, 0.0, 0.0, 10.0);
        p.card_mut(n).unwrap().note = "Mine".into();
        p.link(n, q);
        p.link_to_page(n, (0.0, 0.0), crate::PagePoint { doc, page: 1, x: 0.0, y: 0.0 });
        let md = markdown(&p, "T", "T pictures");
        assert!(md.contains("> Key fact\n>\n> — Paper, p. 5"));
        assert!(md.contains("Linked to: Key fact"));
        assert!(md.contains("Linked to: Paper, p. 2"));
        assert!(pictures(&p).is_empty());
        assert!(md.find("Mine").unwrap() < md.find("> Key fact").unwrap());
    }

    #[test]
    fn each_workspace_has_a_heading_once_there_are_several() {
        let mut p = Project::default();
        let add = |p: &mut Project, words: &str| {
            let id = p.add_card(CardKind::Note, 0.0, 0.0, 10.0);
            p.card_mut(id).unwrap().note = words.into();
        };
        add(&mut p, "One");
        assert_eq!(markdown(&p, "T", ""), "# T\n\nOne\n");
        p.add_workspace();
        add(&mut p, "Two");
        let all = "# T\n\n## Workspace 1\n\nOne\n\n## Workspace 2\n\nTwo\n";
        assert_eq!(markdown(&p, "T", ""), all);
    }

    #[test]
    fn pictures_are_named_as_the_text_names_them() {
        let mut p = Project::default();
        let i = crate::Picture { width: 1, height: 1, format: "png".into(), data: vec![7].into() };
        let id = p.add_card(CardKind::Picture(i), 0.0, 0.0, 10.0);
        p.card_mut(id).unwrap().note = "A caption".into();
        let md = markdown(&p, "T", "T pictures");
        let files = pictures(&p);
        assert_eq!(files[0].1, [7]);
        assert!(md.contains(&format!("![Picture](<T pictures/{}>)\n\nA caption", files[0].0)));
    }
}
