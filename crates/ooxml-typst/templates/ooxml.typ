// ============================================================================
// OpenXML-Typst (OTML) Live Preview Template for Typst
// ============================================================================
//
// 两种使用方式：
//
// 方式 1：直接预览未修改的 `.otml` 文件（推荐用于 `xml2dsl` 输出）
//   #import "templates/ooxml.typ": preview
//   #preview(read("examples/report.otml"))
//
// 方式 2：在 `.typ` 文件顶部导入后直接编写 DSL（同一文件既可 Typst 预览，也可直接 `dsl2xml`）
//   #import "templates/ooxml.typ": *
//   #doc[
//     #h(1, align: center)[你好，世界]
//     #p[*加粗* 与 _斜体_]
//   ]
// ============================================================================

// 保存被 DSL 同名函数遮蔽的 Typst 标准库原语
#let _std-text = std.text
#let _std-h = std.h
#let _std-link = std.link
#let _std-pagebreak = std.pagebreak
#let _std-strike = std.strike
#let _std-underline = std.underline
#let _std-highlight = std.highlight
#let _std-image = std.image
#let _std-table = std.table

// 全局预览状态（用于图片 rId 映射和 Raw XML 调试展示）
#let _ooxml-rels = state("ooxml-rels", (:))
#let _ooxml-show-xml = state("ooxml-show-xml", false)

// 默认跨平台中英文字体栈（优先本地常见字体，避免缺失字体警告）
#let _default-fonts = (
  "PingFang SC",
  "Songti SC",
  "Microsoft YaHei",
  "SimSun",
  "Heiti SC",
  "Libertinus Serif",
)

#let _mono-fonts = (
  "Menlo",
  "Monaco",
  "Courier New",
)

// ============================================================================
// 1. OpenXML 枚举与颜色常量导出
// ============================================================================

#let both = "both"
#let justify = "justify"
#let distribute = "distribute"
#let start = "start"
#let end = "end"

#let single = "single"
#let double = "double"
#let dotted = "dotted"
#let dashed = "dashed"
#let dash = "dash"
#let wave = "wave"
#let nil = "nil"

#let fixed = "fixed"
#let autofit = "autofit"
#let exact = "exact"
#let atLeast = "atLeast"
#let at_least = "atLeast"

#let restart = "restart"
#let portrait = "portrait"
#let landscape = "landscape"
#let nextPage = "nextPage"
#let continuous = "continuous"
#let evenPage = "evenPage"
#let oddPage = "oddPage"
#let nextColumn = "nextColumn"
#let default = "default"
#let first = "first"
#let even = "even"

#let page = "page"
#let column = "column"
#let textWrapping = "textWrapping"
#let all = "all"

#let begin = "begin"
#let separate = "separate"

#let baseline = "baseline"
#let superscript = "superscript"
#let subscript = "subscript"
#let sup = "superscript"
#let sub = "subscript"

#let clear = "clear"
#let solid = "solid"
#let pct15 = "pct15"
#let tbRl = "tbRl"
#let btLr = "btLr"
#let lrTb = "lrTb"
#let dot = "dot"
#let hyphen = "hyphen"
#let underscore = "underscore"

// 补充 Typst 未内置的常用颜色别名
#let cyan = aqua
#let magenta = fuchsia
#let grey = gray
#let darkBlue = rgb("#00008B")
#let darkCyan = rgb("#008B8B")
#let darkGreen = rgb("#006400")
#let darkMagenta = rgb("#8B008B")
#let darkRed = rgb("#8B0000")
#let darkYellow = rgb("#808000")
#let darkGray = rgb("#A9A9A9")
#let lightGray = rgb("#D3D3D3")

// ============================================================================
// 2. 内部值解析辅助函数
// ============================================================================

#let _named-colors = (
  black: black,
  white: white,
  red: red,
  green: green,
  lime: lime,
  blue: blue,
  yellow: yellow,
  cyan: aqua,
  aqua: aqua,
  magenta: fuchsia,
  fuchsia: fuchsia,
  gray: gray,
  grey: gray,
  silver: silver,
  maroon: maroon,
  olive: olive,
  navy: navy,
  purple: purple,
  teal: teal,
  orange: orange,
  darkBlue: darkBlue,
  darkCyan: darkCyan,
  darkGreen: darkGreen,
  darkMagenta: darkMagenta,
  darkRed: darkRed,
  darkYellow: darkYellow,
  darkGray: darkGray,
  lightGray: lightGray,
)

