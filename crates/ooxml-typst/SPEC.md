# OpenXML-Typst DSL Specification (`v0.1`)

**OpenXML-Typst**（简称 **OTML**）是面向 OpenXML WordprocessingML (`word/document.xml`) 设计的 Typst 风格领域特定语言（DSL），以“**高可读性、极低 Token 占用、与 OpenXML 1:1 双向无损互转**”为核心目标。

---

## 1. 核心设计哲学

每个 OpenXML 元素统一映射为 Typst 函数调用形态：

```typst
#节点名(属性/参数)[子节点/文本内容]
```

| OpenXML 结构 | DSL 语法 | 说明 |
|---|---|---|
| `<w:pPr>`, `<w:rPr>`, `<w:tblPr>`, `<w:tcPr>`, `<w:sectPr>` 与 XML 属性 | `(...)` 括号参数 | 命名键值对 `key: value` 或位置参数 |
| 子元素、文本节点 `<w:t>` | `[...]` 方括号内容 | 块级容器或行内容器 |
| 无属性节点 | 省略 `(...)` | 如 `#p[普通段落]`、`#row[#cell[A]]` |
| 自闭合叶子节点 | 省略 `[...]` | 如 `#br()`、`#tab()`、`#sect(...)` |
| 任意未内置建模的 ECMA-376 标签 | `#xml('...')` / `raw: '...'` | 100% 无损保留与回写 |

同时支持两种顶层形态：
- **完整文档模式**：以 `#doc(...)[...]` 为根，对应 `<w:document ...><w:body>...</w:body></w:document>`。
- **片段模式（Fragment）**：直接书写 `#p[...]`、`#tbl[...]` 等块元素，直接对应 `<w:p>...</w:p>`、`<w:tbl>...</w:tbl>`，无需冗余文档外壳。

---

## 2. 词法与文法（EBNF）

DSL 采用类似 Typst 的**双模式语法**：**内容模式（Markup/Content Mode）** 与 **参数模式（Code/Argument Mode）**。

```ebnf
Root          := Document | Block* ;
Document      := "#doc" Args? BlockContent ;

BlockContent  := "[" Block* "]" ;
Block         := Paragraph | Heading | Table | Section | PageBreak
               | BookmarkStart | BookmarkEnd | RawXml ;

Paragraph     := "#p" Args? InlineContent ;
Heading       := "#h" Args InlineContent ;
PageBreak     := "#pagebreak" ("(" ")")? ;
Table         := "#tbl" Args? "[" TableRow* "]" ;
TableRow      := "#row" Args? "[" TableCell* "]" ;
TableCell     := "#cell" Args? (BlockContent | InlineContent) ;
Section       := "#sect" Args? ;
BookmarkStart := "#bookmark_start" Args ;
BookmarkEnd   := "#bookmark_end" Args ;
RawXml        := "#xml" "(" String ")" ;

InlineContent := "[" InlineNode* "]" ;
InlineNode    := PlainText | Escape | BoldSugar | ItalicSugar | StrikeSugar | CodeSugar
               | Run | ExplicitText | Break | Tab | Cr | NbHyphen | Shy
               | Sym | Image | Footnote | Endnote | FldChar | Instr
               | Hyperlink | SimpleField | BookmarkStart | BookmarkEnd | RawXml ;

Run           := ("#r" | "#text") Args? "[" RunItem* "]" ;
BoldSugar     := "*" InlineNode+ "*" ;
ItalicSugar   := "_" InlineNode+ "_" ;      (* 不在 ASCII 字母数字内部触发，如 foo_bar *)
StrikeSugar   := "~~" InlineNode+ "~~" ;
CodeSugar     := "`" [^`\n\]]+ "`" ;

Args          := "(" (Arg ("," Arg)* ","?)? ")" ;
Arg           := (Key ":")? Value ;
Key           := Ident | DoubleString ;

Value         := DoubleString | SingleString | Bool | NumberUnit | RgbCall
               | Ident | Dict | List ;
Dict          := "(" Key ":" Value ("," Key ":" Value)* ","? ")" ;
List          := "(" (Value ("," Value)* ","?)? ")" ;
RgbCall       := "rgb" "(" (DoubleString | Int "," Int "," Int) ")" ;
NumberUnit    := ("+" | "-")? Digits ("." Digits)? Unit? ;
Unit          := "pt" | "in" | "cm" | "mm" | "px" | "twip" | "dxa" | "hp" | "ep" | "emu" | "%" | "pct" | "x" | "auto" ;
```

