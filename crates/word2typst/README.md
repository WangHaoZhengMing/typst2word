# `word2typst`

LLM-assisted Word (`.docx`) to Typst converter.

Instead of chasing brittle 100% deterministic pixel fidelity, `word2typst` extracts high-signal structural, typographic, and hidden-object information from `.docx` files and emits a ready-to-use **Context Bundle** for Typst and LLMs:

```text
<out_dir>/
├── draft.typ          # Clean, idiomatic, compilable Typst draft with @w2t-todo anchors
├── context.md         # Compact Markdown briefing (page setup, resolved styles, pseudo-headings, hints, comments, fallback data)
├── style_spec.json    # Complete machine-readable IR
└── assets/            # Extracted media files (fig-01.png, draw-01.svg, ...)
```

## Architecture

Layered single-crate pipeline with strict one-way dependencies:

```text
core/    (errors, units, color math, typography tables)
  ▲
ir/      (strongly-typed Document IR, MathNode AST, DrawingScene IR — zero XML/ZIP deps)
  ▲
ooxml/   (DocxPackage, .rels, XML helpers, ThemeInfo, StyleResolver, Numbering)
  ▲
parse/   (OOXML XML -> raw IR extractors)
  ▲
analyze/ (IR normalization, table classification/hints, DesignSystem, heuristics, diagnostics)
  ▲
emit/    (DrawingScene -> SVG, MathNode/Document -> Typst, context.md & style_spec.json)
```

## Key Capabilities

- **Full OOXML Style Inheritance Resolver**: Resolves `docDefaults -> Normal -> basedOn -> pPr/rPr`, theme colors (`themeColor` + `themeTint`/`themeShade`), theme fonts (Latin + East Asian), and `numbering.xml` lists.
- **Clean Diff-Based Typst Emission**: Infers dominant body typography for top-level `#set page` / `#set text` / `#set par` / `#show heading` rules and only emits local inline styling when deviating from defaults.
- **OMML AST → Idiomatic Typst Math**: Parses OMML into a format-agnostic `MathNode` AST before emitting clean Typst math (`b^2`, `sum_(i = 1)^n x_i`, `cases(row1, row2)`, fractions, radicals, matrices, and safe CJK/symbol quoting).
- **Rich Tables → Typst Tables**: Extracts `tblGrid` widths (`fr` vs `pt`), `gridSpan` (`colspan`), `vMerge` (`rowspan`), repeating `table.header(...)`, per-column alignments, `tblCellMar`/`tcMar` insets, table/cell borders, academic three-line tables (`table.hline(stroke: ...)`), and 1x1 styled container tables → `#block(...)`.
- **DrawingML Vector IR (`DrawingScene`) → SVG (`assets/draw-NN.svg`)**: Parses Word shapes (`wps:wsp`), shape groups (`wpg:wgp`), custom paths (`custGeom`), preset geometries (`prstGeom`), gradients, dashes, arrowheads, embedded group images, and shape text labels into a pure vector scene IR before SVG rendering (and prefers native `asvg:svgBlip` over raster fallbacks).
- **Hidden Object Extraction**: Mines text/data from `w:txbxContent` textboxes, SmartArt (`diagrams/data*.xml`), embedded Charts (`charts/chart*.xml`), footnotes/endnotes, review comments, and Track Changes (`w:ins` accepted, `w:del` omitted & reported), while deduplicating `mc:AlternateContent`.

## Usage

Run standalone (without touching the parent workspace):

```bash
cargo run --manifest-path crates/word2typst/Cargo.toml -- input.docx -o out_dir
```

CLI options:

- `-o, --out <dir>`: Output bundle directory (default: `<input_stem>_typst`)
- `--stdout-typ`: Print `draft.typ` directly to stdout (does not write files)
- `--stdout-context`: Print `context.md` directly to stdout (does not write files)
- `--stdout-json`: Print `style_spec.json` directly to stdout (does not write files)
- `--no-assets` / `--no-context` / `--no-json`: Omit optional outputs

## Library API

```rust
use std::path::Path;
use word2typst::{ConvertOptions, W2tResult, convert_docx_path};

fn run() -> W2tResult<()> {
    let bundle = convert_docx_path(Path::new("input.docx"))?;
    bundle.write_to_dir(Path::new("out_dir"), &ConvertOptions::default())?;
    Ok(())
}
```