#let _parse-color(val) = {
  if val == none or val == auto {
    return none
  }
  let t = std.type(val)
  if t == color {
    return val
  }
  if t == dictionary {
    let fill = val.at("fill", default: none)
    if fill != none {
      return _parse-color(fill)
    }
    return _parse-color(val.at("color", default: none))
  }
  if t == str {
    if val == "auto" or val == "none" {
      return none
    }
    if val in _named-colors {
      return _named-colors.at(val)
    }
    let hex = if val.starts-with("#") { val } else { "#" + val }
    if hex.len() == 7 or hex.len() == 4 {
      return rgb(hex)
    }
  }
  none
}

#let _parse-halign(val) = {
  if val == none or val == auto { return none }
  if val == center or val == "center" { return center }
  if val == right or val == "right" or val == "end" { return right }
  if val == left or val == "left" or val == "start" { return left }
  if val == "both" or val == "justify" or val == "distribute" { return left }
  none
}

#let _is-justified(val) = {
  val == "both" or val == "justify" or val == "distribute"
}

#let _parse-valign(val) = {
  if val == none or val == auto { return none }
  if val == center or val == "center" { return horizon }
  if val == bottom or val == "bottom" { return bottom }
  if val == top or val == "top" { return top }
  none
}

#let _parse-font(val) = {
  if val == none { return none }
  let t = std.type(val)
  if t == str {
    return (val, .._default-fonts)
  }
  if t == dictionary {
    let list = ()
    for k in ("ascii", "h_ansi", "east_asia", "cs") {
      let f = val.at(k, default: none)
      if f != none and f not in list {
        list.push(f)
      }
    }
    return (..list, .._default-fonts)
  }
  none
}

#let _parse-stroke(b) = {
  if b == none or b == "none" or b == "nil" {
    return none
  }
  if std.type(b) == dictionary {
    let style = b.at("style", default: b.at("val", default: "single"))
    if style == "none" or style == "nil" {
      return none
    }
    let thickness = b.at("size", default: b.at("sz", default: 0.5pt))
    let paint = _parse-color(b.at("color", default: black))
    if paint == none { paint = black }
    let dash-style = if style == "dotted" {
      "dotted"
    } else if style == "dashed" or style == "dash" {
      "dashed"
    } else {
      none
    }
    if dash-style != none {
      return stroke(paint: paint, thickness: thickness, dash: dash-style)
    }
    return stroke(paint: paint, thickness: thickness)
  }
  none
}

#let _parse-inset(m) = {
  if m == none { return 4pt }
  if std.type(m) != dictionary { return m }
  let all-v = m.at("all", default: none)
  let x-v = m.at("x", default: all-v)
  let y-v = m.at("y", default: all-v)
  let res = (:)
  let top-v = m.at("top", default: y-v)
  let bottom-v = m.at("bottom", default: y-v)
  let left-v = m.at("left", default: x-v)
  let right-v = m.at("right", default: x-v)
  if top-v != none { res.insert("top", top-v) }
  if bottom-v != none { res.insert("bottom", bottom-v) }
  if left-v != none { res.insert("left", left-v) }
  if right-v != none { res.insert("right", right-v) }
  if res.len() == 0 { 4pt } else { res }
}

#let _collect-meta(body, kind) = {
  if body == none { return () }
  if body.func() == metadata {
    let v = body.value
    if std.type(v) == dictionary and v.at("__ooxml", default: none) == kind {
      return (v,)
    }
    return ()
  }
  if body.has("children") {
    let out = ()
    for ch in body.children {
      out += _collect-meta(ch, kind)
    }
    return out
  }
  ()
}