### 注释与转义
- **注释**：支持 `// 行注释` 与 `/* 块注释（支持嵌套）*/`。在内容模式中，位于 `:` 后的 `//`（如 `https://example.com`）不会被误判为注释。
- **内容转义**：在 `[...]` 内容模式中，反斜杠 `\` 用于转义标记字符：`\#`、`\[`、`\]`、`\*`、`\_`、`~`（`\~`）、`` \` ``、`\\`、`\ `（强制保留字面空格）。
- **单引号原始字符串**：参数模式支持 `'...'` 单引号字符串（仅转义 `\'` 与 `\\`），专用于 `#xml('<w:proofErr w:type="spellStart"/>')` 等嵌入 XML 场景，避免双引号转义噪音。

---

## 3. 空白字符规则（确定性往返）

1. **块级容器**（`#doc[...]`、`#tbl[...]`、`#row[...]`、显式块模式 `#cell[...]`）：元素之间的空白与缩进均被忽略。
2. **单行行内容器**（`[` 后**未紧跟换行**）：内部每个空格严格按字面保留，例如 `#r[ world]` -> `<w:t xml:space="preserve"> world</w:t>`。
3. **多行行内容器**（`[` 后紧跟换行）：
   - 自动剥离 `[` 后的首行换行+缩进，以及 `]` 前的尾行换行+缩进。
   - 元素与元素之间（或元素之后的换行缩进）的排版换行自动剥离：
     ```typst
     #p(align: "center")[
       #r(bold: true, color: "FF0000", size: 24pt)[你好，世界]
       ，这是普通文字。
     ]
     ```
     不会在 `你好，世界` 与 `，这是普通文字。` 之间插入多余空格。
   - 纯文本跨行自动折叠为单个空格。
4. **严格字面文本**：需要保留换行、制表符、空文本或包含 `//`/`/*` 的文本时，使用 `#t("...")`（对应 `<w:t>`）。

---

## 4. 类型与单位换算系统

| 类别 | DSL 写法 | OpenXML 换算公式 | 反向序列化规则 |
|---|---|---|---|
| **长度（twips / dxa）** | `12pt`, `1in`, `2.54cm`, `210mm`, `16px`, `720dxa`, `720twip` | `1pt = 20`, `1in = 1440`, `1cm ≈ 567`, `1mm ≈ 56.693`, `1px = 15` | 20/10 整数倍输出 `pt`，否则无损输出 `dxa` |
| **字号（half-points）** | `24pt`, `10.5pt`, `48hp` | `w:sz = pt * 2`（如 `24pt` -> `48`，五号 `10.5pt` -> `21`） | 恒精确输出 `pt`（`21` -> `10.5pt`） |
| **边框线宽（eighth-points）** | `0.5pt`, `1pt`, `4ep` | `w:sz = pt * 8`（`0.5pt` -> `4`, `1pt` -> `8`） | 精确输出 `pt` |
| **表格宽度** | `100%`, `50%`, `120pt`, `auto`, `nil` | `100%` -> `w="5000" type="pct"`；长度 -> `type="dxa"` | 对应 `%` / `pt` / `dxa` / `auto` / `nil` |
| **行距** | `1.5x` / `1.5`、`24pt`（可配 `line_rule: atLeast`） | `1.5x` -> `line="360" lineRule="auto"`；`24pt` -> `line="480" lineRule="exact"` | `auto` 输出 `x`（或 `auto`），其余输出 `pt`/`dxa` |
| **图片尺寸（EMU）** | `100pt`, `5cm`, `2in`, `100px`, `914400emu` | `1in = 914400`, `1cm = 360000`, `1pt = 12700`, `1px = 9525` | 整除输出 `in`/`cm`/`mm`/`pt`，否则无损输出 `emu` |
| **颜色** | `red`, `blue`, `auto`, `"FF0000"`, `"#F00"`, `rgb(255, 0, 0)` | 统一规范化为 6 位大写十六进制 `"FF0000"` 或 `"auto"` | 默认可转为标准颜色名（可用 `--hex-colors` 关闭） |

