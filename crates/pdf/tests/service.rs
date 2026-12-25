//! Needs PDFium: set PDFIUM_DIR to the folder holding the library.

use liquidnote_core::{search, Id, PageText, Rect};
use liquidnote_pdf::{Event, Host, PdfService, RenderRequest};
use std::{path::PathBuf, time::Duration};

fn data(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
}

fn start() -> PdfService {
    PdfService::start(Host { program: env!("CARGO_BIN_EXE_pdf-host").into(), args: vec![] }, || {})
}

fn next(s: &PdfService) -> Event {
    s.wait(Duration::from_secs(20)).expect("no answer from the PDF thread")
}

fn open(s: &PdfService, doc: Id, name: &str) -> (Vec<(f32, f32)>, Vec<PageText>) {
    s.open(doc, data(name));
    let sizes = match next(s) {
        Event::Opened { sizes, .. } => sizes,
        Event::OpenFailed { error, .. } | Event::EngineFailed(error) => panic!("{error}"),
        _ => panic!("unexpected event"),
    };
    let texts = (0..sizes.len())
        .map(|_| match next(s) {
            Event::Text { text, .. } => text,
            _ => panic!("expected text"),
        })
        .collect();
    (sizes, texts)
}

fn render(s: &PdfService, r: RenderRequest) -> liquidnote_pdf::Image {
    s.want(vec![r]);
    match next(s) {
        Event::Rendered { image, .. } => image,
        _ => panic!("expected an image"),
    }
}

/// Text positions must land on the ink, whichever way the page is turned.
fn text_matches_ink(name: &str) {
    let s = start();
    let (_, texts) = open(&s, 1, name);
    let hit = search::find(&texts[0], "marker").remove(0);
    let word = texts[0].rects(hit.start, hit.end).into_iter().reduce(|a, b| a.union(&b)).unwrap();
    let ink = |area: Rect| {
        let i = render(&s, RenderRequest { doc: 1, page: 0, crop: Some(area), scale: 2.0 });
        i.rgba.chunks(4).filter(|p| p[0] < 128).count()
    };
    assert!(ink(word.expand(1.0)) > 50, "{name}: no ink under the word");
    // Next to the line of text, which runs down the page when it is turned.
    let beside = if word.width() > word.height() {
        Rect::new(word.x0, word.y0 - 60.0, word.x1, word.y0 - 40.0)
    } else {
        Rect::new(word.x0 - 60.0, word.y0, word.x0 - 40.0, word.y1)
    };
    assert_eq!(ink(beside), 0, "{name}: ink where the page is blank");
}

#[test]
fn text_lines_up_on_a_plain_page() {
    text_matches_ink("plain.pdf");
}

#[test]
fn text_lines_up_on_a_rotated_page() {
    text_matches_ink("rotated.pdf");
}

#[test]
fn text_lines_up_on_a_cropped_page() {
    text_matches_ink("cropped.pdf");
}

#[test]
fn rotated_pages_report_their_shown_size() {
    let s = start();
    assert_eq!(open(&s, 1, "rotated.pdf").0[0], (792.0, 612.0));
}

#[test]
fn bad_files_are_reported() {
    let s = start();
    for name in ["missing.pdf", "../service.rs"] {
        s.open(1, data(name));
        assert!(matches!(next(&s), Event::OpenFailed { .. }), "{name}");
    }
}

/// The helper used here crashes on purpose over documents 13, 14 and 15.
#[test]
fn crashes_in_pdfium_are_survived() {
    let s = start();
    open(&s, 1, "plain.pdf");
    let request = RenderRequest { doc: 1, page: 0, crop: None, scale: 1.0 };
    let before = render(&s, request).rgba;

    s.open(13, data("plain.pdf"));
    assert!(matches!(next(&s), Event::OpenFailed { doc: 13, .. }));
    assert!(render(&s, request).rgba == before, "document 1 is still open");

    open(&s, 14, "plain.pdf");
    let bad = RenderRequest { doc: 14, ..request };
    for scale in [1.0, 2.0] {
        s.want(vec![RenderRequest { scale, ..bad }]);
        assert!(matches!(next(&s), Event::RenderFailed { .. }));
    }
    assert!(render(&s, request).rgba == before);

    // Its text cannot be read, but its pages can still be shown.
    let (_, texts) = open(&s, 15, "plain.pdf");
    assert!(texts[0].chars.is_empty());
    assert!(render(&s, RenderRequest { doc: 15, ..request }).rgba == before);
}
