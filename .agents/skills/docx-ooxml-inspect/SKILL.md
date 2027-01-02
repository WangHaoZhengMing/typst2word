---
name: docx-ooxml-inspect
description: >-
  Inspect generated DOCX layout and compare OOXML for typst2word. Use for
  tracing inherited paragraph, run and table styles, pagination, fonts,
  spacing, section numbering, headers, footers and DrawingML, or checking
  actual line spacing and font substitutions against a matching Word PDF.
---

# DOCX layout inspector

For a page-by-page comparison of Typst and Word, use the [visual comparison workflow](../compare-diff-and-fix/SKILL.md). Its Word-exported PDF can also supply the measurements for `effective --pdf`.

## Trace effective styles first

Run `effective` with Python 3.10+ for a read-only report. It prefers the workspace [Rust resolver](../../../crates/ooxml-typst/src/styles/mod.rs). Use `--engine rust` to require it or `--engine python` for the standard-library reader without invoking Cargo. The default `auto` warns and uses Python if the Rust tool is unavailable. Errors reading the document are reported directly.

The first call to `effective`, `dump` or `diff` may build the native executable with `cargo build --locked -p ooxml-typst --bin ooxml-typst`. The [locator](scripts/ooxml_binary.py) checks `OOXML_TYPST_BIN` first when explicitly set. Otherwise it checks current workspace builds and rebuilds missing or outdated code. Outside a checkout or without Cargo, it checks PATH and the legacy skill-local binary. Legacy binaries can still serve `dump` and `diff` without supporting `effective`.

```bash
inspect=.agents/skills/docx-ooxml-inspect/scripts/inspect_docx.py
python3 "$inspect" effective report.docx --style Heading1 --only keepNext,keepLines,cantSplit
python3 "$inspect" effective report.docx --table 1 --only margin,rowHeight,gridCol,cellWidth
python3 "$inspect" effective report.docx --grep '指导教师' --only before,after,lineRule,line
python3 "$inspect" effective report.docx --paragraph 10 --runs --only font,sz,spacing
python3 "$inspect" effective report.docx --part footer1 --json
python3 "$inspect" effective report.docx --grep '^随着智慧城市' --only font,sz,line,lineRule --pdf report.word.pdf
```

- Combine filters to narrow the result. Paragraph and table numbers start at 1 within each part and include nested content. `--style` uses the paragraph style ID. `--grep` matches text across runs. `--part all-hf` checks all numbered headers and footers.
- Follow `basedOn` from the base style to the selected style. Values include the winning source. For example, `keepNext=false [direct pPr ← true @ paragraph style Heading1]` means an explicit override. Check `cantSplit` separately on the row. `implicit` identifies a fallback for an omitted property.
- The default text report samples up to three distinct run formats. Use `--runs` for every run or `--json` for complete values, sources, overrides, paragraph marks and warnings. Omit `--only` to see all supported properties. A missing style or cycle produces a warning and a partial result.
- `lineRule=auto` gives a multiple of Word's single line. `exact` and `atLeast` give a fixed or minimum line box. `before` and `after` describe the paragraph settings before adjacent spacing collapses. `gridCol` reports nominal grid widths and `cellWidth` reports the preferred width. Table conditions use geometry, band sizes and `tblLook`.
- Fonts are resolved per script slot, including theme mappings. `altName` is a declared alternative. To check rendered fonts and within-page baseline distances, pass the matching Word-exported PDF with `--pdf` using Python with `pdfplumber` installed. Measurements require a unique text match. Repeated or missing text and single lines can leave measurements unavailable. Treat suspected font substitutions as leads for verification.

## Inspect the XML structure

Convert `.docx` XML parts (`word/document.xml`, `header*.xml`, `footer*.xml`) into concise, readable Typst-style DSL (`#p(...)`, `#tbl(...)`, `#r(...)`, `sect: (...)`) via [inspect_docx.py](./scripts/inspect_docx.py) and the [ooxml-typst crate](../../../crates/ooxml-typst/README.md).

By default, bulky `#xml('<w:drawing>...')` and `#xml('<m:oMath>...')` blocks are collapsed into single-line summaries (`#drawing(/* ... */)`, `#omath(/* ... */)`) so files fit cleanly in context and search outputs.

### Commands

Run from the repo root (or pass full path to [inspect_docx.py](./scripts/inspect_docx.py)):

1. **Summarize sections, page numbering, and header/footer links**:
   ```bash
   python3 .agents/skills/docx-ooxml-inspect/scripts/inspect_docx.py sections path/to/file.docx
   ```

2. **Search specific paragraphs, tables, or bookmarks in DSL**:
   ```bash
   python3 .agents/skills/docx-ooxml-inspect/scripts/inspect_docx.py dump path/to/file.docx --grep "表 2.1" -C 6
   ```

3. **Dump full readable DSL to a scratch file for `read_file` inspection**:
   ```bash
   python3 .agents/skills/docx-ooxml-inspect/scripts/inspect_docx.py dump path/to/file.docx -o /tmp/out.otml
   ```
   - Add `--part header1` or `--part all-hf` to inspect running headers/footers.
   - Add `--full-raw` only when inspecting exact raw DrawingML/OMML attributes inside `#xml('...')`.
   - Add `--no-sugar --hex-colors` for strict explicit `#p`/`#r` property dumps.

4. **Diff two `.docx` builds semantically**:
   ```bash
   python3 .agents/skills/docx-ooxml-inspect/scripts/inspect_docx.py diff old.docx new.docx --part document
   python3 .agents/skills/docx-ooxml-inspect/scripts/inspect_docx.py diff old.docx new.docx --part all-hf
   ```

5. **List all XML parts inside a `.docx`**:
   ```bash
   python3 .agents/skills/docx-ooxml-inspect/scripts/inspect_docx.py parts path/to/file.docx
   ```

## Tips for Debugging `typst2word`

- **Paragraph spacing & line height**: Look at `#p(before: ..., after: ..., line: ...)` — values in `pt` are exact multiples of `1pt`/`0.5pt`; `dxa` indicates fractional twips (`20 dxa = 1pt`), and `x` indicates `auto` line multiplier (`1.0x = 240 dxa`).
- **Character tracking & punctuation compression**: Look at `#r(..., spacing: -65dxa)` or positive `spacing: ...`.
- **Tables**: Look at `#tbl(cols: (...))`, `#row(header: true, height: ...)`, and `#cell(padding: (...), borders: (...))`.
- **Floating shapes / textboxes**: Collapsed `#drawing(/* anchor behind=... rel=(...) pos=(x,y) size=(w,h) tables=N text="..." */)` shows exact page coordinates (`pt`), Z-order (`behind`), and embedded text without flooding output; pass `--full-raw --grep "<text>"` if you need inner `<wps:txbx>` XML.
- **Note on non-content parts**: `ooxml-typst` converts body/header/footer flow (`document.xml`, `header*.xml`, `footer*.xml`); use `effective` for style inheritance and inspect `settings.xml` directly for compatibility flags.
