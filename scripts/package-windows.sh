#!/bin/sh
# Cross-compile for Windows and zip the app together with PDFium.
set -eu
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-gnu
out=dist/LiquidNote
cargo build --release --target "$target"
rm -rf "$out"
mkdir -p "$out/licenses" dist/pdfium
if [ ! -f dist/pdfium/bin/pdfium.dll ]; then
    curl -fsSL https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-win-x64.tgz |
        tar xz -C dist/pdfium
fi
cp "target/$target/release/liquidnote.exe" "$out/LiquidNote.exe"
cp dist/pdfium/bin/pdfium.dll "$out/"
cp dist/pdfium/LICENSE "$out/licenses/pdfium-binaries.txt"
cp crates/app/assets/Ubuntu-LICENCE.txt "$out/licenses/Ubuntu-font.txt"
cp dist/pdfium/licenses/* "$out/licenses/"
(cd dist && rm -f LiquidNote-windows.zip && python3 -m zipfile -c LiquidNote-windows.zip LiquidNote)
ls -l dist/LiquidNote-windows.zip
