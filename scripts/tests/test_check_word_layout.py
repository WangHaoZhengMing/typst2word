"""Tests for the Word regression gate. No Word, Typst or converter required."""

from copy import deepcopy
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import check_word_layout as layout


PAGE = {
    "width": 300, "height": 400,
    "lines": [{"text": "Alpha beta", "x": 20, "y": 30},
              {"text": "gamma", "x": 20, "y": 50}],
}


class LayoutTest(unittest.TestCase):
    def test_single_line_split_by_pdfkit_preserves_positions_and_wraps(self):
        left = {"text": "中 ", "x": 10, "y": 30, "height": 12, "char_x": [10]}
        right = dict(left, text="OK", x=25, y=29.1, char_x=[25, 33])
        tail = dict(left, text="。", x=40, y=50, char_x=[40])
        lines = layout.visual_lines([right, tail, left])
        self.assertEqual([r["text"] for r in lines], ["中 OK", "。"])
        self.assertEqual(lines[0]["char_x"], [10, 25, 33])
        self.assertEqual(lines[0]["y"], 30)
        self.assertEqual(len(layout.visual_lines([left, dict(right, x=10)])), 2)
        self.assertEqual(len(layout.visual_lines([left, dict(right, char_x=None)])), 2)

    def test_translation_and_internal_drift_are_measured_separately(self):
        line = {"text": "Ａ，B", "x": 10, "y": 35, "char_x": [10, 20, 30]}
        ref = [dict(PAGE, lines=[line])]
        actual = [dict(PAGE, lines=[dict(line, text="A, B", x=12, char_x=[12, 22, 32])])]
        report = layout.compare(ref, actual, require_character_x=True)
        self.assertFalse(report["failures"])
        stats = report["character_x"]
        self.assertEqual(stats["status"], "complete")
        self.assertEqual(stats["samples"], 3)
        self.assertEqual(stats["absolute_delta_pt"], {"mean": 2, "p95": 2, "max": 2})
        self.assertEqual(stats["within_line_delta_pt"]["max"], 0)

    def test_one_bad_line_cannot_be_hidden_by_the_document_average(self):
        line = {"text": "A" * 40, "x": 10, "y": 35, "char_x": list(range(10, 410, 10))}
        ref = [dict(PAGE, lines=[line] * 20)]
        for shift, count, metric in [(4, 3, None), (4.1, 3, "p95"), (6, 1, None), (6.1, 1, "max")]:
            with self.subTest(shift=shift, count=count):
                actual = [dict(PAGE, lines=[line] * 19 + [deepcopy(line)])]
                for i in range(10, 10 + count):
                    actual[0]["lines"][-1]["char_x"][i] += shift
                failures = layout.compare(ref, actual)["failures"]
                if metric:
                    self.assertIn(f"line 20 within-line x {metric}", failures[0])
                else:
                    self.assertFalse(failures)

    def test_uncertain_positions_are_not_reported_as_zero_error(self):
        empty = layout.compare([PAGE], [PAGE])["character_x"]
        self.assertEqual(empty["status"], "unavailable")
        self.assertIsNone(empty["absolute_delta_pt"]["mean"])
        lhs = {"text": "ﬁt", "x": 20, "y": 30, "char_x": [20, 32]}
        rhs = {"text": "fit", "x": 20, "y": 30, "char_x": [20, 26, 33]}
        pair = [dict(PAGE, lines=[lhs])], [dict(PAGE, lines=[rhs])]
        result = layout.compare(*pair)
        self.assertFalse(result["failures"])
        self.assertEqual(result["character_x"]["status"], "partial")
        self.assertEqual(result["character_x"]["unmapped"], 2)
        self.assertEqual(result["character_x"]["absolute_delta_pt"]["mean"], 1)
        self.assertTrue(layout.compare(*pair, require_character_x=True)["failures"])

    def test_missing_page_or_text_cannot_pass(self):
        for ref, word in [([], []), ([PAGE, PAGE], [PAGE]), ([PAGE], [dict(PAGE, lines=[])]),
                          ([PAGE], [dict(PAGE, lines=PAGE["lines"][:1])])]:
            with self.subTest(ref=ref, word=word):
                self.assertTrue(layout.compare(ref, word)["failures"])

    def test_wrap_changed_with_same_page_and_line_counts(self):
        word = deepcopy(PAGE)
        word["lines"][0]["text"] = "Alpha"
        word["lines"][1]["text"] = "beta gamma"
        self.assertEqual(len(layout.compare([PAGE], [word])["failures"]), 2)

    def test_a_short_frame_cannot_pass_even_if_the_text_is_identical(self):
        ref = [dict(PAGE, rules=[20, 380])]
        for rules in ([20, 320], [20], []):
            self.assertTrue(layout.compare(ref, [dict(PAGE, rules=rules)])["failures"])
        self.assertFalse(layout.compare(ref, [dict(PAGE, rules=[20, 379])])["failures"])

    def test_each_limit_is_inclusive(self):
        for key, tolerance in layout.LIMITS_PT.items():
            for extra in (0.0, 0.01):
                with self.subTest(key=key, extra=extra):
                    word = deepcopy(PAGE)
                    if key in ("width", "height"):
                        word[key] += tolerance + extra
                    elif key == "line_spacing":
                        word["lines"][1]["y"] += tolerance + extra
                    else:
                        for line in word["lines"]:
                            line[key] += tolerance + extra
                    failures = layout.compare([PAGE], [word])["failures"]
                    self.assertEqual(bool(failures), extra > 0)


