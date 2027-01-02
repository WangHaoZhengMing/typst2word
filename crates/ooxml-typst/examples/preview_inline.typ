// 方式 2：直接引入模板并书写 DSL
// 同一个文件既可以用 `typst compile` / `typst watch` 实时预览，
// 也可以直接 `cargo run -- dsl2xml examples/preview_inline.typ` 编译为 OpenXML！
#import "../templates/ooxml.typ": *

#doc[
  #h(1, align: center, after: 10pt)[OpenXML-Typst 实时预览示例]

  #p(align: center, after: 14pt)[
    *#text(color: red, size: 24pt)[你好，世界]*，这是普通文字。
  ]

  #p(first_line: 21pt, line: 1.5, after: 8pt)[
    本文件同时满足 *Typst 原生编译* 与 *OpenXML 双向无损转换*：支持 _斜体_、~~删除线~~、`等宽代码`，以及带纵向/横向合并单元格的复杂表格。
  ]

  #tbl(
    width: 100%,
    align: center,
    cols: (110pt, 150pt, 180pt),
    borders: (all: (style: single, size: 0.5pt, color: "CBD5E1")),
    padding: (top: 5pt, bottom: 5pt, left: 8pt, right: 8pt),
  )[
    #row(header: true)[
      #cell(bg: "EFF6FF", valign: center)[#p(align: center)[*模块*]]
      #cell(colspan: 2, bg: "EFF6FF", valign: center)[#p(align: center)[*说明（横向合并 colspan: 2）*]]
    ]
    #row[
      #cell(vmerge: restart, valign: center, bg: "F8FAFC")[#p(align: center)[*双向转换*]]
      #cell[DSL → OpenXML]
      #cell[生成符合 ECMA-376 规范的 XML]
    ]
    #row[
      #cell(vmerge: "continue")[#p[]]
      #cell[OpenXML → DSL]
      #cell[体积压缩 70%+，未知标签无损透传]
    ]
  ]

  #sect(width: 210mm, height: 297mm, margins: (top: 25.4mm, bottom: 25.4mm, left: 25.4mm, right: 25.4mm))
]
