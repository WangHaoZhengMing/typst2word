# `ooxml-typst`

用于检查 Word 文档的 Rust 库与命令行工具，支持在 WordprocessingML 与 Typst 风格 DSL 之间转换，也可以直接读取 DOCX，追踪段落、字符和表格属性的来源。

完整语法与映射规范见 [SPEC.md](SPEC.md)。

## 特性一览

- **样式追踪** 支持文档默认值、样式继承、编号、条件表格样式、主题字体和直接格式，保留被覆盖的值与来源
- **Typst 风格语法** 用 `#tag(props)[content]` 表示 OpenXML 属性与子节点
- **双向无损互转**：`DSL <-> AST <-> OpenXML`，既支持完整 `word/document.xml`（`#doc[...]`），也支持独立片段（`#p[...]`、`#tbl[...]`）
- **高频语法糖**：`#h(1)[标题]`、`*加粗*`、`_斜体_`、`~~删除线~~`、`` `代码` ``、`#pagebreak()`、紧凑单元格 `#cell[文本]`
- **完整单位与颜色系统**：`pt`、`in`、`cm`、`mm`、`px`、`dxa`/`twip`、`emu`、`%`、`1.5x` 行距、命名颜色与 `rgb(...)`
- **无损逃生舱**：未建模的 ECMA-376 元素/属性通过 `#xml('...')` 与 `raw:` 原样往返保留
- **现代 Rust 生态集成**：基于 `quick-xml`（XML 解析/转义）、`serde` + `serde_json`（AST 可直接序列化为 JSON/其它格式）、`thiserror`（结构化错误）与 `clap`（CLI）

## 快速开始

### 1. 构建与测试

从 typst2word 仓库根目录运行。

```bash
cargo build --locked -p ooxml-typst --bin ooxml-typst
cargo test --locked -p ooxml-typst
python3 -B -m unittest discover -s .agents/skills/docx-ooxml-inspect/tests
```

### 2. 追踪 DOCX 样式

在仓库根目录运行以下命令。Rust 的 `effective` 命令输出 JSON。表格和段落序号从 1 开始，在各文档部件内分别计数。

```bash
cargo run --locked -p ooxml-typst -- effective report.docx --style Heading1
cargo run --locked -p ooxml-typst -- effective report.docx --table 1 --paragraph 10
cargo run --locked -p ooxml-typst -- effective report.docx --part all-hf
```

使用 [Python 入口](../../.agents/skills/docx-ooxml-inspect/scripts/inspect_docx.py) 可按属性过滤、搜索文字并在终端阅读覆盖链。默认优先使用本机 Rust 程序，缺少或过期时调用 Cargo 构建。可用环境变量 `OOXML_TYPST_BIN` 指定可执行文件。自动模式下找不到可用的 Rust 工具时，`effective` 会提示并回退到 Python。可传 `--engine rust` 强制使用 Rust，或传 `--engine python` 跳过构建。

```bash
inspect=.agents/skills/docx-ooxml-inspect/scripts/inspect_docx.py
python3 "$inspect" effective report.docx --style Heading1 --only keepNext,keepLines,cantSplit
python3 "$inspect" effective report.docx --paragraph 10 --runs --only font,spacing,line --pdf report.word.pdf
```

例如，`keepNext=false [direct pPr ← true @ paragraph style Heading1]` 表示标题样式要求与下一段同页，当前段落显式取消了该设置。DOCX 记录的是排版设置。要核对 Word 实际使用的字体和基线间距，可安装 `pdfplumber`，通过 `--pdf` 指向同一文档由 Word 导出的 PDF。

### 3. DSL 命令

以下示例在 `crates/ooxml-typst/` 目录下运行。

```bash
# DSL -> OpenXML
cargo run -- dsl2xml examples/hello.otml

# 完整文档 DSL -> OpenXML
cargo run -- dsl2xml examples/report.otml

# OpenXML -> DSL
cargo run -- xml2dsl examples/sample.xml

# OpenXML -> 严格显式 DSL（关闭语法糖与命名颜色）
cargo run -- xml2dsl --no-sugar --hex-colors examples/sample.xml

# 双向往返验证（输出字节压缩比）
cargo run -- roundtrip examples/sample.xml
cargo run -- roundtrip examples/report.otml

# 格式化 DSL
cargo run -- fmt examples/hello.otml

# 导出中间 AST 为 JSON（基于 serde_json）
cargo run -- ast examples/hello.otml
```

### 4. 使用 Typst 直接实时预览 DSL

项目内置了 Typst 预览模板 [`templates/ooxml.typ`](templates/ooxml.typ)，且 `xml2dsl` 生成的所有 DSL 均原生兼容 Typst 语法，支持两种零改动预览方式：

#### 方式 A：预览任意未修改的 `.otml` 文件（适合 `xml2dsl` 输出）

```typst
#import "templates/ooxml.typ": preview

// 直接渲染 .otml，可选传入图片 rId 映射或显示 raw XML 调试标签
#preview(read("examples/report.otml"), rels: (:), show_raw_xml: false)
```

```bash
typst compile --root . examples/preview_report.typ report.pdf
typst watch --root . examples/preview_report.typ
```

#### 方式 B：在 `.typ` 中直接 `#import` 并书写 DSL（一稿两用）

```typst
#import "../templates/ooxml.typ": *

#doc[
  #h(1, align: center)[你好，世界]
  #p[*加粗*、_斜体_、~~删除线~~ 与 `等宽代码`]
]
```

同一个 `.typ` 文件既可以用 Typst / Tinymist 实时预览，也可以直接转换为 OpenXML（解析器会自动跳过顶部 `#import` 行）：

```bash
typst compile --root . examples/preview_inline.typ inline.pdf
cargo run -- dsl2xml examples/preview_inline.typ -o document.xml
```

### 5. Rust 库 API

可直接把文件或内存中的 DOCX 传给 `inspect_docx`。返回的 JSON 包含 `paragraphs` 和 `warnings`。

```rust
use ooxml_typst::styles::{Selection, inspect_docx};

fn main() -> Result<(), String> {
    let file = std::fs::File::open("report.docx").map_err(|e| e.to_string())?;
    let select = Selection { style: Some("Heading1"), ..Default::default() };
    let report = inspect_docx(file, "document", select)?;
    println!("{}", report["paragraphs"]);
    Ok(())
}
```

独立 XML 片段可直接用下列转换接口。

```rust
use ooxml_typst::{dsl_to_xml, xml_to_dsl};

fn main() -> ooxml_typst::Result<()> {
    let dsl = r#"
#p(align: "center")[
  *#text(color: red, size: 24pt)[你好，世界]*，这是普通文字。
]
"#;
    let xml = dsl_to_xml(dsl)?;
    println!("{xml}");

    let back_to_dsl = xml_to_dsl(&xml)?;
    println!("{back_to_dsl}");
    Ok(())
}
```
