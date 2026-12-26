---
name: docx-ooxml-inspect
description: >-
  Inspect generated `.docx` OOXML structure, paragraph spacing, character
  tracking, table column widths, borders, sections, page numbering, headers,
  footers, and DrawingML summaries using the bundled `ooxml-typst` converter.
  Use this skill whenever debugging `.docx` layout/formatting issues or
  diffing two `.docx` outputs instead of writing ad-hoc XML parsing scripts.
---

# `.docx` OOXML Inspector (`ooxml-typst`)

Convert `.docx` XML parts (`word/document.xml`, `header*.xml`, `footer*.xml`) into concise, readable Typst-style DSL (`#p(...)`, `#tbl(...)`, `#r(...)`, `sect: (...)`) via [inspect_docx.py](./scripts/inspect_docx.py) and the bundled binary [ooxml-typst](./bin/ooxml-typst).

By default, bulky `#xml('<w:drawing>...')` and `#xml('<m:oMath>...')` blocks are collapsed into single-line summaries (`#drawing(/* ... */)`, `#omath(/* ... */)`) so files fit cleanly in context and search outputs.

## Commands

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
- **Note on non-content parts**: `ooxml-typst` converts body/header/footer flow (`document.xml`, `header*.xml`, `footer*.xml`); inspect `styles.xml` or `settings.xml` directly if debugging document-wide compatibility flags or named style definitions.