#let _apply-run-style(named, body) = {
  let content = body

  if named.at("vanish", default: false) == true {
    return hide(content)
  }
  if named.at("caps", default: false) == true {
    content = upper(content)
  }
  if named.at("small_caps", default: false) == true {
    content = smallcaps(content)
  }

  // 构建 std.text 参数
  let text-args = (:)
  let b = named.at("bold", default: named.at("b", default: none))
  if b == true {
    text-args.insert("weight", "bold")
  } else if b == false {
    text-args.insert("weight", "regular")
  }

  let it = named.at("italic", default: named.at("i", default: none))
  let apply-faux-italic = false
  if it == true {
    text-args.insert("style", "italic")
    apply-faux-italic = true
  } else if it == false {
    text-args.insert("style", "normal")
  }

  let sz = named.at("size", default: named.at("sz", default: none))
  if sz != none {
    text-args.insert("size", sz)
  }

  let col = _parse-color(named.at("color", default: none))
  if col != none {
    text-args.insert("fill", col)
  }

  let fnt = _parse-font(named.at("font", default: named.at("fonts", default: none)))
  if fnt != none {
    text-args.insert("font", fnt)
  }

  let sp = named.at("spacing", default: none)
  if sp != none {
    text-args.insert("tracking", sp)
  }

  if text-args.len() > 0 {
    content = _std-text(..text-args, content)
  }
  if apply-faux-italic {
    content = box(skew(ax: -12deg, reflow: true, content))
  }

  // 下划线
  let u = named.at("underline", default: named.at("u", default: none))
  if u == true {
    content = _std-underline(content)
  } else if std.type(u) == str and u != "none" {
    content = _std-underline(content)
  } else if std.type(u) == dictionary {
    let ucol = _parse-color(u.at("color", default: none))
    if ucol != none {
      content = _std-underline(stroke: ucol, content)
    } else {
      content = _std-underline(content)
    }
  }

  // 删除线
  if named.at("strike", default: false) == true or named.at("dstrike", default: false) == true {
    content = _std-strike(content)
  }

  // 高亮与底纹
  let hl = _parse-color(named.at("highlight", default: none))
  if hl != none {
    content = _std-highlight(fill: hl, content)
  }
  let bg = _parse-color(named.at("bg", default: named.at("shading", default: none)))
  if bg != none {
    content = _std-highlight(fill: bg, content)
  }

  // 上下标
  let va = named.at("vert", default: named.at("script", default: none))
  if va == "superscript" {
    content = super(content)
  } else if va == "subscript" {
    content = sub(content)
  }

  content
}

#let _heading-size(level) = {
  let sizes = (22pt, 16pt, 13.5pt, 12pt, 11pt, 10.5pt, 10pt, 10pt, 10pt)
  let idx = calc.max(0, calc.min(level - 1, sizes.len() - 1))
  sizes.at(idx)
}

#let _preview-rules(body) = {
  set _std-text(font: _default-fonts, size: 10.5pt, lang: "zh")
  set par(leading: 0.65em, spacing: 0.5em)
  // CJK 字体通常缺少真斜体，使用行内轻度倾斜模拟 Word 伪斜体效果
  show emph: it => box(skew(ax: -12deg, reflow: true, it.body))
  // 让 DSL 的 `~~删除线~~` 在 Typst 中也渲染为真正的删除线
  show regex("\u{00a0}\u{00a0}[^\u{00a0}]+\u{00a0}\u{00a0}"): it => _std-strike(
    it.text.trim("\u{00a0}"),
  )
  // 代码反引号轻微美化，接近 Word 等宽代码风格
  show raw.where(block: false): it => box(
    fill: rgb("#F3F4F6"),
    inset: (x: 2.5pt, y: 0pt),
    outset: (y: 1.5pt),
    radius: 2pt,
    _std-text(font: _mono-fonts, size: 0.92em, it),
  )
  body
}

// ============================================================================
// 3. 块级 DSL 元素实现
// ============================================================================

#let sect(..args) = metadata((__ooxml: "sect", args: args.named()))

#let doc(..args, body) = {
  let sects = _collect-meta(body, "sect")
  let page-args = (paper: "a4")

  if sects.len() > 0 {
    let s = sects.last().args
    let w = s.at("width", default: none)
    let h = s.at("height", default: none)
    if w != none and h != none {
      let _ = page-args.remove("paper")
      page-args.insert("width", w)
      page-args.insert("height", h)
    }
    let m = s.at("margins", default: none)
    if std.type(m) == dictionary {
      let pm = (:)
      for k in ("top", "right", "bottom", "left") {
        let v = m.at(k, default: m.at("all", default: none))
        if v != none { pm.insert(k, v) }
      }
      if pm.len() > 0 {
        page-args.insert("margin", pm)
      }
    }
    let cols = s.at("cols", default: none)
    if std.type(cols) == int {
      page-args.insert("columns", cols)
    } else if std.type(cols) == dictionary {
      let n = cols.at("num", default: 1)
      if n > 1 { page-args.insert("columns", n) }
    }
  }

  set std.page(..page-args)
  _preview-rules(body)
}

