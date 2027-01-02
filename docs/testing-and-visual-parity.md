# Testing & Visual Parity Suite

`typst2word` validates correctness at three levels: Rust unit tests, structural IR/OpenXML invariant verification, and automated Typst-PDF vs. Word-PDF pixel/geometry visual parity testing.

---

## Red and black PDF overlay

On macOS, run `cargo overlay` from the repository or double-click [导出红黑对比.command](../scripts/导出红黑对比.command) in Finder. Choose a Typst source file to compile both versions, or select a Typst PDF and then a Word PDF or DOCX. The result opens automatically. The exporter saves a new `*-红黑对比.pdf` next to the first input and adds a number if a previous comparison exists.

The PDF comparison needs Python 3.9+ and the Swift toolchain in Xcode Command Line Tools. A `.typ` input also needs the Typst CLI. Automatically generating the DOCX uses Cargo in this checkout or an installed `typst2word`. DOCX rendering requires Microsoft Word and macOS permission to automate it. Providing both PDFs skips conversion and Word.

```bash
# Create the DOCX and both PDFs in a temporary directory.
cargo overlay "report.typ" --open

# Compare finished files and save to a new path.
cargo overlay "report.orig.pdf" "report.word.pdf" -o "overlay.pdf"

# Use an edited DOCX instead of regenerating it.
cargo overlay "report.typ" "edited.docx"
```

Each output sheet aligns the two paper rectangles at the top left without rescaling content. Its width and height are the larger dimensions of that pair. Extra pages remain visible in their original order. Typst ink appears black, Word ink extending beyond it appears red, and matching ink stays neutral. The comparison is a raster PDF at 288 dpi for ordinary paper sizes, with reduced resolution for large sheets. Use the originals for selectable text.

## 1. Workspace Unit Tests

Run fast pure-Rust unit tests across the core crates (including `WordLineBox` CJK metrics, `FirstFitBreaker` vs. `KnuthPlassBreaker` glue compensation, pagination policies, and equation 2-DoF box calibration):

```bash
cargo test --lib -p ir -p extract -p word-construct -p docx-writer -p typst2word
```

Verify WebAssembly target compilation (`wasm32-unknown-unknown`):

```bash
cargo check -p typst2word-wasm --target wasm32-unknown-unknown
```

### Pull request checks

[Conversion regressions](../.github/workflows/ci.yml) runs on pull requests and pushes to `main` and `master`. The macOS job tests the CLI, host library, WASM API and fixture catalog. The catalog checks text order through paragraphs, tables and lists, and validates field nesting, bookmark targets, footnotes and numbering. These checks run without launching Word.

```bash
cargo test --workspace --exclude visual-test --locked --features typst2word/host --no-fail-fast
cargo check --locked -p typst2word --lib --no-default-features --features host
cargo test --locked -p visual-test --no-default-features --lib
python3 -B -m unittest discover -s scripts/tests
```

The Web job builds the WASM bindings and tests the downloaded DOCX, edits during conversion, failed recompilation and worker recovery in headless Chrome. Local runs require Google Chrome, Node.js 24, the `wasm32-unknown-unknown` Rust target and a `wasm-bindgen-cli` version matching `Cargo.lock`.

```bash
bash scripts/build-wasm.sh web
cd web
npm ci
npm run check
npm test
npm run build
```

### Manual Word layout regression

[Word visual regression](../.github/workflows/word-visual.yml) runs only by manual dispatch on the default branch. Use a dedicated, signed-in Mac with the `self-hosted`, `macOS` and `word` labels. Restrict its runner group to this workflow on the trusted default branch. Never share it with pull request jobs. The job checks out the selected default-branch commit with read-only contents permission and builds the converter in a fresh target directory.

Install the Rust toolchain, Typst CLI, Python 3.9+, Xcode Command Line Tools, Times New Roman, SimSun and activated Microsoft Word. In the desktop session, grant the process running the check permission to control Word. Run the following locally from the checkout to confirm the setup before enabling the runner.

```bash
cargo build --locked -j 2 -p typst2word --bin typst2word
python3 -B scripts/check_word_layout.py --run-word --converter target/debug/typst2word
```

The [checker](../scripts/check_word_layout.py) compiles a three-page Typst sample, converts the same source to DOCX and exports a disposable copy through Word. The sample starts with English paragraphs. The last page has a fixed-height title and a page-filling frame containing Chinese text with tracking, Latin words and adjacent punctuation. The checker prints the output directory containing the source, DOCX, both PDFs and `report.json`. Use `--out-dir` to select a new directory. The workflow prints the report to the job log. Files in the runner's temporary directory can be removed when the job ends.

