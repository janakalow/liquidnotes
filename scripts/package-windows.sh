#!/bin/sh
# Cross-compile for Windows, and put the app and PDFium in an installer and in
# a zip. Needs wixl for the installer.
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
cp crates/core/reed-solomon-LICENSE.txt "$out/licenses/reed-solomon-simd.txt"
cp dist/pdfium/licenses/* "$out/licenses/"
(cd dist && rm -f LiquidNote-windows.zip && python3 -m zipfile -c LiquidNote-windows.zip LiquidNote)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
python3 scripts/windows-installer.py "$out" "$version" > dist/LiquidNote.wxs
rm -f dist/LiquidNote-*.msi
wixl --arch x64 -o "dist/LiquidNote-$version.msi" dist/LiquidNote.wxs
# Some mail and chat programs refuse to pass on an .msi by itself.
(cd dist && rm -f LiquidNote-*-installer.zip &&
    python3 -m zipfile -c "LiquidNote-$version-installer.zip" "LiquidNote-$version.msi")
ls -l dist/LiquidNote-*-installer.zip dist/LiquidNote-windows.zip
