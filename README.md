# pdf_to_jpg

Rust CLI to convert PDF pages to JPEG images, with high-quality rendering via PDFium. Ships with a helper script to bundle the PDFium native library next to the binary, and optional installer to add it to your PATH.

[한국어 문서(README.ko.md)](./README.ko.md)

## Features
- Convert all pages or selected pages (e.g., `--pages 1,3,5-7`)
- Control DPI (`--dpi`) and JPEG quality (`--quality`)
- Output naming prefix (`--prefix`), default is input filename + `_`
- Default output directory when `--out` is omitted: `<input_dir>/<input_stem>/`
- Bundling script fetches the correct PDFium for your OS/ARCH
- Optional installer updates `~/.zshrc` PATH (opt-in)

## Prerequisites
- Rust toolchain (stable)
- macOS / Linux / Windows (PDFium bundles supported via script)

## Build and Bundle
```bash
# From repo root
./scripts/build
# Binary and native lib appear next to each other under target/<profile>/
```

## Install (optional)
```bash
./scripts/build --install
# This copies binary and lib to ~/.local/bin and adds PATH block to ~/.zshrc
# Open a new terminal or:
source ~/.zshrc
```

Uninstall:
```bash
./scripts/build --uninstall
```

## Usage
```bash
# Convert all pages, default output directory next to input
pdf_to_jpg /path/to/doc.pdf

# Convert specific pages, specify output dir
pdf_to_jpg /path/to/doc.pdf --pages 1,3,5-7 --out ./out

# Control DPI and quality
pdf_to_jpg /path/to/doc.pdf --dpi 200 --quality 90

# Custom filename prefix
pdf_to_jpg /path/to/doc.pdf --prefix thumb_
```

Result filenames follow: `<prefix><page_number_4digits>.jpg`.

## How PDFium is found
At runtime, the app looks for PDFium in this order:
1. Next to the executable (bundled by the script)
2. `PDFIUM_LIB_PATH` environment variable (full path to lib)
3. System library paths (platform default name)

## Notes
- macOS Gatekeeper may quarantine downloaded libraries; if needed:
  `xattr -d com.apple.quarantine libpdfium.dylib`
- For cross-compiling, set `TARGET` env var before running the script.
