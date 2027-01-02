"""End-to-end checks for native and fallback DOCX inspection without Word."""
import json
import os
import shutil
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from zipfile import ZipFile


INSPECT = Path(__file__).resolve().parents[1] / "scripts" / "inspect_docx.py"
HAS_RUST = os.environ.get("OOXML_TYPST_BIN") or (
    shutil.which("cargo") and (INSPECT.parents[4] / "crates/ooxml-typst/Cargo.toml").is_file()
)
W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
DEFAULTS = """
<w:docDefaults>
 <w:pPrDefault><w:pPr><w:spacing w:after="120" w:line="360" w:lineRule="auto"/></w:pPr></w:pPrDefault>
 <w:rPrDefault><w:rPr><w:rFonts w:ascii="Latin" w:eastAsia="宋体"/><w:sz w:val="21"/></w:rPr></w:rPrDefault>
</w:docDefaults>
<w:style w:type="paragraph" w:styleId="Normal" w:default="1">
 <w:pPr><w:spacing w:before="40"/></w:pPr>
</w:style>
<w:style w:type="paragraph" w:styleId="Heading1">
 <w:basedOn w:val="Normal"/><w:pPr><w:keepNext/><w:keepLines/></w:pPr>
 <w:rPr><w:sz w:val="32"/></w:rPr>
</w:style>"""


def paragraph(text, ppr="", rpr=""):
    return (f"<w:p><w:pPr>{ppr}</w:pPr><w:r><w:rPr>{rpr}</w:rPr>"
            f"<w:t>{text}</w:t></w:r></w:p>")


class EffectiveTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.path = Path(scratch.name) / "测试 document.docx"

    def write(self, body, styles=DEFAULTS, extra=None):
        with ZipFile(self.path, "w") as pkg:
            pkg.writestr("word/document.xml",
                         f'<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>')
            if styles is not None:
                pkg.writestr("word/styles.xml", f'<w:styles xmlns:w="{W}">{styles}</w:styles>')
            for name, text in (extra or {}).items():
                pkg.writestr("word/" + name, text)

    def invoke(self, *args, success=True, inspect=INSPECT, env=None):
        original = self.path.read_bytes()
        proc = subprocess.run([sys.executable, "-B", str(inspect), "effective", str(self.path), *args],
                              text=True, capture_output=True, env=env)
        self.assertEqual(self.path.read_bytes(), original)
        self.assertEqual(proc.returncode == 0, success, proc.stderr)
        return proc

    def read(self, *args):
        return json.loads(self.invoke("--json", *args).stdout)

    def test_inherited_heading_and_false_override(self):
        h = '<w:pStyle w:val="Heading1"/>'
        a = paragraph("Title", h)
        b = paragraph("标题", h + '<w:keepNext w:val="0"/><w:keepLines w:val="off"/>'
                        '<w:spacing w:before="0" w:line="468" w:lineRule="exact"/>')
        self.write('<w:tbl><w:tr><w:tc>' + a + b + '</w:tc></w:tr></w:tbl>')
        first, second = self.read("--style", "Heading1", "--table", "1")["paragraphs"]
        self.assertEqual(first["style_chain"], ["paragraph style Normal", "paragraph style Heading1"])
        f, s = first["properties"], second["properties"]
        self.assertEqual(f["keepNext"], {"value": "true", "source": "paragraph style Heading1"})
        self.assertEqual(f["before"]["value"], "2pt")
        self.assertEqual(f["line"]["value"], "1.5x")
        self.assertEqual(s["keepNext"]["overrides"], [f["keepNext"]])
        self.assertEqual(s["keepLines"]["value"], "false")
        self.assertEqual(s["before"]["value"], "0pt")
        self.assertEqual(s["after"]["source"], "docDefaults")
        self.assertEqual(s["line"]["value"], "23.4pt")
        self.assertEqual(second["table"]["properties"]["cantSplit"]["value"], "false")
        compact = self.invoke("--only", "keepNext,cantSplit", "--paragraph", "2").stdout
        self.assertIn("keepNext=false [direct pPr ← true @ paragraph style Heading1]", compact)
        self.assertNotIn("font.", compact)

    def test_character_styles_theme_and_alternate_face(self):
        styles = DEFAULTS + """
        <w:style w:type="character" w:styleId="Base">
          <w:rPr><w:rFonts w:asciiTheme="majorAscii" w:eastAsiaTheme="minorEastAsia"/></w:rPr>
        </w:style>
        <w:style w:type="character" w:styleId="Em">
          <w:basedOn w:val="Base"/><w:rPr><w:spacing w:val="-15"/></w:rPr>
        </w:style>"""
        theme = """<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
          <a:themeElements><a:fontScheme><a:majorFont><a:latin typeface="Title"/></a:majorFont>
            <a:minorFont><a:ea typeface=""/><a:font script="Hans" typeface="中文字体"/></a:minorFont>
          </a:fontScheme></a:themeElements></a:theme>"""
        extra = {"theme/theme1.xml": theme,
                 "settings.xml": f'<w:settings xmlns:w="{W}"><w:themeFontLang w:eastAsia="zh-CN"/></w:settings>',
                 "fontTable.xml": f'<w:fonts xmlns:w="{W}"><w:font w:name="中文字体">'
                                  '<w:altName w:val="备用"/><w:embedRegular/></w:font></w:fonts>'}
        self.write(paragraph("abc中文", '<w:pStyle w:val="Heading1"/><w:rPr><w:sz w:val="2"/></w:rPr>',
                             '<w:rStyle w:val="Em"/><w:rFonts w:ascii="Local"/>'), styles, extra)
        p, = self.read()["paragraphs"]
        run, = p["runs"]
        self.assertEqual(p["paragraph_mark"]["sz"]["value"], "1pt")
        self.assertEqual(run["style_chain"], ["character style Base", "character style Em"])
        r = run["properties"]
        self.assertEqual(r["sz"]["value"], "16pt")
        self.assertEqual(r["font.ascii"]["value"], "Local")
        self.assertEqual(r["font.ascii"]["overrides"][-1]["value"], "Title")
        self.assertEqual(r["font.eastAsia"]["value"], "中文字体")
        self.assertEqual(r["font.eastAsia"]["alternate"], "备用")
        self.assertEqual(r["font.eastAsia"]["embedded"], ["Regular"])
        self.assertEqual(r["spacing"]["value"], "-0.75pt")

    def test_defaults_numbering_and_style_priority(self):
        num = f"""<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="2">
          <w:lvl w:ilvl="0"><w:pPr><w:keepLines/><w:spacing w:before="200"/></w:pPr>
            <w:rPr><w:sz w:val="96"/></w:rPr></w:lvl></w:abstractNum>
          <w:num w:numId="1"><w:abstractNumId w:val="2"/></w:num></w:numbering>"""
        self.write(paragraph("list", '<w:numPr><w:numId w:val="1"/></w:numPr>'
                             '<w:spacing w:beforeLines="150" w:afterAutospacing="1" w:lineRule="atLeast"/>')
                   + paragraph("plain"), extra={"numbering.xml": num})
        p, plain = self.read()["paragraphs"]
        self.assertEqual(p["style"], "Normal")
        self.assertIn("numbering", p["properties"]["keepLines"]["source"])
        self.assertEqual(p["properties"]["before"]["value"], "1.5 lines")
        self.assertEqual(p["properties"]["after"]["value"], "auto")
        self.assertEqual(p["properties"]["line"]["value"], "18pt")
        self.assertEqual(p["properties"]["lineRule"]["value"], "atLeast")
        self.assertEqual(p["runs"][0]["properties"]["sz"]["value"], "10.5pt")
        self.assertEqual(plain["properties"]["before"]["value"], "2pt")

    def test_field_specific_conditional_table_style_and_nested_cells(self):
        styles = DEFAULTS + """
          <w:style w:styleId="Grid" w:type="table"><w:tblStylePr w:type="firstRow">
          <w:pPr><w:keepLines/></w:pPr><w:rPr><w:spacing w:val="10"/></w:rPr>
          <w:trPr><w:cantSplit/></w:trPr></w:tblStylePr></w:style>"""
        self.write('<w:tbl><w:tblPr><w:tblStyle w:val="Grid"/><w:tblLook w:firstRow="1"/></w:tblPr>'
                   '<w:tr><w:tc>' + paragraph("outer") + '<w:tbl><w:tr><w:tc>' + paragraph("nested")
                   + '</w:tc></w:tr></w:tbl></w:tc></w:tr></w:tbl>', styles)
        a, b = self.read()["paragraphs"]
        self.assertEqual(a["table"]["properties"]["cantSplit"]["value"], "true")
        self.assertIn("Grid/firstRow", a["properties"]["keepLines"]["source"])
        self.assertEqual(a["runs"][0]["properties"]["spacing"]["value"], "0.5pt")
        self.assertEqual(b["table"]["index"], 2)
        self.assertEqual(b["properties"]["keepLines"]["value"], "false")

    def test_filter_headers_without_styles_and_no_nested_duplication(self):
        text = '<w:p><w:r><w:t>Ab</w:t></w:r><w:hyperlink><w:r><w:t>甲乙</w:t></w:r></w:hyperlink></w:p>'
        body = '<w:p><w:r><w:drawing><w:txbxContent>' + text + '</w:txbxContent></w:drawing></w:r></w:p>'
        self.write(body, None, {"header1.xml": f'<w:hdr xmlns:w="{W}">{text}</w:hdr>'})
        a, = self.read("--grep", "ab甲", "-i")["paragraphs"]
        self.assertEqual(a["index"], 2)
        self.assertEqual(a["text"], "Ab甲乙")
        header, = self.read("--part", "all-hf")["paragraphs"]
        self.assertIsNone(header["style"])
        self.assertEqual(header["part"], "word/header1.xml")
        self.assertEqual(header["properties"]["line"]["value"], "1x")

    def test_cyclic_and_missing_styles_terminate_and_warn(self):
        cycle = "".join(f'<w:style w:type="paragraph" w:styleId="{a}"><w:basedOn w:val="{b}"/></w:style>'
                        for a, b in (("A", "B"), ("B", "A"), ("D", "missing")))
        self.write("".join(paragraph(sid, f'<w:pStyle w:val="{sid}"/>') for sid in ("A", "D", "X")), cycle)
        result = self.read()
        self.assertEqual(len(result["paragraphs"]), 3)
        self.assertEqual(len(result["warnings"]), 3)
        self.assertIn("Cyclic", result["warnings"][0])

    @unittest.skipUnless(HAS_RUST, "requires the Rust inspection tool")
    def test_rust_python_parity(self):
        opening = paragraph("标题", '<w:pStyle w:val="Heading1"/><w:keepNext w:val="0"/>',
                            '<w:spacing w:val="-12"/>')
        body = paragraph("正文", '<w:spacing w:line="468" w:lineRule="exact"/>')
        self.write('<w:tbl><w:tblGrid><w:gridCol w:w="2400"/></w:tblGrid>'
                   '<w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc>' + opening + body
                   + '</w:tc></w:tr></w:tbl>')
        for fields in ([], ["--table", "1", "--style", "Heading1"],
                       ["--paragraph", "2", "--grep", "正文", "--only", "line,keepNext,cantSplit"]):
            self.assertEqual(self.read("--engine", "rust", *fields), self.read("--engine", "python", *fields))

    def test_standalone_fallback_and_required_rust(self):
        self.write(paragraph("标题"))
        scripts = self.path.parent / "tools" / "scripts"
        shutil.copytree(INSPECT.parent, scripts, ignore=shutil.ignore_patterns("__pycache__"))
        options = dict(inspect=scripts / INSPECT.name, env=dict(os.environ, PATH="", OOXML_TYPST_BIN=""))
        result = self.invoke("--json", **options)
        self.assertIn("Using the Python style reader", result.stderr)
        self.assertEqual(json.loads(result.stdout), self.read("--engine", "python"))
        required = self.invoke("--engine", "rust", success=False, **options)
        self.assertIn("No usable ooxml-typst", required.stderr)
        self.assertEqual(required.stdout, "")

    def test_python_bypasses_invalid_explicit_binary(self):
        self.write(paragraph("正文"))
        env = dict(os.environ, OOXML_TYPST_BIN=str(self.path.parent / "missing-binary"))
        self.assertIn("Invalid OOXML_TYPST_BIN", self.invoke(env=env, success=False).stderr)
        forced = self.invoke("--engine", "python", env=env)
        self.assertIn("正文", forced.stdout)
        self.assertEqual(forced.stderr, "")

    @unittest.skipUnless(HAS_RUST, "requires the Rust inspection tool")
    def test_invalid_document_never_retries_with_another_reader(self):
        self.path.write_bytes(b"invalid file")
        err = self.invoke(success=False).stderr
        self.assertTrue(err.startswith("error: DOCX:"), err)
        self.assertNotIn("Traceback", err)
        self.assertNotIn("Using the Python style reader", err)

    def test_error_messages(self):
        self.write(paragraph("x"))
        for flag in (["--grep", "["], ["--paragraph", "0"], ["--part", "bad"]):
            err = self.invoke(*flag, success=False).stderr
            self.assertIn("error:", err)
            self.assertNotIn("Traceback", err)


if __name__ == "__main__":
    unittest.main()
