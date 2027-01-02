// PDFKit selection bounds are measured from the upper left corner of each page.
// Render a bounded grayscale image to locate long horizontal frame edges too.
import PDFKit

// PDFKit includes synthetic line breaks in selection ranges but not in
// characterBounds(at:). Use a verified UTF-16 selection for each scalar.
// Null entries keep the remaining positions aligned when a glyph is ambiguous.
func characterXs(_ line: PDFSelection, text: String, page: PDFPage,
                 source: NSString, paper: CGRect) -> [Double?]? {
    guard line.numberOfTextRanges(on: page) == 1 else { return nil }
    let range = line.range(at: 0, on: page)
    guard range.location != NSNotFound, NSMaxRange(range) <= source.length else { return nil }
    let part = source.substring(with: range)
    guard part.trimmingCharacters(in: .whitespacesAndNewlines).utf16.elementsEqual(
        text.trimmingCharacters(in: .whitespacesAndNewlines).utf16) else { return nil }
    let bounds = line.bounds(for: page)
    var offset = range.location
    var xs = [Double?]()
    for char in part {
        let glyph = String(char)
        let span = NSRange(location: offset, length: glyph.utf16.count)
        offset += span.length
        let visible = glyph.unicodeScalars.filter { !$0.properties.isWhitespace }.count
        if visible == 0 { continue }
        // Per-character string and range queries re-extract the whole page.
        // Use the verified line's UTF-16 offsets and check the resulting box.
        guard glyph.unicodeScalars.count == 1,
              let selection = page.selection(for: span) else {
            xs.append(contentsOf: repeatElement(nil, count: visible))
            continue
        }
        let box = selection.bounds(for: page)
        xs.append(!box.isEmpty && box.intersects(bounds) && box.intersects(paper)
            ? box.minX - paper.minX : nil)
    }
    return xs
}

func horizontalRules(_ page: PDFPage, _ paper: CGRect) -> [Double] {
    guard let source = page.pageRef, paper.width > 0, paper.height > 0 else { return [] }
    let scale = min(2.0, 2400 / max(paper.width, paper.height))
    let width = Int(ceil(paper.width * scale)), height = Int(ceil(paper.height * scale))
    guard let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                  bytesPerRow: width, space: CGColorSpaceCreateDeviceGray(),
                                  bitmapInfo: CGImageAlphaInfo.none.rawValue),
          let pixels = context.data?.assumingMemoryBound(to: UInt8.self) else { return [] }
    context.setFillColor(gray: 1, alpha: 1)
    context.fill(CGRect(x: 0, y: 0, width: width, height: height))
    context.scaleBy(x: scale, y: scale)
    context.translateBy(x: -paper.minX, y: -paper.minY)
    context.drawPDFPage(source)
    var rules = [Double]()
    var last = -3
    // Any contiguous run longer than 60% must cross the centre pixel.
    // Skip the rest of a scanline when the centre is white.
    let middle = width / 2
    for y in 0..<height {
        let row = pixels.advanced(by: y * context.bytesPerRow)
        guard row[middle] < 180 else { continue }
        var start = middle, end = middle + 1
        while start > 0 && row[start - 1] < 180 { start -= 1 }
        while end < width && row[end] < 180 { end += 1 }
        if end - start > width * 3 / 5 {
            if y - last > 2 { rules.append(Double(y) / scale) }
            last = y
        }
    }
    return rules
}

var documents = [[[String: Any]]]()
for path in CommandLine.arguments.dropFirst() {
    guard let doc = PDFDocument(url: URL(fileURLWithPath: path)),
          !doc.isLocked, doc.pageCount > 0 else {
        fputs("Cannot read PDF: \(path)\n", stderr)
        exit(2)
    }
    var pages = [[String: Any]]()
    for index in 0..<doc.pageCount {
        guard let page = doc.page(at: index), page.rotation == 0 else {
            fputs("Missing or rotated PDF page: \(path)\n", stderr)
            exit(2)
        }
        let paper = page.bounds(for: .mediaBox)
        let range = NSRange(location: 0, length: page.numberOfCharacters)
        let source = (page.string ?? "") as NSString
        var lines = [[String: Any]]()
        for line in page.selection(for: range)?.selectionsByLine() ?? [] {
            guard let text = line.string, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                else { continue }
            let rect = line.bounds(for: page)
            var record: [String: Any] = ["text": text, "x": rect.minX - paper.minX,
                                         "y": paper.maxY - rect.minY, "height": rect.height]
            record["char_x"] = autoreleasepool {
                characterXs(line, text: text, page: page, source: source, paper: paper)
            }
            lines.append(record)
        }
        pages.append(["width": paper.width, "height": paper.height, "lines": lines,
                      "rules": horizontalRules(page, paper)])
    }
    documents.append(pages)
}
FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: documents))