def write_pdf(path, spacing, tracking=0):
    """Write one page of selectable Helvetica with a known baseline distance."""
    content = f"BT /F1 12 Tf {tracking} Tc 20 370 Td (Alpha beta) Tj 0 -{spacing} Td (gamma) Tj ET\n"
    objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] "
        "/Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        f"<< /Length {len(content)} >>\nstream\n{content}endstream",
    ]
    data = "%PDF-1.4\n"
    offsets = []
    for i, obj in enumerate(objects, 1):
        offsets.append(len(data))
        data += f"{i} 0 obj\n{obj}\nendobj\n"
    xref = len(data)
    data += "xref\n0 6\n0000000000 65535 f \n"
    data += "".join(f"{offset:010d} 00000 n \n" for offset in offsets)
    data += f"trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    path.write_bytes(data.encode("ascii"))


@unittest.skipUnless(sys.platform == "darwin", "requires macOS PDFKit")
class PDFKitTest(unittest.TestCase):
    def test_tracking_change_fails_with_unchanged_wrapping(self):
        with tempfile.TemporaryDirectory() as folder:
            ref, word = Path(folder) / "ref.pdf", Path(folder) / "word.pdf"
            write_pdf(ref, 20)
            write_pdf(word, 20, tracking=1)
            result = subprocess.run(
                [sys.executable, "-B", layout.__file__, "--compare", ref, word],
                text=True, capture_output=True,
            )
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            report = json.loads(result.stdout)
            self.assertEqual(report["reference_lines"], report["word_lines"])
            self.assertTrue(all("within-line x" in f for f in report["failures"]))
            self.assertEqual(report["character_x"]["samples"], 14)
            # Nine intervals precede the last letter. PDFKit can assign half
            # of the added space to either neighbouring selection.
            self.assertAlmostEqual(report["character_x"]["within_line_delta_pt"]["max"], 9, delta=0.51)

    def test_cli_measures_real_pdf_and_rejects_two_point_drift(self):
        self.assertIsNotNone(shutil.which("swift"))
        with tempfile.TemporaryDirectory() as folder:
            reference = Path(folder) / "reference.pdf"
            comparison = Path(folder) / "comparison.pdf"
            write_pdf(reference, 20)
            for spacing, expected_exit in [(20, 0), (22, 1)]:
                write_pdf(comparison, spacing)
                out = Path(folder) / f"report-{spacing}"
                result = subprocess.run(
                    [sys.executable, "-B", layout.__file__, "--compare", reference, comparison,
                     "--out-dir", out], capture_output=True, text=True,
                )
                self.assertEqual(result.returncode, expected_exit, result.stdout + result.stderr)
                report = json.loads((out / "report.json").read_text())
                self.assertEqual(report["reference_lines"], [2])
                self.assertEqual(report["character_x"]["status"], "complete")
                self.assertEqual(report["character_x"]["samples"], 14)
                self.assertAlmostEqual(report["max_delta_pt"]["line_spacing"], spacing - 20)


if __name__ == "__main__":
    unittest.main()