#let p(..args, body) = {
  let named = args.named()
  let content = body

  if named.at("page_break_before", default: false) == true {
    _std-pagebreak(weak: true)
  }

  // 段落默认 rPr
  let rpr = named.at("rpr", default: none)
  if std.type(rpr) == dictionary {
    content = _apply-run-style(rpr, content)
  }

  // Heading1..9 样式支持
  let style = named.at("style", default: none)
  let is-heading = false
  if std.type(style) == str and style.starts-with("Heading") {
    let lvl = int(style.slice(7))
    content = _std-text(size: _heading-size(lvl), weight: "bold", content)
    is-heading = true
  }

  // 列表缩进与项目符号
  let lst = named.at("list", default: named.at("num", default: none))
  let extra-left = 0pt
  if std.type(lst) == dictionary {
    let lvl = lst.at("level", default: 0)
    let id = lst.at("id", default: 1)
    let bullet = if calc.rem(id, 2) == 1 {
      if lvl == 0 { "•" } else if lvl == 1 { "◦" } else { "▪" }
    } else {
      "▪"
    }
    extra-left = (lvl + 1) * 16pt
    content = grid(
      columns: (12pt, 1fr),
      column-gutter: 4pt,
      [#bullet], content,
    )
  }

  // 行距与首行缩进
  let par-args = (:)
  let align-val = named.at("align", default: none)
  if _is-justified(align-val) {
    par-args.insert("justify", true)
  }
  let fl = named.at("first_line", default: none)
  if fl != none and fl != 0pt {
    content = _std-h(fl) + content
  }
  let hg = named.at("hanging", default: none)
  if hg != none {
    par-args.insert("hanging-indent", hg)
  }
  let line-val = named.at("line", default: none)
  if line-val != none {
    let lt = std.type(line-val)
    if lt == int or lt == float {
      par-args.insert("leading", calc.max(0.35em, (line-val - 0.55) * 1em))
    } else if lt == length {
      par-args.insert("leading", calc.max(0.35em, line-val - 10pt))
    }
  }

  // 背景底纹与段落边框
  let bg = _parse-color(named.at("bg", default: named.at("shading", default: none)))
  let bdrs = named.at("borders", default: named.at("border", default: none))
  let stroke-val = none
  if std.type(bdrs) == dictionary {
    let all-b = bdrs.at("all", default: none)
    if all-b != none {
      stroke-val = _parse-stroke(all-b)
    } else {
      let s = (:)
      for k in ("top", "bottom", "left", "right") {
        let b = bdrs.at(k, default: none)
        if b != none { s.insert(k, _parse-stroke(b)) }
      }
      if s.len() > 0 { stroke-val = s }
    }
  }

  let before = named.at("before", default: named.at("space_before", default: if is-heading { 10pt } else { 0pt }))
  let after = named.at("after", default: named.at("space_after", default: if is-heading { 8pt } else { 4pt }))
  let ind-left = named.at("left", default: named.at("indent_left", default: 0pt)) + extra-left
  let ind-right = named.at("right", default: named.at("indent_right", default: 0pt))
  let halign = _parse-halign(align-val)

  let blk = {
    set par(..par-args)
    let inner = if halign != none { align(halign, content) } else { content }
    if bg != none or stroke-val != none {
      block(
        width: 100%,
        fill: bg,
        stroke: stroke-val,
        inset: (x: 6pt, y: 4pt),
        breakable: not named.at("keep_lines", default: false),
        inner,
      )
    } else {
      block(
        width: 100%,
        above: before,
        below: after,
        breakable: not named.at("keep_lines", default: false),
        if ind-left != 0pt or ind-right != 0pt {
          pad(left: ind-left, right: ind-right, inner)
        } else {
          inner
        },
      )
    }
  }

  if bg != none or stroke-val != none {
    block(width: 100%, above: before, below: after, pad(left: ind-left, right: ind-right, blk))
  } else {
    blk
  }
}

#let h(..args, body) = {
  let pos = args.pos()
  let named = args.named()
  let level = if "level" in named { named.at("level") } else if pos.len() > 0 { pos.at(0) } else { 1 }
  let merged = named
  let _ = merged.remove("level", default: none)
  if "style" not in merged {
    merged.insert("style", "Heading" + str(level))
  }
  p(..merged, body)
}

