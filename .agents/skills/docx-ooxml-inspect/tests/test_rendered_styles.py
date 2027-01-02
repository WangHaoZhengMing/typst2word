import sys
import unittest
from contextlib import nullcontext
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from rendered_styles import attach_rendered, format_rendered


def line(text, y, font="ABCDEF+TimesNewRomanPSMT"):
    return [dict(text=c, matrix=(12, 0, 0, 12, x, y), size=12, fontname=font)
            for x, c in enumerate(text)]


class RenderedTests(unittest.TestCase):
    def measure(self, texts, pages):
        props = {"font.ascii": {"value": "Times New Roman"}, "font.eastAsia": {"value": "宋体"}}
        paragraphs = [dict(text=t, runs=[dict(text=t, properties=props)]) for t in texts]
        pdf = SimpleNamespace(pages=[SimpleNamespace(chars=chars, page_number=i, height=800)
                                     for i, chars in enumerate(pages, 1)])
        with patch.dict(sys.modules, {"pdfplumber": SimpleNamespace(open=lambda _: nullcontext(pdf))}):
            attach_rendered(paragraphs, "sample.pdf", self.fail)
        return [p["rendered"] for p in paragraphs]

    def test_matrix_superscript_page_break_and_font_aliases(self):
        pages = [line("abc", 740) + line("2", 744) + line("def", 716.5),
                 line("2", 30) + line("第一段", 740, "AAAAAB+SimSun")]
        item, = self.measure(["abc2 def第一段"], pages)
        self.assertEqual(item["pages"], [1, 2])
        self.assertEqual(item["baseline_steps_pt"], [23.5])
        self.assertEqual(item["fonts"], ["SimSun", "TimesNewRomanPSMT"])
        self.assertEqual(item["suspected_fallbacks"], [])
        self.assertIn("23.5 pt", format_rendered(item))

    def test_repeated_missing_and_empty(self):
        results = self.measure(["abc", "xxx", "", "other", "other"], [line("abcabcother", 700)])
        self.assertEqual([r["status"] for r in results],
                         ["ambiguous", "unmatched", "unmatched", "ambiguous", "ambiguous"])
        self.assertTrue(all(format_rendered(r) for r in results))

    def test_only_known_and_repeated_font_mismatches(self):
        glyphs = line("ABC", 700, "Arial-BoldMT") + line("测试", 700, "SimHei")
        glyphs += line("普通正文", 700, "Unknown")
        item, = self.measure(["ABC测试普通正文"], [glyphs])
        self.assertEqual(item["suspected_fallbacks"],
                         [dict(expected="Times New Roman", actual="Arial-BoldMT", characters=3)])
        self.assertIn("疑似字体替换", format_rendered(item))
        self.assertEqual(item["baseline_steps_pt"], [])

    def test_missing_dependency(self):
        p, warnings = {"text": "hello"}, []
        with patch.dict(sys.modules, {"pdfplumber": None}):
            attach_rendered([p], "sample.pdf", warnings.append)
        self.assertEqual(p["rendered"]["status"], "unavailable")
        self.assertIn("pdfplumber", warnings[0])


if __name__ == "__main__":
    unittest.main()
