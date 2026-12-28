//! Projects as files: what goes in comes out, also after damage of every kind.

use liquidnote_core::{
    store::{self, Report},
    Anchor, CardKind, Color, Library, PagePart, PagePoint, Picture, Project, Rect,
};
use std::{
    fs::{self, File},
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

/// A folder of its own for each test.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("liquidnote-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn file(&self) -> PathBuf {
        self.0.join("P.lnproj")
    }
    fn library(&self) -> Library {
        Library::new(self.0.join("PDFs"))
    }
    /// As on another computer.
    fn empty_library(&self) -> Library {
        let _ = fs::remove_dir_all(self.0.join("Other"));
        Library::new(self.0.join("Other"))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn picture(r: &mut Random, size: usize) -> Picture {
    Picture { width: 9, height: 8, format: "png".into(), data: r.bytes(size).into() }
}

/// Two PDFs, a picture, and a bit of everything else.
fn project(l: &Library, sizes: [usize; 2]) -> Project {
    let mut r = Random(77);
    let mut p = Project::default();
    let [a, b] = sizes.map(|n| {
        let c = l.put(&r.bytes(n)).unwrap();
        p.add_pdf(format!("/gone/{n}.pdf").into(), Some(c))
    });
    for i in 0..60 {
        let doc = if i % 2 == 0 { a } else { b };
        let rects = vec![Rect::new(1.0, 2.0, 30.0, i as f32 + 4.0)];
        let source = Anchor { doc, parts: vec![PagePart { page: i, rects }] };
        p.add_highlight(source.clone(), Color::default(), format!("Marked {i}"));
        let kind = CardKind::Quote { text: format!("Quoted words, number {i}."), source };
        let quote = p.add_card(kind, 0.0, 100.0 * i as f32, 280.0);
        let note = p.add_card(CardKind::Note, 400.0, 100.0 * i as f32, 280.0);
        p.card_mut(note).unwrap().note = format!("My own thoughts\n« 笔记 {i} »");
        p.link(quote, note);
        p.link_to_page(note, (1.0, 2.0), PagePoint { doc, page: i, x: 5.0, y: 6.0 });
    }
    p.add_workspace();
    p.add_card(CardKind::Picture(picture(&mut r, 5000)), 0.0, 0.0, 200.0);
    p
}

fn save(p: &Project, file: &Path, l: &Library) {
    assert!(store::save(p, file, l, false).unwrap().absent.is_empty());
}

/// Every PDF of the project is in the library and right.
fn has_pdfs(p: &Project, l: &Library) -> bool {
    p.documents.iter().all(|d| l.get(&d.content.unwrap()).is_some())
}

fn change(file: &Path, change: impl FnOnce(&mut Vec<u8>)) {
    let mut b = fs::read(file).unwrap();
    change(&mut b);
    fs::write(file, b).unwrap();
}

#[test]
fn a_project_opens_on_a_computer_that_has_none_of_its_pdfs() {
    let place = Place::new("whole");
    let l = place.library();
    let p = project(&l, [300_000, 0]);
    save(&p, &place.file(), &l);
    let other = place.empty_library();
    let o = store::open(&place.file(), &other, None).unwrap();
    assert_eq!((&o.project, o.report), (&p, Report::default()));
    assert!(has_pdfs(&p, &other) && !o.old);
    assert_eq!(store::print(&place.file()).unwrap(), Some(o.print));
    // Saving gives the file another fingerprint, even if nothing changed.
    save(&p, &place.file(), &other);
    assert_ne!(store::print(&place.file()).unwrap(), Some(o.print));
    assert_eq!(fs::read_dir(&place.0).unwrap().count(), 3, "no temporary files stay");
}

#[test]
fn small_damage_anywhere_is_undone() {
    let place = Place::new("small");
    let l = place.library();
    let p = project(&l, [300_000, 40_000]);
    save(&p, &place.file(), &l);
    let good = fs::read(place.file()).unwrap();
    let bad = place.0.join("Bad.lnproj");
    // A stretch of zeros, as from a bad sector, over every part in turn.
    for at in (0..good.len()).step_by(2500) {
        let mut b = good.clone();
        let end = (at + 4096).min(b.len());
        b[at..end].fill(0);
        fs::write(&bad, &b).unwrap();
        let other = place.empty_library();
        let o = store::open(&bad, &other, None).unwrap();
        assert_eq!(o.project, p, "zeros at {at}");
        assert!(o.report.repaired && o.report.lost.is_empty() && !o.report.earlier, "at {at}");
        assert!(has_pdfs(&p, &other), "zeros at {at}");
        // Saving what was opened makes a sound file again.
        if at % 25_000 == 0 {
            save(&o.project, &bad, &other);
            let again = store::open(&bad, &other, None).unwrap();
            assert_eq!((again.project, again.report), (o.project, Report::default()));
        }
    }
    // Single bytes changed all over the file.
    let mut r = Random(5);
    for _ in 0..40 {
        let mut b = good.clone();
        for _ in 0..12 {
            let at = r.below(b.len());
            b[at] ^= 1 + r.below(255) as u8;
        }
        fs::write(&bad, &b).unwrap();
        let other = place.empty_library();
        let o = store::open(&bad, &other, None).unwrap();
        assert!(o.project == p && o.report.lost.is_empty() && has_pdfs(&p, &other));
    }
}

#[test]
fn bytes_that_slipped_in_or_out_are_undone() {
    let place = Place::new("slip");
    let l = place.library();
    let p = project(&l, [300_000, 40_000]);
    save(&p, &place.file(), &l);
    let good = fs::read(place.file()).unwrap();
    for at in [0, 5, 3000, 60_000, 200_000, good.len() - 50, good.len()] {
        for slip in [-1, 1, 700] {
            let mut b = good.clone();
            if slip > 0 {
                b.splice(at..at, vec![b'x'; slip as usize]);
            } else if at < b.len() {
                b.remove(at);
            }
            fs::write(place.file(), &b).unwrap();
            let o = store::open(&place.file(), &l, None).unwrap();
            assert_eq!(o.project, p, "{slip} at {at}");
            assert!(o.report.lost.is_empty() && has_pdfs(&p, &l), "{slip} at {at}");
        }
    }
    // Line ends changed throughout, as by a program that takes it for text.
    let mut b = vec![];
    for c in &good {
        if *c == b'\n' {
            b.push(b'\r');
        }
        b.push(*c);
    }
    fs::write(place.file(), &b).unwrap();
    let e = store::open(&place.file(), &place.empty_library(), None);
    assert!(e.is_err() || !e.unwrap().report.lost.is_empty(), "it must not seem whole");
}

#[test]
fn a_file_cut_short_keeps_its_notes_at_any_length() {
    let place = Place::new("cut");
    let l = place.library();
    let p = project(&l, [300_000, 40_000]);
    save(&p, &place.file(), &l);
    let good = fs::read(place.file()).unwrap();
    // Until where the first copy of the notes ends.
    let mut whole = 0;
    for n in (0..good.len()).step_by(3011) {
        fs::write(place.file(), &good[..n]).unwrap();
        let other = place.empty_library();
        let Ok(o) = store::open(&place.file(), &other, None) else {
            assert!(n < 60_000, "nothing at {n}");
            continue;
        };
        if o.report.lost.is_empty() || o.report.lost.iter().all(|l| l.contains("PDF “")) {
            whole = if whole == 0 { n } else { whole };
            assert_eq!(o.project.cards.len(), p.cards.len());
            // The words are the same, whatever became of the PDFs.
            for (a, b) in o.project.cards.iter().zip(&p.cards) {
                assert_eq!((a.id, &a.note, a.quote()), (b.id, &b.note, b.quote()), "at {n}");
            }
        } else {
            assert!(whole == 0, "longer files must not hold less");
        }
        assert!(o.report.repaired, "at {n}");
        // With this computer's own copies, the PDFs are whole again too.
        if whole > 0 {
            let o = store::open(&place.file(), &l, None).unwrap();
            assert!(o.project == p && o.report.lost.is_empty() && has_pdfs(&p, &l));
        }
    }
    assert!((1..80_000).contains(&whole), "{whole}");
}

#[test]
fn a_pdf_beyond_repair_costs_nothing_else() {
    let place = Place::new("pdf");
    let l = place.library();
    let p = project(&l, [300_000, 40_000]);
    save(&p, &place.file(), &l);
    let first = l.get(&p.documents[0].content.unwrap()).unwrap();
    // Most of the larger PDF, wherever it is in the file.
    change(&place.file(), |b| {
        let at = b.windows(64).position(|w| *w == first[..64]).unwrap();
        b[at + 100_000..at + 280_000].fill(0);
    });
    let other = place.empty_library();
    let o = store::open(&place.file(), &other, None).unwrap();
    assert_eq!(o.report.lost, ["part of the PDF “300000”"]);
    assert_eq!(o.project.cards, p.cards);
    assert_eq!(o.project.page_links, p.page_links);
    // What is left of it can be tried, and the other one is whole.
    let part = other.get(&o.project.documents[0].content.unwrap()).unwrap();
    assert!(part.len() == first.len() && part[..100_000] == first[..100_000]);
    assert_eq!(o.project.documents[1], p.documents[1]);
    // The file that was added still helps, if it is there and the same.
    let there = place.0.join("first.pdf");
    let mut moved = p.clone();
    moved.documents[0].path = there.clone();
    save(&moved, &place.file(), &l);
    change(&place.file(), |b| {
        let at = b.windows(64).position(|w| *w == first[..64]).unwrap();
        b[at + 100_000..at + 280_000].fill(0);
    });
    fs::write(&there, &first).unwrap();
    let other = place.empty_library();
    let o = store::open(&place.file(), &other, None).unwrap();
    assert!(o.project == moved && o.report.lost.is_empty() && has_pdfs(&moved, &other));
}

#[test]
fn badly_damaged_notes_give_up_what_is_left() {
    let place = Place::new("notes");
    let l = place.library();
    let p = project(&l, [300_000, 40_000]);
    save(&p, &place.file(), &l);
    // The same part of both copies, and most of the spares. Each block begins
    // and ends with the same mark, so the third one begins the second block.
    let good = fs::read(place.file()).unwrap();
    let find = |t: &[u8]| {
        good.windows(t.len()).enumerate().filter(|w| w.1 == t).map(|w| w.0).collect::<Vec<_>>()
    };
    let (from, to) = (find(b"number 5."), find(b"Marked 59"));
    assert_eq!((from.len(), to.len()), (2, 2));
    let block = find(&good[16..32])[2] - 16;
    change(&place.file(), |b| {
        for (start, (a, z)) in [16, good.len() - block].iter().zip(from.iter().zip(&to)) {
            b[*a..*z].fill(b'?');
            b[start + block * 2 / 3..start + block - 2000].fill(b'?');
        }
    });
    let o = store::open(&place.file(), &l, None).unwrap();
    println!("{:?}", o.report);
    assert!(o.report.lost.iter().any(|l| l.ends_with(" cards")));
    assert!(o.project.cards.len() >= 8 && o.project.cards.len() < p.cards.len());
    for c in &o.project.cards {
        assert_eq!(Some(c), p.card(c.id), "nothing may come out wrong");
    }
    assert_eq!(o.project.documents, p.documents);

    // No notes at all: the PDFs still come out, with their names.
    change(&place.file(), |b| {
        b[16..16 + block].fill(b'?');
        b[good.len() - block..].fill(b'?');
    });
    let other = place.empty_library();
    let o = store::open(&place.file(), &other, None).unwrap();
    assert_eq!(o.report.lost, ["all notes, excerpts and links"]);
    let titles: Vec<_> = o.project.documents.iter().map(|d| &d.title).collect();
    assert_eq!(titles, ["300000", "40000"]);
    assert!(has_pdfs(&p, &other) && has_pdfs(&o.project, &other));
}

#[test]
fn quick_saves_add_to_large_files_and_survive_being_cut_short() {
    let place = Place::new("quick");
    let l = place.library();
    let mut p = project(&l, [17 << 20, 40_000]);
    save(&p, &place.file(), &l);
    let first = fs::metadata(place.file()).unwrap().len();
    let before = p.clone();
    let note = p.add_card(CardKind::Note, 9000.0, 0.0, 280.0);
    p.card_mut(note).unwrap().note = "added later".into();
    let print = store::print(&place.file()).unwrap();
    store::save(&p, &place.file(), &l, true).unwrap();
    assert_ne!(store::print(&place.file()).unwrap(), print);
    let second = fs::metadata(place.file()).unwrap().len();
    assert!(second > first && second - first < 300_000, "only the notes were added");
    let o = store::open(&place.file(), &place.empty_library(), None).unwrap();
    assert_eq!((&o.project, &o.report), (&p, &Report::default()));

    // A new PDF and a new picture are added too, but only once.
    let c = l.put(&Random(9).bytes(200_000)).unwrap();
    p.add_pdf("/gone/new.pdf".into(), Some(c));
    p.add_card(CardKind::Picture(picture(&mut Random(8), 3000)), 0.0, 900.0, 200.0);
    store::save(&p, &place.file(), &l, true).unwrap();
    let third = fs::metadata(place.file()).unwrap().len();
    store::save(&p, &place.file(), &l, true).unwrap();
    let fourth = fs::metadata(place.file()).unwrap().len();
    assert!(third - second > 200_000 && fourth - third < 200_000);
    let other = place.empty_library();
    let o = store::open(&place.file(), &other, None).unwrap();
    assert!(o.project == p && o.report == Report::default() && has_pdfs(&p, &other));

    // Cut short while adding: the save before is still whole.
    let whole = fs::read(place.file()).unwrap();
    for n in (first + 1..second).step_by(9000) {
        fs::write(place.file(), &whole[..n as usize]).unwrap();
        let o = store::open(&place.file(), &l, None).unwrap();
        assert!(o.project == before || o.project.card(note).is_some(), "at {n}");
        assert!(o.report.repaired && o.report.lost.is_empty(), "at {n}");
    }
    // And saving over it, however quickly, leaves a sound file.
    store::save(&p, &place.file(), &l, true).unwrap();
    let o = store::open(&place.file(), &l, None).unwrap();
    assert!(o.project == p && o.report == Report::default());

    // A save that was asked for leaves nothing of the earlier ones.
    p.remove_card(note);
    save(&p, &place.file(), &l);
    let b = fs::read(place.file()).unwrap();
    assert!(!b.windows(11).any(|w| w == b"added later"));
}

#[test]
fn a_save_that_fails_leaves_the_file_as_it_was() {
    let place = Place::new("fail");
    let l = place.library();
    let p = project(&l, [300_000, 40_000]);
    let blocked = place.0.join("Blocked.lnproj");
    fs::create_dir_all(blocked.join("x")).unwrap();
    assert!(store::save(&p, &blocked, &l, false).is_err());
    save(&p, &place.file(), &l);
    // A PDF that is nowhere to be found is taken from the file itself.
    let o = store::save(&p, &place.file(), &place.empty_library(), false).unwrap();
    assert!(o.absent.is_empty());
    let other = place.empty_library();
    store::open(&place.file(), &other, None).unwrap();
    assert!(has_pdfs(&p, &other));
    // If it is not there either, the rest is saved, and that is said.
    let elsewhere = place.0.join("Q.lnproj");
    let o = store::save(&p, &elsewhere, &place.empty_library(), false).unwrap();
    assert_eq!(o.absent, ["300000", "40000"]);
    let o = store::open(&elsewhere, &place.empty_library(), None).unwrap();
    assert!(o.project == p && o.report.lost.is_empty());
    assert_eq!(o.report.missing, ["300000", "40000"]);
}

#[test]
fn copies_of_the_notes_are_small_and_find_their_pdfs() {
    let place = Place::new("slim");
    let l = place.library();
    let p = project(&l, [900_000, 40_000]);
    let copy = place.0.join("copy.lnproj");
    let origin = store::Origin { path: place.file(), print: Some(3) };
    store::save_notes(&p, &copy, Some(origin.clone())).unwrap();
    assert!(fs::metadata(&copy).unwrap().len() < 300_000);
    assert_eq!(store::read_notes(&copy).unwrap(), (p.clone(), Some(origin)));
    let o = store::open(&copy, &l, None).unwrap();
    assert_eq!((o.project, o.report), (p, Report::default()));
}

/// As written by version 0.14.
fn old_file(p: &Project, version: u32) -> String {
    let mut p = serde_json::to_value(p).unwrap();
    for d in p["documents"].as_array_mut().unwrap() {
        d.as_object_mut().unwrap().remove("content");
    }
    serde_json::json!({ "version": version, "project": p }).to_string()
}

#[test]
fn old_projects_open_and_keep_their_file() {
    let place = Place::new("old");
    let l = place.library();
    let mut p = project(&l, [3000, 4000]);
    // One PDF beside the project, by name alone, and one that is gone.
    p.documents[0].path = "a.pdf".into();
    fs::write(place.0.join("a.pdf"), "the PDF").unwrap();
    let old = place.0.join("P.liquidnote");
    fs::write(&old, old_file(&p, 2)).unwrap();
    let was = fs::read(&old).unwrap();
    let o = store::open(&old, &l, None).unwrap();
    assert!(o.old && o.report.lost.is_empty() && !o.report.repaired);
    assert_eq!(o.report.missing, ["4000"]);
    assert_eq!((&o.project.cards, &o.project.links), (&p.cards, &p.links));
    assert_eq!(l.get(&o.project.documents[0].content.unwrap()).unwrap(), b"the PDF");
    let saved = store::save(&o.project, &place.file(), &l, false).unwrap();
    assert_eq!(saved.absent, ["4000"]);
    assert_eq!(fs::read(&old).unwrap(), was);
    let back = store::open(&place.file(), &place.empty_library(), None).unwrap();
    assert_eq!(back.project, o.project);
    assert_eq!((back.report.missing, back.report.repaired), (vec!["4000".into()], false));

    // Damaged, or of a later app.
    fs::write(&old, &was[..was.len() / 2]).unwrap();
    assert!(store::open(&old, &l, None).is_err());
    fs::write(&old, old_file(&p, 3)).unwrap();
    let e = store::open(&old, &l, None).err().unwrap().to_string();
    assert!(e.contains("newer version"));
}

#[test]
fn files_that_are_something_else_are_refused() {
    let place = Place::new("else");
    let l = place.library();
    for b in [vec![], vec![0; 5000], b"%PDF-1.7 something".to_vec(), Random(3).bytes(100_000)] {
        fs::write(place.file(), b).unwrap();
        let e = store::open(&place.file(), &l, None).err().unwrap();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
    }
}

/// A gigabyte claimed by a header must not be believed.
#[test]
fn sizes_in_damaged_files_are_not_trusted() {
    let place = Place::new("sizes");
    let l = place.library();
    save(&project(&l, [300_000, 40_000]), &place.file(), &l);
    let mut f = File::options().write(true).open(place.file()).unwrap();
    f.seek(SeekFrom::Start(16 + 32)).unwrap();
    f.write_all(&(1u64 << 39).to_le_bytes()).unwrap();
    drop(f);
    let o = store::open(&place.file(), &place.empty_library(), None).unwrap();
    assert!(o.report.repaired && o.report.lost.is_empty());
}