#let pagebreak() = _std-pagebreak(weak: true)

// ============================================================================
// 4. 行内 DSL 元素实现
// ============================================================================

#let r(..args, body) = _apply-run-style(args.named(), body)
#let text = r
#let t(s) = [#s]

#let br(..args) = {
  let named = args.named()
  let pos = args.pos()
  let ty = named.at("type", default: if pos.len() > 0 { pos.at(0) } else { none })
  if ty == "page" {
    _std-pagebreak(weak: true)
  } else if ty == "column" {
    colbreak(weak: true)
  } else {
    linebreak()
  }
}

#let tab() = _std-h(2em)
#let cr() = linebreak()
#let nbhyphen() = [‑]
#let shy() = []

#let sym(..args) = {
  let named = args.named()
  let pos = args.pos()
  let font = named.at("font", default: if pos.len() > 0 { pos.at(0) } else { none })
  let code = named.at("char", default: if pos.len() > 1 { pos.at(1) } else { "2022" })
  let glyph = if code == "F0FC" { "✓" } else if code == "F0FB" { "✗" } else { "•" }
  if font != none {
    _std-text(font: (font, .._default-fonts), glyph)
  } else {
    [#glyph]
  }
}

#let link(..args, body) = {
  let named = args.named()
  let id = named.at("id", default: none)
  if std.type(id) == str and (id.starts-with("http://") or id.starts-with("https://")) {
    _std-link(id, body)
  } else {
    body
  }
}

#let fld(..args, body) = {
  let named = args.named()
  let pos = args.pos()
  let instr = named.at("instr", default: if pos.len() > 0 { pos.at(0) } else { "" })
  if body == [] and instr.trim() == "PAGE" {
    context counter(page).display()
  } else {
    body
  }
}

#let fld_char(..args) = []
#let instr(..args) = []
#let bookmark_start(..args) = []
#let bookmark_end(..args) = []

#let footnote(..args) = {
  let named = args.named()
  let pos = args.pos()
  let id = named.at("id", default: if pos.len() > 0 { pos.at(0) } else { "1" })
  super(_std-text(size: 0.75em, fill: rgb("#2563EB"), "[" + str(id) + "]"))
}

#let endnote(..args) = {
  let named = args.named()
  let pos = args.pos()
  let id = named.at("id", default: if pos.len() > 0 { pos.at(0) } else { "1" })
  super(_std-text(size: 0.75em, fill: rgb("#7C3AED"), "[" + str(id) + "]"))
}

#let img(..args) = {
  let named = args.named()
  let pos = args.pos()
  let id = named.at("id", default: if pos.len() > 0 { pos.at(0) } else { "rId?" })
  let w = named.at("width", default: 120pt)
  let h = named.at("height", default: 72pt)
  let name = named.at("name", default: "Image")
  let descr = named.at("desc", default: named.at("descr", default: none))

  context {
    let rels = _ooxml-rels.get()
    if id in rels {
      _std-image(rels.at(id), width: w, height: h)
    } else {
      box(
        width: w,
        height: h,
        fill: rgb("#F8FAFC"),
        stroke: (paint: rgb("#94A3B8"), thickness: 0.8pt, dash: "dashed"),
        radius: 3pt,
        align(center + horizon, stack(
          spacing: 3pt,
          _std-text(size: 8.5pt, weight: "bold", fill: rgb("#334155"), name),
          if descr != none {
            _std-text(size: 7.5pt, fill: rgb("#64748B"), descr)
          },
          _std-text(size: 7pt, fill: rgb("#94A3B8"), id),
        )),
      )
    }
  }
}

#let xml(raw) = context {
  if _ooxml-show-xml.get() {
    box(
      fill: rgb("#FEF3C7"),
      stroke: 0.5pt + rgb("#F59E0B"),
      inset: (x: 3pt, y: 1pt),
      radius: 2pt,
      _std-text(
        size: 7.5pt,
        font: ("Consolas", "Menlo", "Courier New"),
        fill: rgb("#92400E"),
        raw,
      ),
    )
  }
}

// ============================================================================
// 5. 表格 DSL 元素实现（自动计算 colspan 与 vmerge -> rowspan）
// ============================================================================

