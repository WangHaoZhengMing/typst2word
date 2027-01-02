#!/usr/bin/env python3
"""Check single-column PDF line layout on macOS. Only --run-word starts Word."""

import argparse
import json
import math
from pathlib import Path
import subprocess
import sys
import tempfile
import unicodedata


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = """#set page(width: 432pt, height: 576pt, margin: 54pt)
#set text(font: "Times New Roman", size: 12pt, hyphenate: false)
#set par(leading: 8pt, justify: false)

Our first paragraph wraps across several lines of the same width.
Changes in character spacing can move a word to the next line.
The final sentence gives the paragraph a distinctive last line.

#pagebreak()
The second sheet starts with a new paragraph.
The top margin and the distance between lines should remain stable
after a page break. This is the end of the English sample.

#pagebreak()
#set text(font: ("Times New Roman", "SimSun"), lang: "zh", tracking: 0.18pt,
  top-edge: 0.88em, bottom-edge: -0.12em)
#set par(justify: true, leading: 11.4pt, spacing: 11.4pt)
#block(width: 100%, height: 35pt, below: 0pt)[
  #align(center + horizon, text(18pt)[中文排版检查])
]
#block(width: 100%, above: 0pt, inset: 6pt, stroke: 0.65pt, breakable: true)[
  图书馆每天记录入馆人数，并按楼层统计空余座位。自习室开放后，读者可以通过手机查看座位编号、预约时段和使用说明。
  工作人员在闭馆前复核当天的数据，随后更新第二天的开放时间，方便读者提前安排学习计划。

  请在 App 中选择“预约”，再确认 RFID 卡号。

  校对《借阅规则》，（《总则》）见附录。

  款号A与B对应1号架和2号架。

  #text(cjk-latin-spacing: none)[款号A与B对应1号架和2号架。]
  #v(1fr)
]
"""

READER = Path(__file__).with_name("read_word_layout.swift")
RULE_TOLERANCE_PT = 2.0
LIMITS_PT = {"width": 0.5, "height": 0.5, "x": 3.0, "y": 6.0, "line_spacing": 1.0}
WITHIN_LINE_LIMITS_PT = {"p95": 4.0, "max": 6.0}


def normalized(text):
    # PDFKit may insert spaces between runs or expand ligatures in just one file.
    return "".join(unicodedata.normalize("NFKC", text).split())


def visual_lines(fragments):
    """Reassemble separate PDFKit selections on one single-column visual line."""
    rows = []
    for part in sorted(fragments, key=lambda item: item["y"]):
        # Mixed fonts can give adjacent selections slightly different descents.
        if rows:
            first = rows[-1][0]
            tolerance = min(1.0, first["height"] / 10, part["height"] / 10)
            if part["y"] - first["y"] <= tolerance:
                rows[-1].append(part)
                continue
        rows.append([part])
    result = []
    for row in rows:
        row.sort(key=lambda item: item["x"])
        # Keep ambiguous or overlapping runs separate so a wrap cannot vanish.
        if (len(row) == 1 or any(not r.get("char_x") or None in r["char_x"] for r in row)
                or any(max(a["char_x"]) >= b["x"] for a, b in zip(row, row[1:]))):
            result.extend(row)
        else:
            result.append({"text": "".join(r["text"] for r in row), "x": row[0]["x"],
                           "y": max(r["y"] for r in row),
                           "char_x": [x for r in row for x in r["char_x"]]})
    return result


def character_positions(line):
    """Align PDFKit scalar positions with normalized non-whitespace text."""
    raw = "".join(line["text"].split())
    positions = line.get("char_x") or []
    if len(positions) != len(raw):
        return None
    chars, result = [], []
    for i, (char, x) in enumerate(zip(raw, positions)):
        unit = normalized(char)
        chars.append(unit)
        # A single ligature cannot supply a separate x for each letter.
        # PDFKit may also return identical bounds for a multi-character glyph.
        shared = (i and positions[i - 1] == x) or (i + 1 < len(raw) and positions[i + 1] == x)
        if len(unit) != 1 or x is None or not math.isfinite(x) or shared:
            result.extend([None] * len(unit))
        else:
            result.append(x)
    if "".join(chars) != normalized(line["text"]):
        return None  # Normalization combined characters across a boundary.
    return result


def error_stats(errors):
    if not errors:
        return {"mean": None, "p95": None, "max": None}
    ordered = sorted(errors)
    return {"mean": sum(ordered) / len(ordered),
            "p95": ordered[math.ceil(len(ordered) * 0.95) - 1], "max": ordered[-1]}