内置命名颜色：`auto`, `black`, `white`, `red`, `green`, `lime`, `blue`, `yellow`, `cyan`/`aqua`, `magenta`/`fuchsia`, `gray`/`grey`, `silver`, `maroon`, `olive`, `navy`, `purple`, `teal`, `orange`。

---

## 5. 元素 1:1 映射表

### 5.1 段落与标题：`#p` / `#h`

| DSL 参数 | OpenXML (`<w:pPr>`) | 示例 |
|---|---|---|
| `style` | `<w:pStyle w:val="..."/>` | `style: "Normal"`（`#h(1)` 等价于 `style: "Heading1"`） |
| `align` | `<w:jc w:val="..."/>` | `align: center`（支持 `left`/`center`/`right`/`both`/`justify`/`distribute`） |
| `before` / `space_before`, `after` / `space_after`, `line`, `line_rule` | `<w:spacing .../>` | `before: 6pt, after: 12pt, line: 1.5x` |
| `left`, `right`, `first_line`, `hanging` | `<w:ind .../>` | `first_line: 24pt, left: 12pt` |
| `list` / `num` | `<w:numPr><w:ilvl/><w:numId/></w:numPr>` | `list: (id: 1, level: 0)` |
| `outline` | `<w:outlineLvl w:val="..."/>` | `outline: 0` |
| `keep_next`, `keep_lines`, `page_break_before`, `bidi` | 对应布尔开关元素 | `keep_next: true` |
| `bg` / `shading` | `<w:shd .../>` | `bg: "F2F2F2"` 或 `bg: (val: clear, fill: "F2F2F2")` |
| `borders` / `border` | `<w:pBdr>...</w:pBdr>` | `borders: (bottom: (style: single, size: 1pt, color: gray))` |
| `tabs` | `<w:tabs><w:tab .../></w:tabs>` | `tabs: ((pos: 72pt, val: right, leader: dot))` |
| `rpr` | `<w:pPr><w:rPr>...</w:rPr></w:pPr>` | `rpr: (size: 10.5pt)` |
| `sect` | `<w:pPr><w:sectPr>...</w:sectPr></w:pPr>` | 段落内分节符属性 |
| `attrs` / `raw` | `<w:p>` 额外属性 / 未建模 `<w:pPr>` 子节点 | 无损透传 |

### 5.2 文本片段与样式：`#r` / `#text`

| DSL 参数 | OpenXML (`<w:rPr>`) | 示例 |
|---|---|---|
| `style` | `<w:rStyle w:val="..."/>` | `style: "Emphasis"` |
| `font` / `fonts` | `<w:rFonts .../>` | `font: "宋体"` 或 `font: (ascii: "Calibri", east_asia: "宋体")` |
| `bold`/`b`, `bold_cs`, `italic`/`i`, `italic_cs` | `<w:b/>`, `<w:i/>`（`false` -> `w:val="0"`） | `bold: true, italic: false` |
| `underline` / `u` | `<w:u w:val="..." w:color="..."/>` | `underline: true` / `underline: wave` / `underline: (style: double, color: red)` |
| `strike`, `dstrike`, `caps`, `small_caps`, `vanish` | 对应开关元素 | `strike: true` |
| `color` | `<w:color w:val="..."/>` | `color: red` / `color: "FF0000"` |
| `size` / `sz`, `size_cs` | `<w:sz w:val="..."/>`, `<w:szCs/>` | `size: 24pt` |
| `highlight` | `<w:highlight w:val="..."/>` | `highlight: yellow` |
| `bg` / `shading` | `<w:shd .../>` | `bg: "FFFFCC"` |
| `vert` / `script` | `<w:vertAlign w:val="..."/>` | `vert: superscript` / `vert: subscript` |
| `spacing` | `<w:spacing w:val="..."/>` | `spacing: 1pt` |
| `lang` | `<w:lang .../>` | `lang: (val: "en-US", east_asia: "zh-CN")` |
| `attrs` / `raw` | `<w:r>` 额外属性 / 未建模 `<w:rPr>` 子节点 | 无损透传 |

