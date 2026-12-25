//! The PDF helper on its own, for tests. The app starts itself instead.
//! It crashes on purpose over a few documents, as PDFium can.

fn main() {
    liquidnote_pdf::serve_with(|what, doc| {
        if let ("open", 13) | ("render", 14) | ("text", 15) = (what, doc) {
            std::process::abort();
        }
    });
}
