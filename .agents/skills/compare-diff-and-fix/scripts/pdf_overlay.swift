// Same-page ink comparison. Core Graphics handles fonts, rotations and box origins.
import Foundation
import CoreGraphics

struct OverlayError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
    init(_ message: String) { self.message = message }
}

func openPDF(_ path: String) throws -> CGPDFDocument {
    guard let pdf = CGPDFDocument(URL(fileURLWithPath: path) as CFURL),
          pdf.isUnlocked, pdf.numberOfPages > 0 else {
        throw OverlayError("无法读取 PDF，请检查文件是否有效或需要密码。\n\(path)")
    }
    return pdf
}

struct Sheet {
    let page: CGPDFPage
    let size: CGSize

    init?(_ document: CGPDFDocument, _ number: Int) throws {
        guard number <= document.numberOfPages else { return nil }
        guard let p = document.page(at: number) else {
            throw OverlayError("无法读取第 \(number) 页。")
        }
        let box = p.getBoxRect(.mediaBox)
        guard box.width.isFinite, box.height.isFinite, box.width > 0, box.height > 0 else {
            throw OverlayError("第 \(number) 页纸张尺寸无效。")
        }
        page = p
        size = p.rotationAngle % 180 == 0 ? box.size : CGSize(width: box.height, height: box.width)
    }
}

func shade(_ sheet: Sheet?, _ paper: CGSize, width: Int, height: Int) throws -> CGContext {
    guard let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                  bytesPerRow: width, space: CGColorSpaceCreateDeviceGray(),
                                  bitmapInfo: CGImageAlphaInfo.none.rawValue) else {
        throw OverlayError("无法创建页面画布。")
    }
    context.scaleBy(x: CGFloat(width) / paper.width, y: CGFloat(height) / paper.height)
    context.setFillColor(gray: 1, alpha: 1)
    context.fill(CGRect(origin: .zero, size: paper))
    if let sheet = sheet {
        // Register the two paper origins at the top left. Never fit one sheet to the other.
        let rect = CGRect(x: 0, y: paper.height - sheet.size.height,
                          width: sheet.size.width, height: sheet.size.height)
        context.clip(to: rect)
        context.concatenate(sheet.page.getDrawingTransform(.mediaBox, rect: rect,
                                                             rotate: 0, preserveAspectRatio: true))
        context.drawPDFPage(sheet.page)
    }
    return context
}

func overlay(_ typst: Sheet?, _ word: Sheet?, into pdf: CGContext) throws {
    let paper = CGSize(width: max(typst?.size.width ?? 0, word?.size.width ?? 0),
                       height: max(typst?.size.height ?? 0, word?.size.height ?? 0))
    // 288 dpi for normal pages. Limit memory per sheet even for large posters.
    let scale = min(4.0, sqrt(24_000_000 / paper.width / paper.height),
                    16384 / max(paper.width, paper.height))
    guard scale.isFinite, scale > 0 else { throw OverlayError("页面尺寸过大。") }
    let width = max(1, Int(ceil(paper.width * scale)))
    let height = max(1, Int(ceil(paper.height * scale)))
    let a = try shade(typst, paper, width: width, height: height)
    let b = try shade(word, paper, width: width, height: height)
    let count = width * height
    guard let pixels = NSMutableData(length: 3 * count),
          let t = a.data?.assumingMemoryBound(to: UInt8.self),
          let w = b.data?.assumingMemoryBound(to: UInt8.self) else {
        throw OverlayError("页面图像内存不足。")
    }
    let rgb = pixels.mutableBytes.assumingMemoryBound(to: UInt8.self)
    // Only Word ink exceeding Typst ink turns red. Identical antialiased
    // edges stay neutral, so comparing a page with itself has no red halo.
    withExtendedLifetime((a, b)) {
        for i in 0..<count {
            let shared = min(t[i], w[i])
            rgb[3*i] = t[i]
            rgb[3*i + 1] = shared
            rgb[3*i + 2] = shared
        }
    }
    guard let provider = CGDataProvider(data: pixels as CFData),
          let image = CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 24,
                              bytesPerRow: width * 3, space: CGColorSpaceCreateDeviceRGB(),
                              bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.none.rawValue),
                              provider: provider, decode: nil, shouldInterpolate: false,
                              intent: .defaultIntent) else {
        throw OverlayError("无法合成红黑对比图。")
    }
    var frame = CGRect(origin: .zero, size: paper)
    pdf.beginPage(mediaBox: &frame)
    pdf.draw(image, in: frame)
    pdf.endPage()
}

func run() throws {
    let args = CommandLine.arguments
    guard args.count == 4 else { throw OverlayError("Usage: pdf_overlay.swift typst.pdf word.pdf output.pdf") }
    let typst = try openPDF(args[1])
    let word = try openPDF(args[2])
    let target = URL(fileURLWithPath: args[3])
    guard !FileManager.default.fileExists(atPath: target.path),
          let pdf = CGContext(target as CFURL, mediaBox: nil,
                              [kCGPDFContextTitle: "Typst (black) / Word (red)"] as CFDictionary) else {
        throw OverlayError("输出文件已存在或无法创建。")
    }
    let count = max(typst.numberOfPages, word.numberOfPages)
    if typst.numberOfPages != word.numberOfPages {
        print("页数不同，Typst 共 \(typst.numberOfPages) 页，Word 共 \(word.numberOfPages) 页，保留所有页面。")
    }
    for i in 1...count {
        try autoreleasepool {
            try overlay(Sheet(typst, i), Sheet(word, i), into: pdf)
        }
    }
    pdf.closePDF()
    guard try openPDF(args[3]).numberOfPages == count else { throw OverlayError("输出页数不完整。") }
    print("共 \(count) 页。黑色为 Typst，红色为 Word，重合处为黑色。")
}

do { try run() }
catch {
    fputs("\(error.localizedDescription)\n", stderr)
    exit(1)
}
