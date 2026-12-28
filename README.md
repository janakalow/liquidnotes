# LiquidNote

A desktop app for active reading: open PDFs, pull passages into a workspace beside them, arrange and link them, and jump back to the source. Written in Rust. Windows with a mouse comes first; the same code is meant to run on a Mac.

Press F1 in the app for the mouse and keyboard controls.

## Layout

| Crate | Holds | Knows about the screen or the system? |
| --- | --- | --- |
| `crates/core` | Project model, folding, search, undo, saving, export | No |
| `crates/pdf` | PDF loading, rendering and text on a background thread; PDFium stays in `engine.rs` | No |
| `crates/app` | The window, document pane and workspace (egui); system differences stay in `platform.rs` | Yes |

## Project files

A project is one binary `.lnproj` file with the notes, pictures and PDFs in it. `crates/core/src/container.rs` describes the blocks it is made of and how damage is found and mended; `store.rs` says what goes into them. Older `.liquidnote` files are still read, but never written.

## Build and run

PDFium is a separate library file that sits next to the program: `pdfium.dll` on Windows, `libpdfium.dylib` on a Mac. Get it from [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases). While developing, set `PDFIUM_DIR` to the folder that holds it.

    cargo run --release -- "some paper.pdf"
    cargo test --workspace

From Linux, `scripts/package-windows.sh` cross-compiles for Windows and makes an `.msi` installer and a zip, both with PDFium. It needs the Rust target `x86_64-pc-windows-gnu`, mingw-w64, wixl and Python 3.

The installer is for one person and needs no administrator. It replaces an older version only if the version in `Cargo.toml` has gone up. `scripts/windows-installer.py` describes what it does. Neither the installer nor the program is signed yet, so Windows warns about them.

## Porting to a Mac

1. Build for `aarch64-apple-darwin` on a Mac and put `libpdfium.dylib` in the app bundle's `Contents/Frameworks`, where the app already looks.
2. Check `platform.rs`. Shortcuts already use Cmd there instead of Ctrl.
3. Sign and notarise the bundle.

The Mac build has not been tried yet.