def compare(expected, actual, *, require_character_x=False):
    failures = []
    maxima = dict.fromkeys(LIMITS_PT, 0.0)
    absolute, relative = [], []
    total = sum(len(normalized(line["text"])) for page in expected for line in page["lines"])

    def measure(where, metric, left, right):
        error = abs(left - right)
        maxima[metric] = max(maxima[metric], error)
        if error > LIMITS_PT[metric]:
            failures.append(f"{where} {metric} differs by {error:.3f} pt")

    if len(expected) != len(actual):
        failures.append(f"Page count changed from {len(expected)} to {len(actual)}")
    if not expected:
        failures.append("Empty reference")
    for page_no, (ref, word) in enumerate(zip(expected, actual), 1):
        where = f"Page {page_no}"
        for key in ("width", "height"):
            measure(where, key, ref[key], word[key])
        edges_a, edges_b = ref.get("rules", []), word.get("rules", [])
        if len(edges_a) != len(edges_b):
            failures.append(f"{where} horizontal rule count changed")
        for i, (left, right) in enumerate(zip(edges_a, edges_b), 1):
            if abs(left - right) > RULE_TOLERANCE_PT:
                failures.append(f"{where} horizontal rule {i} moved {abs(left - right):.2f} pt")
        a, b = ref["lines"], word["lines"]
        if not a or not b:
            failures.append(f"{where} has no extractable text in at least one PDF")
        if len(a) != len(b):
            failures.append(f"{where} line count changed from {len(a)} to {len(b)}")
        for i, (left, right) in enumerate(zip(a, b)):
            line = f"{where} line {i + 1}"
            if normalized(left["text"]) != normalized(right["text"]):
                failures.append(f"{line} text or wrapping changed")
            else:
                xs, ys = character_positions(left), character_positions(right)
                if xs is not None and ys is not None:
                    shift = right["x"] - left["x"]
                    deltas = [y - x for x, y in zip(xs, ys) if x is not None and y is not None]
                    absolute.extend(abs(d) for d in deltas)
                    offsets = [abs(d - shift) for d in deltas]
                    relative.extend(offsets)
                    stats = error_stats(offsets)
                    for metric, limit in WITHIN_LINE_LIMITS_PT.items():
                        if offsets and stats[metric] > limit:
                            failures.append(f"{line} within-line x {metric} differs by {stats[metric]:.3f} pt")
            for key in ("x", "y"):
                measure(line, key, left[key], right[key])
            if i:
                measure(line, "line_spacing", left["y"] - a[i - 1]["y"], right["y"] - b[i - 1]["y"])
    status = "unavailable" if not absolute else "complete" if len(absolute) == total else "partial"
    if require_character_x and status != "complete":
        failures.append(f"Character mapping {status} ({len(absolute)}/{total} reference characters)")
    return {
        "reference_pages": len(expected), "word_pages": len(actual),
        "reference_lines": [len(p["lines"]) for p in expected],
        "word_lines": [len(p["lines"]) for p in actual],
        "limits_pt": LIMITS_PT, "max_delta_pt": maxima, "failures": failures,
        "character_x": {
            "status": status, "samples": len(absolute), "reference_characters": total,
            "unmapped": total - len(absolute), "absolute_delta_pt": error_stats(absolute),
            "within_line_delta_pt": error_stats(relative),
            "per_line_limits_pt": WITHIN_LINE_LIMITS_PT,
        },
    }


def render(directory, converter):
    sys.path.insert(0, str(ROOT / ".agents/skills/compare-diff-and-fix/scripts"))
    from visual_compare import export_docx_to_pdf_via_word

    source, docx = directory / "fixture.typ", directory / "fixture.docx"
    reference, actual = directory / "typst.pdf", directory / "word.pdf"
    source.write_text(FIXTURE, encoding="utf-8")
    fonts = subprocess.check_output(["typst", "fonts"], text=True, timeout=60)
    for family in ("Times New Roman", "SimSun"):
        if family not in fonts.splitlines():
            raise RuntimeError(f"Install {family} for the Word layout check")
    subprocess.run(["typst", "compile", "--jobs", "2", source, reference], check=True, timeout=120)
    subprocess.run([converter, source, docx, "--embed-fonts=none"], check=True, timeout=120)
    export_docx_to_pdf_via_word(docx, actual)
    return reference, actual


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--compare", type=Path, nargs=2, metavar=("TYPST_PDF", "WORD_PDF"))
    mode.add_argument("--run-word", action="store_true", help="Build and export the fixed fixture")
    parser.add_argument("--converter", type=Path, default=ROOT / "target/debug/typst2word")
    parser.add_argument("--out-dir", type=Path, help="New directory for the report and generated files")
    args = parser.parse_args()
    try:
        directory = args.out_dir
        if directory:
            directory = directory.resolve()
            directory.mkdir(parents=True, exist_ok=False)
        elif args.run_word:
            directory = Path(tempfile.mkdtemp(prefix="word-layout-"))
        if directory:
            print(f"Evidence directory: {directory}", flush=True)
        paths = render(directory, args.converter) if args.run_word else args.compare
        data = subprocess.check_output(["swift", READER, *paths], text=True, timeout=120)
        reference, actual = json.loads(data)
        for page in reference + actual:
            page["lines"] = visual_lines(page["lines"])
        report = compare(reference, actual, require_character_x=args.run_word)
        if args.run_word and (len(reference) != 3 or any(len(p["lines"]) < 2 for p in reference)):
            report["failures"].append("The fixture must wrap on all three pages")
        if args.run_word and len(reference[-1]["rules"]) != 2:
            report["failures"].append("Expected the top and bottom edges of the Chinese frame")
        output = json.dumps(report, indent=2) + "\n"
        if directory:
            (directory / "report.json").write_text(output, encoding="utf-8")
        print(output, end="")
        return 1 if report["failures"] else 0
    except (OSError, subprocess.SubprocessError, RuntimeError, ValueError) as exc:
        print(f"Word layout check failed: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
