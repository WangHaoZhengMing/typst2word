import json
import sys
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from table_styles import W, table_context


def elem(tag, body):
    return ET.fromstring(f'<w:{tag} xmlns:w="{W[1:-1]}">{body}</w:{tag}>')


class Styles:
    def __init__(self, *items):
        self.items = items
        self.warnings = []

    def chain(self, kind, style_id):
        self.request = kind, style_id
        return self.items

    def warn(self, text):
        self.warnings.append(text)


class TableStyleTest(unittest.TestCase):
    def test_cascade_and_sizing(self):
        styles = Styles(("base", elem("style", """
            <w:tblPr><w:tblCellMar><w:left w:w="100"/><w:right w:w="200"/></w:tblCellMar></w:tblPr>
            <w:trPr><w:cantSplit/></w:trPr>
            <w:tblStylePr w:type="firstRow"><w:rPr><w:b/></w:rPr></w:tblStylePr>""")),
            ("derived", elem("style", """
            <w:tblStylePr w:type="nwCell"><w:tcPr><w:vAlign w:val="center"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="wholeTable"><w:pPr/></w:tblStylePr>
            <w:tblStylePr w:type="firstCol"><w:tcPr><w:vAlign w:val="bottom"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="firstRow"><w:rPr><w:i/></w:rPr></w:tblStylePr>""")))
        table = elem("tbl", """
            <w:tblPr><w:tblStyle w:val="T"/><w:tblLook w:val="06A0"/>
              <w:tblW w:type="pct" w:w="5000"/><w:tblLayout w:type="fixed"/>
              <w:tblCellMar><w:right w:w="60"/></w:tblCellMar></w:tblPr>
            <w:tblGrid><w:gridCol w:w="800"/><w:gridCol w:w="1000"/></w:tblGrid>
            <w:tr><w:tblPrEx><w:tblCellMar><w:bottom w:w="80"/></w:tblCellMar></w:tblPrEx>
              <w:trPr><w:trHeight w:val="400" w:hRule="exact"/><w:cantSplit w:val="0"/></w:trPr>
              <w:tc><w:tcPr><w:tcW w:type="pct" w:w="2500"/><w:gridSpan w:val="2"/>
                <w:tcMar><w:right w:w="20"/></w:tcMar></w:tcPr></w:tc></w:tr>""")
        tr = table.find(W + "tr")
        info, layers = table_context(table, tr, tr.find(W + "tc"), styles, 3)
        json.dumps(info)
        self.assertEqual(styles.request, ("table", "T"))
        self.assertEqual(info["style_chain"], ["base", "derived"])
        self.assertEqual([k for k, _ in layers], [
            "base", "derived", "derived/wholeTable", "derived/firstCol",
            "base/firstRow", "derived/firstRow", "derived/nwCell"])
        p = info["properties"]
        self.assertEqual(p["cantSplit"]["value"], "false")
        self.assertEqual(p["cantSplit"]["source"], "direct trPr")
        self.assertEqual(p["cantSplit"]["overrides"][-1]["value"], "true")
        self.assertEqual(p["margin.left"], {"value": "5pt", "source": "base/tblPr/tblCellMar"})
        for k, expected in {"margin.right": "1pt", "margin.bottom": "4pt",
                            "rowHeight": "exact 20pt", "vAlign": "center", "gridSpan": "2",
                            "tableWidth": "100%", "cellWidth": "50%", "tableLayout": "fixed",
                            "gridCol": "40pt + 50pt", "gridWidth": "90pt"}.items():
            self.assertEqual(p[k]["value"], expected, k)
        self.assertFalse(styles.warnings)

    def test_band_sizes_skipped_columns_and_last_corner(self):
        row = ('<w:tr><w:trPr><w:gridBefore w:val="1"/></w:trPr>'
               '<w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr></w:tc><w:tc/></w:tr>')
        table = elem("tbl", """
            <w:tblPr><w:tblLook w:val="0600" w:firstRow="1" w:lastRow="1"
              w:lastColumn="true" w:noHBand="0" w:noVBand="off"/>
              <w:tblStyleRowBandSize w:val="2"/></w:tblPr>""" + row * 5)
        rows = table.findall(W + "tr")
        styles = Styles(("default", elem("style", "<w:trPr><w:cantSplit/></w:trPr>")))
        for i in (1, 2, 3):
            info, _ = table_context(table, rows[i], rows[i].find(W + "tc"), styles, 1)
            self.assertEqual(info["column"], 2)
            self.assertEqual(info["conditions"], [
                "wholeTable", "band2Vert", "band1Horz" if i <= 2 else "band2Horz"])
            self.assertEqual(info["properties"]["cantSplit"]["value"], "true")
        info, _ = table_context(table, rows[-1], rows[-1][-1], styles, 1)
        self.assertEqual((info["row"], info["cell"], info["column"]), (5, 2, 4))
        self.assertEqual(info["conditions"], ["wholeTable", "lastCol", "lastRow", "seCell"])
        self.assertEqual(styles.request, ("table", None))

    def test_nested_tables_and_absent_context(self):
        table = elem("tbl", """
          <w:sdt><w:sdtContent><w:tr><w:tc>
          <w:tbl><w:tr><w:trPr><w:trHeight w:hRule="atLeast" w:val="110"/></w:trPr><w:tc/></w:tr></w:tbl>
          </w:tc></w:tr></w:sdtContent></w:sdt><w:tr><w:tc/></w:tr>""")
        styles = Styles()
        info, _ = table_context(table, None, None, styles, 1)
        self.assertIsNone(info["row"])
        info, _ = table_context(table, table[-1], None, styles, 1)
        self.assertEqual(info["row"], 2)
        self.assertIsNone(info["cell"])
        self.assertEqual(info["properties"]["rowHeight"]["value"], "auto")
        nested = table.find(".//" + W + "tbl")
        info, _ = table_context(nested, nested[0], nested[0][-1], styles, 2)
        self.assertEqual(info["index"], 2)
        self.assertEqual(info["properties"]["rowHeight"]["value"], "atLeast 5.5pt")
        self.assertFalse(styles.warnings)

    def test_bad_spans_do_not_crash_inspection(self):
        table = elem("tbl", '<w:tr><w:tc><w:tcPr><w:gridSpan w:val="x"/></w:tcPr></w:tc></w:tr>')
        styles = Styles()
        info, _ = table_context(table, table[0], table[0][0], styles, 1)
        self.assertEqual(info["column"], 1)
        self.assertTrue(styles.warnings)


if __name__ == "__main__":
    unittest.main()
