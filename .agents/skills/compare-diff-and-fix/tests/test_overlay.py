"""End-to-end overlay checks on macOS, without Word, Typst or third-party packages."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


EXPORT = Path(__file__).resolve().parents[1] / "scripts" / "export_overlay.py"


def write_pdf(path, pages):
    """Build a small PDF with opaque white paper and black 12 pt squares."""
    kids = " ".join(f"{3 + 2*i} 0 R" for i in range(len(pages)))
    objects = ["<< /Type /Catalog /Pages 2 0 R >>",
               f"<< /Type /Pages /Kids [{kids}] /Count {len(pages)} >>"]
    for (x, y, w, h), angle, squares in pages:
        stream = f"1 g {x} {y} {w} {h} re f\n0 g\n"
        stream += "".join(f"{a} {b} 12 12 re f\n" for a, b in squares)
        objects.extend([
            f"<< /Type /Page /Parent 2 0 R /MediaBox [{x} {y} {x+w} {y+h}] "
            f"/Rotate {angle} /Resources << >> /Contents {len(objects)+2} 0 R >>",
            f"<< /Length {len(stream)} >>\nstream\n{stream}endstream",
        ])
    pdf = bytearray(b"%PDF-1.4\n")
    offsets = []
    for i, obj in enumerate(objects, 1):
        offsets.append(len(pdf))
        pdf.extend(f"{i} 0 obj\n{obj}\nendobj\n".encode("ascii"))
    xref = len(pdf)
    size = len(objects) + 1
    pdf.extend(f"xref\n0 {size}\n0000000000 65535 f \n".encode("ascii"))
    for offset in offsets:
        pdf.extend(f"{offset:010d} 00000 n \n".encode("ascii"))
    pdf.extend(f"trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode("ascii"))
    path.write_bytes(pdf)


# Rasterize each requested point in its own 1-pixel context. Coordinates are
# measured from the visible top left, independent of the bitmap's row order.
PROBE = r"""
import Foundation
import CoreGraphics
let pdf = CGPDFDocument(URL(fileURLWithPath: "result.pdf") as CFURL)!
let taps: [[[Int]]] = __TAPS__
var pages = [[[Int]]]()
for i in 0..<pdf.numberOfPages {
    let page = pdf.page(at: i + 1)!
    let box = page.getBoxRect(.mediaBox)
    let swap = page.rotationAngle % 180 != 0
    let w = swap ? box.height : box.width
    let h = swap ? box.width : box.height
    let rect = CGRect(x: 0, y: 0, width: w, height: h)
    var samples = [[Int((w * 100).rounded()), Int((h * 100).rounded())]]
    for point in i < taps.count ? taps[i] : [] {
        let ctx = CGContext(data: nil, width: 1, height: 1, bitsPerComponent: 8,
                            bytesPerRow: 4, space: CGColorSpaceCreateDeviceRGB(),
                            bitmapInfo: CGBitmapInfo.byteOrder32Big.rawValue |
                                        CGImageAlphaInfo.premultipliedLast.rawValue)!
        ctx.setFillColor(red: 1, green: 1, blue: 1, alpha: 1)
        ctx.fill(CGRect(x: 0, y: 0, width: 1, height: 1))
        ctx.translateBy(x: -CGFloat(point[0]), y: CGFloat(point[1]) + 1 - h)
        ctx.concatenate(page.getDrawingTransform(.mediaBox, rect: rect, rotate: 0,
                                                 preserveAspectRatio: false))
        ctx.drawPDFPage(page)
        let rgba = ctx.data!.assumingMemoryBound(to: UInt8.self)
        samples.append([Int(rgba[0]), Int(rgba[1]), Int(rgba[2])])
    }
    pages.append(samples)
}
print(pages)
"""


@unittest.skipUnless(sys.platform == "darwin" and shutil.which("swift"), "requires macOS and Swift")
class OverlayTests(unittest.TestCase):
    def test_registration_colors_and_extra_pages(self):
        with tempfile.TemporaryDirectory(prefix="overlay test ") as directory:
            root = Path(directory)
            env = dict(os.environ, CLANG_MODULE_CACHE_PATH=str(root / "cache"))
            wide, tall = root / "wide.pdf", root / "tall.pdf"
            write_pdf(wide, [((20, 30, 120, 80), 0, [(28, 90), (68, 90), (120, 38)])])
            write_pdf(tall, [((0, 0, 80, 120), 0, [(28, 100), (48, 100), (8, 8)]),
                             ((10, 20, 60, 100), 90, [(20, 90)])])
            taps = [[[14, 14], [34, 14], [54, 14], [106, 66], [14, 106], [14, 54], [70, 14]],
                    [[76, 16], [16, 16], [76, 44]]]
            probe = PROBE.replace("__TAPS__", json.dumps(taps))
            black, red, white = (0, 0, 0), (255, 0, 0), (255, 255, 255)
            for typst, word, a, b in [(wide, tall, black, red), (tall, wide, red, black)]:
                with self.subTest(typst=typst.name):
                    output = root / "result.pdf"
                    output.unlink(missing_ok=True)
                    subprocess.run([sys.executable, "-B", EXPORT, typst, word, "-o", output],
                                   cwd=root, env=env, check=True)
                    raw = subprocess.check_output(["swift", "-"], input=probe, text=True,
                                                  cwd=root, env=env)
                    pages = json.loads(raw)
                    self.assertEqual(len(pages), 2)
                    self.assertEqual([p[0] for p in pages], [[12000, 12000], [10000, 6000]])
                    expected = [[a, b, black, a, b, white, white], [b, white, white]]
                    for i, colors in enumerate(expected):
                        for j, color in enumerate(colors):
                            rgb = pages[i][j + 1]
                            with self.subTest(page=i + 1, point=taps[i][j], rgb=rgb):
                                for actual, target in zip(rgb, color):
                                    self.assertAlmostEqual(actual, target, delta=45)


if __name__ == "__main__":
    unittest.main()
