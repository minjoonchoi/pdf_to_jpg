# pdf_to_jpg

Rust CLI/GUI to convert PDF pages to JPEG images with high-quality rendering via PDFium. Ships with a helper script to bundle the PDFium native library next to the binary, and optional installer to add it to your PATH.

[한국어 문서(README.ko.md)](./README.ko.md)

## Features
- Convert all pages or selected pages (GUI thumbnail selection or CLI `--pages`); per-page rotation supported (applied to export)
- Control DPI (`--dpi`) and JPEG quality (`--quality`)
- Output naming prefix (`--prefix`); default is input filename + `_`
- Default output directory when `--out` is omitted: `<input_dir>/<input_stem>/`
- Bundling script fetches the correct PDFium for your OS/ARCH
- Optional installer updates `~/.zshrc` PATH (opt-in)

## GUI (no-arg launch)
- Launch the app without arguments to use the desktop UI.
- Header (fixed):
  - Left: [PDF icon] Choose PDF…, [Folder icon] Choose Output…
  - Right: When a file is selected, a red clear icon (✕) and the filename are shown (the whole icon+text area is clickable to clear)
- Thumbnails: one-line horizontal strip (pinned to the top inside each tile to avoid vertical jump on rotation); click to toggle selection
- Footer (fixed):
  - Left: Select All / Deselect All
  - Right: [Extract icon] Extract
- If no pages are selected, pressing Extract shows an alert and cancels extraction
- On success, the result directory is opened in the system file manager
- Drag-and-drop was removed for a cleaner, compact layout
- Preview: focused page preview above the strip; current rotation reflected; landscape preview is wider
- Keyboard shortcuts:
  - Left/Right Arrow: move focus prev/next
  - Up/Down Arrow: rotate focused page 90° left/right
  - Space: toggle selection on focused page
  - A: toggle Select All / Deselect All
  - Enter: extract selected pages
- Window: width 620px; height dynamically grows with preview/strip (max ~1200px)
- Styling: header/footer have no extra padding or borders; all controls share a unified height of 28px; thumbnails reduced to ~70% for better overview

## CLI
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

## Build and Bundle
```bash
# From repo root
./scripts/build
# Binary and native lib appear next to each other under target/<profile>/
```

## Install (optional)
```bash
./scripts/build --install
# Copies binary and lib to ~/.local/bin and adds PATH block to ~/.zshrc
source ~/.zshrc
```

Uninstall:
```bash
./scripts/build --uninstall
```

## How PDFium is found
At runtime, the app looks for PDFium in this order:
1. Next to the executable (bundled by the script)
2. `PDFIUM_LIB_PATH` environment variable (full path to lib)
3. System library paths (platform default name)

## Notes
- macOS Gatekeeper may quarantine downloaded libraries; if needed:
  `xattr -d com.apple.quarantine libpdfium.dylib`
- For cross-compiling, set `TARGET` env var before running the script.