### 5.3 行内语法糖与合并规则
- `*...*`：向内部所有 run 注入 `bold: true`（不覆盖内部显式设置的 `bold: false`）。因此 `*#text(color: red, size: 24pt)[你好，世界]*` 会合并为**单个** `<w:r>`！
- `_..._`：向内部注入 `italic: true`（遵循词边界规则，代码标识符如 `foo_bar` 不会被误解析）。
- `~~...~~`：向内部注入 `strike: true`（双波浪线，避免误伤中文范围 `1~3月`）。
- `` `...` ``：等宽字体 `Consolas` 的原始代码片段。

### 5.4 特殊行内与 Run 子节点
- `#br()` / `#br(type: page)` / `#br(type: column, clear: all)` <-> `<w:br .../>`
- `#pagebreak()` <-> `<w:p><w:r><w:br w:type="page"/></w:r></w:p>`（块级）或 `<w:r><w:br w:type="page"/></w:r>`（行内）
- `#tab()`, `#cr()`, `#nbhyphen()`, `#shy()` <-> `<w:tab/>`, `<w:cr/>`, `<w:noBreakHyphen/>`, `<w:softHyphen/>`
- `#sym(font: "Wingdings", char: "F0FC")` <-> `<w:sym .../>`
- `#link(id: "rId1", anchor: "sec1", tooltip: "...")[...]` <-> `<w:hyperlink ...>...</w:hyperlink>`
- `#fld("PAGE")[1]` <-> `<w:fldSimple w:instr="PAGE">...</w:fldSimple>`
- `#fld_char(type: begin)` / `#instr(" PAGE ")` <-> `<w:fldChar/>` / `<w:instrText>`
- `#footnote("1")` / `#endnote("1")` <-> `<w:footnoteReference/>` / `<w:endnoteReference/>`
- `#bookmark_start(id: "0", name: "sec1")` / `#bookmark_end("0")` <-> `<w:bookmarkStart/>` / `<w:bookmarkEnd/>`
- `#img(id: "rId6", width: 120pt, height: 60pt, name: "Logo", desc: "...")` <-> `<w:drawing><wp:inline>...</wp:inline></w:drawing>`

### 5.5 表格：`#tbl` / `#row` / `#cell`
- `#tbl(style, width, align, indent, layout, cols, borders, bg, padding, raw)[#row[...]]`
  - `borders: (all: (...))` 简写展开为 `top`, `bottom`, `left`, `right`, `inside_h`, `inside_v`。
- `#row(height, height_rule, header, cant_split, raw)[#cell[...]]`
- `#cell(width, colspan, vmerge, valign, bg, borders, padding, no_wrap, text_dir, raw)[...]`
  - `vmerge`: `restart`（纵向合并起点）或 `continue`（被合并续格）。
  - 内容区支持**显式块模式** `#cell[#p(...)[...]]` 以及**行内简写糖** `#cell[Alice]`（自动包裹为默认段落）。

### 5.6 分节与页面设置：`#sect`
- `#sect(width, height, orient, margins, cols, type, title_page, headers, footers, raw)`
  - `margins: (top, right, bottom, left, header, footer, gutter)`（支持 `all`/`x`/`y` 简写）。
  - `cols`: 整数 `2` 或字典 `(num: 2, space: 36pt, sep: true)`。
  - `headers` / `footers`: `((type: default, id: "rId1"), ...)`。

---

## 6. 无损逃生舱与 ECMA-376 合规输出

1. **任何未知 OpenXML 元素或带有扩展主题属性的节点**（如 `<w:sdt>`, `<w:ins>`, `<w:del>`, `<w:proofErr>`, `<m:oMath>`, 浮动 `<wp:anchor>` 图形、主题色 `w:themeColor` 等）在 `OpenXML -> DSL` 时不会丢失，而是自动降级为 `#xml('...')` 或属性中的 `raw: '...'`，在 `DSL -> OpenXML` 时原样还原。
2. XML 序列化器严格按照 **ECMA-376 WordprocessingML XSD 顺序** 输出 `<w:pPr>`、`<w:rPr>`、`<w:tblPr>`、`<w:trPr>`、`<w:tcPr>`、`<w:sectPr>` 的子元素，并自动为首尾含空白或连续空格的 `<w:t>` 添加 `xml:space="preserve"`。