Page and line counts must match. Each line must have the same text after Unicode normalization and whitespace removal. Paper dimensions may vary by 0.5 pt. The allowed horizontal and vertical shifts are 3 pt and 6 pt. Adjacent line spacing may vary by 1 pt. The check also measures horizontal strokes that span over 60% of the page width. Their count must match and each edge must be within 2 pt. PDFKit measures the left and lower edges of each line's text selection from the top left of the sheet. The sample checks line advances using the difference between selection edges. Different fonts can have different descents. The check assumes unrotated, single-column pages with selectable text.

PDFKit can split a visual line at punctuation or a font change. The checker rejoins fragments with distinct, ordered character positions when their lower edges agree within 1 pt and 10% of their height. It leaves ambiguous fragments separate.

The `character_x` report compares the left edges of PDFKit character selections on matching lines. It gives the sample count, mean absolute error, nearest-rank 95th percentile and maximum in points. `absolute_delta_pt` uses page coordinates. `within_line_delta_pt` subtracts each line's horizontal shift before taking the absolute error. Every line must have a within-line 95th percentile of at most 4 pt and a maximum of at most 6 pt, even if the line breaks match.

To recheck exported PDFs without starting Word, run `python3 -B scripts/check_word_layout.py --compare typst.pdf word.pdf`. Check `character_x.status` for `complete`, `partial` or `unavailable` coverage. Ambiguous positions, including ligatures that expand to multiple letters, count as unmapped. Missing measurements appear as `null`. The fixed sample in `--run-word` requires full coverage of normalized non-whitespace characters. The `--compare` mode checks all measurable positions and continues the line and page checks even with incomplete coverage.

Exit status 0 means the comparison passed, 1 indicates layout differences and 2 signals an input or tool error. On pull requests the macOS job tests that synthetic PDFs fail with either a 2 pt line spacing change or increased tracking that preserves line breaks.

---

## 2. Visual Parity Harness (`crates/visual-test`)

`crates/visual-test` is a single-variable (`margin: 10pt`) Typst-to-Word IR, OpenXML, and pixel-diff regression harness paired with an optional native macOS desktop inspection studio (`gpui-kit`).

### Four-Stage Pipeline

1. **Stage 1 — Parallel Compile (`runner/compile.rs`)**: Compiles all discovered `suites/**/*.typ` cases on a 16 MiB-stack Rayon pool to produce reference Typst PDFs, `DocumentIr`, `WordDocument`, and `.docx` packages, then runs deterministic IR & OpenXML assertions (`verify.rs`).
2. **Stage 2 — Silent macOS Word Batch Export (`runner/word_batch.rs`, `runner/word_applescript.rs`)**: Merges compatible cases into Multi-Section Mega-Documents staged inside Microsoft Word's App Sandbox temporary directory (`~/Library/Containers/com.microsoft.Word/Data/tmp/...`), invokes Word in the background with alerts suppressed (`display alerts = alerts none`, no focus steal), exports to PDF, and splits pages back per case with automatic bisect fallback.
3. **Stage 3 — Swift PDF & CoreGraphics Inspection (`tools/pdf_lab_inspector.swift`, `runner/inspector.rs`)**: Uses macOS `PDFKit` and `CoreGraphics` to slice pages, measure ink bounding boxes, compute pixel/IoU visual overlap, and generate side-by-side diff artifacts.
4. **Stage 4 — Classification & Reporting (`runner/report.rs`)**: Classifies each case as `Pass`, `Drift`, or `Fail` and emits `report.json` and `SUMMARY.md`.

### Test Suite Organization (`crates/visual-test/suites/`)

- `01_model/` — Headings, paragraphs, lists, enums, terms, tables, figures, quotes, footnotes, outlines, citations, references, links
- `02_text/` — Text styling, raw code, smallcaps, sub/super, underline/strike/overline/highlight, smartquotes, linebreaks
- `03_math/` — Equations, fractions/binomials, roots, scripts, matrices, cases, delimiters, accents, operators, `comprehensive_gauntlet.typ` (362 equations)
- `04_symbols/` — `sym.*` and `emoji.*`
- `05_layout/` — Page margins/dimensions/headers/footers, pagebreak, columns, grid, stack, block, box, pad, align, place, transforms
- `06_visualize/` — Rect, square, circle, ellipse, line, polygon, curve, image, color/gradient
- `90_compositions/` — Multi-element real-world regression cases
- `99_packages/cetz/` — CeTZ vector canvas to Word DrawingML group mapping

### CLI & Studio Usage

```bash
# Verify IR & OpenXML invariants across all cases without launching Microsoft Word
cargo run -p visual-test --bin visual-test-cli --no-default-features -- --skip-word

# Run a specific suite silently through Microsoft Word on macOS
cargo run -p visual-test --bin visual-test-cli --no-default-features -- --suite 05_layout/page/margins.typ

# Run a single case with a fresh Word instance
cargo run -p visual-test --bin visual-test-cli --no-default-features -- --case margin_uniform_10pt --fresh-word

# Launch the native macOS 3-column visual inspection studio
cargo run -p visual-test --bin visual-test-gui
```