#let cell(..args, body) = metadata((__ooxml: "cell", args: args.named(), body: body))
#let row(..args, body) = metadata((__ooxml: "row", args: args.named(), body: body))

#let tbl(..args, body) = {
  let named = args.named()
  let rows-meta = _collect-meta(body, "row")
  if rows-meta.len() == 0 { return [] }

  // 1) 提取每行的单元格并构建逻辑列网格，用于把 Word 的 vmerge(restart/continue) 转成 Typst rowspan
  let parsed-rows = rows-meta.map(rm => {
    let cells = _collect-meta(rm.body, "cell")
    (args: rm.args, cells: cells)
  })

  // 计算最大列数
  let max-cols = 0
  for r-item in parsed-rows {
    let col-count = 0
    for c in r-item.cells {
      col-count += c.args.at("colspan", default: c.args.at("span", default: 1))
    }
    if col-count > max-cols { max-cols = col-count }
  }
  if max-cols == 0 { return [] }

  // 记录每个 (row_idx, cell_idx) 的起始列与 rowspan，以及是否被上方 vmerge 吸收
  let grid-origin = (:) // "col" -> (r-idx, c-idx)
  let rowspans = (:)    // "r:c" -> int
  let skipped = (:)     // "r:c" -> true

  for (r-idx, r-item) in parsed-rows.enumerate() {
    let col = 0
    for (c-idx, c) in r-item.cells.enumerate() {
      let span = c.args.at("colspan", default: c.args.at("span", default: 1))
      let vm = c.args.at("vmerge", default: none)
      let key = str(r-idx) + ":" + str(c-idx)
      let col-key = str(col)
      if vm == "continue" and col-key in grid-origin {
        let orig = grid-origin.at(col-key)
        let orig-key = str(orig.at(0)) + ":" + str(orig.at(1))
        rowspans.insert(orig-key, rowspans.at(orig-key, default: 1) + 1)
        skipped.insert(key, true)
      } else {
        rowspans.insert(key, 1)
        if vm == "restart" {
          grid-origin.insert(col-key, (r-idx, c-idx))
        } else {
          let _ = grid-origin.remove(col-key, default: none)
        }
      }
      col += span
    }
  }

  // 2) 计算列宽
  let raw-cols = named.at("cols", default: none)
  let columns-spec = if std.type(raw-cols) == array and raw-cols.len() == max-cols {
    let tbl-w = named.at("width", default: none)
    if tbl-w == 100% {
      // 按列宽比例自适应铺满容器宽度
      raw-cols.map(w => if std.type(w) == length { (w / 1pt) * 1fr } else { 1fr })
    } else {
      raw-cols
    }
  } else {
    range(max-cols).map(_ => 1fr)
  }

  // 3) 表格边框、底纹、内边距
  let bdrs = named.at("borders", default: named.at("border", default: none))
  let table-stroke = if std.type(bdrs) == dictionary {
    let all-b = bdrs.at("all", default: none)
    if all-b != none {
      _parse-stroke(all-b)
    } else {
      let top-s = _parse-stroke(bdrs.at("top", default: bdrs.at("inside_h", default: none)))
      if top-s != none { top-s } else { 0.5pt + rgb("#CCCCCC") }
    }
  } else {
    none
  }

  let table-inset = _parse-inset(named.at("padding", default: named.at("cell_margins", default: 5pt)))
  let table-fill = _parse-color(named.at("bg", default: named.at("shading", default: none)))

  // 4) 构建 Typst table.cell 列表（区分表头行与数据行）
  let header-cells = ()
  let body-cells = ()

  for (r-idx, r-item) in parsed-rows.enumerate() {
    let is-header = r-item.args.at("header", default: false) == true
    let row-h = r-item.args.at("height", default: none)
    for (c-idx, c) in r-item.cells.enumerate() {
      let key = str(r-idx) + ":" + str(c-idx)
      if key in skipped { continue }

      let ca = c.args
      let c-args = (:)
      let cs = ca.at("colspan", default: ca.at("span", default: 1))
      let rs = rowspans.at(key, default: 1)
      if cs > 1 { c-args.insert("colspan", cs) }
      if rs > 1 { c-args.insert("rowspan", rs) }

      let c-fill = _parse-color(ca.at("bg", default: ca.at("shading", default: none)))
      if c-fill != none { c-args.insert("fill", c-fill) }

      let va = _parse-valign(ca.at("valign", default: none))
      if va != none { c-args.insert("align", left + va) }

      let c-pad = ca.at("padding", default: ca.at("margins", default: none))
      if c-pad != none { c-args.insert("inset", _parse-inset(c-pad)) }

      let c-bdr = ca.at("borders", default: ca.at("border", default: none))
      if std.type(c-bdr) == dictionary {
        let s = (:)
        for side in ("top", "bottom", "left", "right") {
          if side in c-bdr {
            s.insert(side, _parse-stroke(c-bdr.at(side)))
          }
        }
        if s.len() > 0 { c-args.insert("stroke", s) }
      }

      let cell-content = if row-h != none {
        box(height: auto, c.body)
      } else {
        c.body
      }

      let tc = _std-table.cell(..c-args, cell-content)
      if is-header {
        header-cells.push(tc)
      } else {
        body-cells.push(tc)
      }
    }
  }

  let tbl-node = _std-table(
    columns: columns-spec,
    align: left,
    inset: table-inset,
    stroke: table-stroke,
    fill: table-fill,
    ..if header-cells.len() > 0 { (_std-table.header(..header-cells),) } else { () },
    ..body-cells,
  )

  let halign = _parse-halign(named.at("align", default: none))
  let wrapped = if halign != none { align(halign, tbl-node) } else { tbl-node }
  block(width: 100%, above: 6pt, below: 8pt, wrapped)
}

