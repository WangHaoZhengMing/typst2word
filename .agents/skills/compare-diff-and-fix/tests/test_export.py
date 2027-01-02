"""Exercise the Finder workflow and file safety without launching Word or Swift."""
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import export_overlay as exporter


class ExportTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="红黑 对比 ")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.source = self.root / "相对引用.typ"
        self.source.write_text('#include "内容.typ"', encoding="utf-8")
        self.doc = self.source.with_suffix(".docx")
        self.doc.write_bytes(b"edited")
        self.pdf = self.source.with_suffix(".pdf")
        self.pdf.write_bytes(b"original")

    def test_choose_source_or_pair_and_cancel(self):
        with patch.object(exporter, "choose", return_value=self.source) as chooser:
            self.assertEqual(exporter.resolve_inputs(None, None), (self.source, None))
            chooser.assert_called_once()
        with patch.object(exporter, "choose", side_effect=[self.pdf, self.doc]):
            self.assertEqual(exporter.resolve_inputs(None, None), (self.pdf, self.doc))
        with patch.object(subprocess, "check_output", return_value="\n"), self.assertRaises(SystemExit) as cancel:
            exporter.resolve_inputs(None, None)
        self.assertEqual(cancel.exception.code, 0)

    def test_one_click_keeps_existing_files(self):
        previous = self.root / "相对引用-红黑对比.pdf"
        previous.write_bytes(b"previous")
        calls = []

        def run(command, **kwargs):
            calls.append(command[0])
            if command[0] == "typst":
                self.assertEqual(command[-2], self.source)
                command[-1].write_bytes(b"typst")
            elif command[0] == "swift":
                self.assertEqual(command[-3].read_bytes(), b"typst")
                self.assertEqual(command[-2].read_bytes(), b"word")
                command[-1].write_bytes(b"overlay")
            else:
                self.fail(str(command))

        def word(doc, pdf):
            self.assertNotEqual(doc, self.doc)
            self.assertEqual(doc.read_bytes(), b"generated")
            pdf.write_bytes(b"word")

        with patch.object(exporter, "convert", lambda src, dest: dest.write_bytes(b"generated")), \
             patch.object(exporter, "export_docx_to_pdf_via_word", word), patch.object(subprocess, "run", run):
            result = exporter.export(self.source, None, None)
        self.assertEqual(calls, ["typst", "swift"])
        self.assertEqual(result.name, "相对引用-红黑对比 (2).pdf")
        self.assertEqual(result.read_bytes(), b"overlay")
        self.assertEqual(previous.read_bytes(), b"previous")
        self.assertEqual(self.doc.read_bytes(), b"edited")
        self.assertEqual(self.pdf.read_bytes(), b"original")
        self.assertEqual(self.source.read_text(encoding="utf-8"), '#include "内容.typ"')

    def test_never_replace_input_or_publish_failed_render(self):
        with self.assertRaises(ValueError):
            exporter.export(self.pdf, self.pdf, self.pdf)
        with self.assertRaises(ValueError):
            exporter.resolve_inputs(self.pdf, None)
        target = self.root / "out.pdf"
        with patch.object(subprocess, "run", side_effect=subprocess.CalledProcessError(1, "swift")), \
             self.assertRaises(subprocess.CalledProcessError):
            exporter.export(self.pdf, self.pdf, target)
        self.assertFalse(target.exists())
        self.assertEqual(self.pdf.read_bytes(), b"original")