// ============================================================================
// 6. 一键预览未修改 `.otml` 文件的 Scope 与入口函数
// ============================================================================

#let ooxml-scope = (
  // 元素函数
  doc: doc,
  p: p,
  h: h,
  r: r,
  text: text,
  t: t,
  tbl: tbl,
  row: row,
  cell: cell,
  sect: sect,
  br: br,
  pagebreak: pagebreak,
  tab: tab,
  cr: cr,
  nbhyphen: nbhyphen,
  shy: shy,
  sym: sym,
  link: link,
  fld: fld,
  fld_char: fld_char,
  instr: instr,
  footnote: footnote,
  endnote: endnote,
  bookmark_start: bookmark_start,
  bookmark_end: bookmark_end,
  img: img,
  xml: xml,
  // 枚举与颜色常量
  both: both,
  justify: justify,
  distribute: distribute,
  start: start,
  end: end,
  single: single,
  double: double,
  dotted: dotted,
  dashed: dashed,
  dash: dash,
  wave: wave,
  nil: nil,
  fixed: fixed,
  autofit: autofit,
  exact: exact,
  atLeast: atLeast,
  at_least: at_least,
  restart: restart,
  portrait: portrait,
  landscape: landscape,
  nextPage: nextPage,
  continuous: continuous,
  evenPage: evenPage,
  oddPage: oddPage,
  nextColumn: nextColumn,
  default: default,
  first: first,
  even: even,
  page: page,
  column: column,
  textWrapping: textWrapping,
  all: all,
  begin: begin,
  separate: separate,
  baseline: baseline,
  superscript: superscript,
  subscript: subscript,
  sup: sup,
  sub: sub,
  clear: clear,
  solid: solid,
  pct15: pct15,
  tbRl: tbRl,
  btLr: btLr,
  lrTb: lrTb,
  dot: dot,
  hyphen: hyphen,
  underscore: underscore,
  cyan: cyan,
  magenta: magenta,
  grey: grey,
  darkBlue: darkBlue,
  darkCyan: darkCyan,
  darkGreen: darkGreen,
  darkMagenta: darkMagenta,
  darkRed: darkRed,
  darkYellow: darkYellow,
  darkGray: darkGray,
  lightGray: lightGray,
)

/// 直接渲染一段 OpenXML-Typst DSL 源码（通常配合 `read("xxx.otml")` 使用）。
/// - `source`: DSL 文本字符串
/// - `rels`: 可选图片关系映射，例如 `(rId6: "../assets/arch.png")`
/// - `show_raw_xml`: 是否在预览中高亮显示 `#xml(...)` 透传片段
#let preview(source, rels: (:), show_raw_xml: false) = {
  _ooxml-rels.update(rels)
  _ooxml-show-xml.update(show_raw_xml)
  _preview-rules(eval(source, mode: "markup", scope: ooxml-scope))
}
