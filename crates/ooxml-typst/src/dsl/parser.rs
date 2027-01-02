use crate::ast::*;
use crate::error::{Error, Result, Span};

/// Parse a Typst-like OpenXML DSL document or fragment into an `AstRoot`.
pub fn parse_dsl(source: &str) -> Result<AstRoot> {
    let mut parser = DslParser::new(source);
    parser.parse_root()
}

// ============================================================================
// Argument Expression Model
// ============================================================================

#[derive(Debug, Clone)]
enum DslValue {
    String(String),
    Ident(String),
    Bool(bool),
    Number(f64, Option<String>),
    Rgb(u8, u8, u8),
    List(Vec<DslValue>),
    Dict(Vec<(String, DslValue)>),
}

#[derive(Debug, Clone, Default)]
struct Args {
    positional: Vec<(DslValue, Span)>,
    named: Vec<(String, DslValue, Span)>,
}

impl Args {
    fn get_named(&self, keys: &[&str]) -> Option<(&DslValue, Span)> {
        self.named
            .iter()
            .rev()
            .find(|(k, _, _)| keys.contains(&k.as_str()))
            .map(|(_, v, sp)| (v, *sp))
    }

    fn check_known_keys(&self, allowed: &[&str], tag: &str, src: &str) -> Result<()> {
        for (k, _, sp) in &self.named {
            if !allowed.contains(&k.as_str()) {
                return Err(Error::dsl(
                    format!("unknown parameter '{}' on #{}", k, tag),
                    *sp,
                    src,
                ));
            }
        }
        Ok(())
    }
}

// ============================================================================
// Mode-Aware Recursive Descent Parser
// ============================================================================

#[derive(Clone, Copy)]
struct SavePoint {
    pos: usize,
    line: usize,
    col: usize,
}

struct DslParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    col: usize,
}

impl<'a> DslParser<'a> {
    fn new(src: &'a str) -> Self {
        let mut pos = 0;
        if src.starts_with('\u{FEFF}') {
            pos = '\u{FEFF}'.len_utf8();
        }
        Self {
            src,
            bytes: src.as_bytes(),
            pos,
            line: 1,
            col: 1,
        }
    }

    fn save(&self) -> SavePoint {
        SavePoint {
            pos: self.pos,
            line: self.line,
            col: self.col,
        }
    }

    fn restore(&mut self, sp: SavePoint) {
        self.pos = sp.pos;
        self.line = sp.line;
        self.col = sp.col;
    }

    fn span(&self) -> Span {
        Span::new(self.pos, self.line, self.col)
    }

    fn err(&self, msg: impl Into<String>) -> Error {
        Error::dsl(msg, self.span(), self.src)
    }

    fn err_at(&self, msg: impl Into<String>, span: Span) -> Error {
        Error::dsl(msg, span, self.src)
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn peek_char(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn peek_second_char(&self) -> Option<char> {
        let mut it = self.rest().chars();
        it.next()?;
        it.next()
    }

    fn peek_str(&self, s: &str) -> bool {
        self.rest().starts_with(s)
    }

    fn next_char(&mut self) -> Option<char> {
        let ch = self.peek_char()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(ch)
    }

    fn advance_str(&mut self, s: &str) -> bool {
        if self.peek_str(s) {
            for _ in s.chars() {
                self.next_char();
            }
            true
        } else {
            false
        }
    }

    fn skip_ws_and_comments(&mut self) -> Result<()> {
        loop {
            while let Some(c) = self.peek_char() {
                if c.is_whitespace() {
                    self.next_char();
                } else {
                    break;
                }
            }
            if self.peek_str("//") {
                self.skip_line_comment();
            } else if self.peek_str("/*") {
                self.skip_block_comment()?;
            } else {
                break;
            }
        }
        Ok(())
    }

    fn skip_horiz_ws(&mut self) {
        while matches!(self.peek_char(), Some(' ' | '\t')) {
            self.next_char();
        }
    }

    fn skip_line_comment(&mut self) {
        while let Some(c) = self.next_char() {
            if c == '\n' {
                break;
            }
        }
    }

    fn skip_block_comment(&mut self) -> Result<()> {
        let start = self.span();
        self.advance_str("/*");
        let mut depth = 1usize;
        while !self.is_eof() {
            if self.advance_str("/*") {
                depth += 1;
            } else if self.advance_str("*/") {
                depth -= 1;
                if depth == 0 {
                    return Ok(());
                }
            } else {
                self.next_char();
            }
        }
        Err(self.err_at("unterminated block comment", start))
    }

    // ------------------------------------------------------------------------
    // Top-Level Parsing
    // ------------------------------------------------------------------------

    fn parse_root(&mut self) -> Result<AstRoot> {
        // Allow optional Typst `#import ...` prelude lines so `.typ` preview files
        // can be fed directly into `ooxml-typst dsl2xml` without stripping imports.
        loop {
            self.skip_ws_and_comments()?;
            if self.peek_tag_name() == Some("import") {
                self.skip_line_comment();
            } else {
                break;
            }
        }
        if self.is_eof() {
            return Ok(AstRoot::Fragment(Vec::new()));
        }

        // Peek if top-level starts with `#doc`
        if self.peek_tag_name() == Some("doc") {
            let doc = self.parse_doc_node()?;
            self.skip_ws_and_comments()?;
            if !self.is_eof() {
                return Err(self.err("unexpected content after #doc[...]"));
            }
            return Ok(AstRoot::Document(doc));
        }

        let mut blocks = Vec::new();
        loop {
            self.skip_ws_and_comments()?;
            if self.is_eof() {
                break;
            }
            blocks.push(self.parse_block()?);
        }
        Ok(AstRoot::Fragment(blocks))
    }

    fn peek_tag_name(&self) -> Option<&'a str> {
        let r = self.rest();
        let after = r.strip_prefix('#')?;
        let end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(after.len());
        if end == 0 { None } else { Some(&after[..end]) }
    }

    fn parse_tag_name(&mut self) -> Result<(String, Span)> {
        let sp = self.span();
        if !self.advance_str("#") {
            return Err(self.err("expected '#' to start an element"));
        }
        let start = self.pos;
        while let Some(c) = self.peek_char() {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                self.next_char();
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(self.err("expected tag name after '#'"));
        }
        Ok((self.src[start..self.pos].to_string(), sp))
    }

    fn parse_doc_node(&mut self) -> Result<Document> {
        let (tag, tag_span) = self.parse_tag_name()?;
        if tag != "doc" {
            return Err(self.err_at(format!("expected #doc, found #{}", tag), tag_span));
        }
        let args = self.parse_optional_args()?;
        args.check_known_keys(&["xmlns", "attrs"], "doc", self.src)?;

        let mut namespaces = Vec::new();
        if let Some((val, sp)) = args.get_named(&["xmlns"]) {
            let dict = self.expect_dict(val, sp)?;
            for (k, v) in dict {
                let uri = self.expect_string_or_ident(v, sp)?;
                namespaces.push((k.clone(), uri));
            }
        }

        let mut extra_attrs = Vec::new();
        if let Some((val, sp)) = args.get_named(&["attrs"]) {
            let dict = self.expect_dict(val, sp)?;
            for (k, v) in dict {
                let s = self.expect_string_or_ident(v, sp)?;
                extra_attrs.push((k.clone(), s));
            }
        }

        let blocks = if self.peek_char() == Some('[') {
            self.parse_block_content()?
        } else {
            Vec::new()
        };

        Ok(Document {
            namespaces,
            extra_attrs,
            blocks,
        })
    }

    fn parse_block_content(&mut self) -> Result<Vec<Block>> {
        let open_span = self.span();
        if !self.advance_str("[") {
            return Err(self.err("expected '[' to start block content"));
        }
        let mut blocks = Vec::new();
        loop {
            self.skip_ws_and_comments()?;
            if self.advance_str("]") {
                break;
            }
            if self.is_eof() {
                return Err(self.err_at("unclosed '[' in block container", open_span));
            }
            blocks.push(self.parse_block()?);
        }
        Ok(blocks)
    }

    fn parse_block(&mut self) -> Result<Block> {
        self.skip_ws_and_comments()?;
        let (tag, tag_span) = self.parse_tag_name()?;
        match tag.as_str() {
            "p" => {
                let args = self.parse_optional_args()?;
                let (props, attrs) = self.build_paragraph_props(&args, "p", None)?;
                let inlines = if self.peek_char() == Some('[') {
                    self.parse_inline_bracketed()?
                } else {
                    Vec::new()
                };
                Ok(Block::Paragraph(Paragraph {
                    props,
                    attrs,
                    inlines,
                }))
            }
            "h" => {
                let args = self.parse_optional_args()?;
                let level = self.extract_heading_level(&args, tag_span)?;
                let (props, attrs) =
                    self.build_paragraph_props(&args, "h", Some(format!("Heading{}", level)))?;
                let inlines = if self.peek_char() == Some('[') {
                    self.parse_inline_bracketed()?
                } else {
                    Vec::new()
                };
                Ok(Block::Paragraph(Paragraph {
                    props,
                    attrs,
                    inlines,
                }))
            }
            "pagebreak" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&[], "pagebreak", self.src)?;
                Ok(Block::Paragraph(Paragraph {
                    props: ParagraphProps::default(),
                    attrs: Vec::new(),
                    inlines: vec![Inline::Run(Run {
                        props: RunProps::default(),
                        attrs: Vec::new(),
                        items: vec![RunItem::Break {
                            break_type: Some(BreakType::Page),
                            clear: None,
                        }],
                    })],
                }))
            }
            "tbl" => Ok(Block::Table(self.parse_table_after_tag()?)),
            "sect" => {
                let args = self.parse_optional_args()?;
                let sect = self.build_section_props(&args)?;
                Ok(Block::Section(sect))
            }
            "bookmark_start" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&["id", "name"], "bookmark_start", self.src)?;
                let id = self.require_string_arg(&args, &["id"], 0, "bookmark_start", tag_span)?;
                let name =
                    self.require_string_arg(&args, &["name"], 1, "bookmark_start", tag_span)?;
                Ok(Block::BookmarkStart { id, name })
            }
            "bookmark_end" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&["id"], "bookmark_end", self.src)?;
                let id = self.require_string_arg(&args, &["id"], 0, "bookmark_end", tag_span)?;
                Ok(Block::BookmarkEnd { id })
            }
            "xml" => {
                let raw = self.parse_raw_xml_arg(tag_span)?;
                Ok(Block::RawXml(raw))
            }
            other => Err(self.err_at(
                format!(
                    "unexpected block element '#{}' (expected #p, #h, #tbl, #sect, #pagebreak, #bookmark_start, #bookmark_end, or #xml)",
                    other
                ),
                tag_span,
            )),
        }
    }

    // ------------------------------------------------------------------------
    // Tables
    // ------------------------------------------------------------------------

    fn parse_table_after_tag(&mut self) -> Result<Table> {
        let args = self.parse_optional_args()?;
        args.check_known_keys(
            &[
                "style",
                "width",
                "align",
                "indent",
                "layout",
                "cols",
                "borders",
                "border",
                "bg",
                "shading",
                "padding",
                "cell_margins",
                "raw",
            ],
            "tbl",
            self.src,
        )?;

        let mut props = TableProps::default();
        let mut grid_cols = Vec::new();

        if let Some((v, sp)) = args.get_named(&["style"]) {
            props.style = Some(self.expect_string_or_ident(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["width"]) {
            props.width = Some(self.to_table_width(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["align"]) {
            let s = self.expect_string_or_ident(v, sp)?;
            props.align = Some(Alignment::from_ooxml(&s));
        }
        if let Some((v, sp)) = args.get_named(&["indent"]) {
            props.indent = Some(self.to_table_width(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["layout"]) {
            props.layout = Some(self.expect_string_or_ident(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["cols"]) {
            match v {
                DslValue::List(items) => {
                    for it in items {
                        grid_cols.push(self.to_twips(it, sp)?);
                    }
                }
                single => {
                    grid_cols.push(self.to_twips(single, sp)?);
                }
            }
        }
        if let Some((v, sp)) = args.get_named(&["borders", "border"]) {
            props.borders = Some(self.to_table_borders(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["bg", "shading"]) {
            props.shading = Some(self.to_shading(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["padding", "cell_margins"]) {
            props.cell_margins = Some(self.to_cell_margins(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["raw"]) {
            props.raw = self.to_string_list(v, sp)?;
        }

        let mut rows = Vec::new();
        if self.peek_char() == Some('[') {
            let open_span = self.span();
            self.advance_str("[");
            loop {
                self.skip_ws_and_comments()?;
                if self.advance_str("]") {
                    break;
                }
                if self.is_eof() {
                    return Err(self.err_at("unclosed '[' in #tbl", open_span));
                }
                rows.push(self.parse_table_row()?);
            }
        }

        Ok(Table {
            props,
            grid_cols,
            rows,
        })
    }

    fn parse_table_row(&mut self) -> Result<TableRow> {
        let (tag, tag_span) = self.parse_tag_name()?;
        if tag != "row" {
            return Err(self.err_at(
                format!("expected #row inside #tbl, found #{}", tag),
                tag_span,
            ));
        }
        let args = self.parse_optional_args()?;
        args.check_known_keys(
            &["height", "height_rule", "header", "cant_split", "raw"],
            "row",
            self.src,
        )?;

        let mut props = TableRowProps::default();
        if let Some((v, sp)) = args.get_named(&["height"]) {
            props.height = Some(self.to_twips(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["height_rule"]) {
            props.height_rule = Some(self.expect_string_or_ident(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["header"]) {
            props.header = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["cant_split"]) {
            props.cant_split = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["raw"]) {
            props.raw = self.to_string_list(v, sp)?;
        }

        let mut cells = Vec::new();
        if self.peek_char() == Some('[') {
            let open_span = self.span();
            self.advance_str("[");
            loop {
                self.skip_ws_and_comments()?;
                if self.advance_str("]") {
                    break;
                }
                if self.is_eof() {
                    return Err(self.err_at("unclosed '[' in #row", open_span));
                }
                cells.push(self.parse_table_cell()?);
            }
        }

        Ok(TableRow { props, cells })
    }

    fn parse_table_cell(&mut self) -> Result<TableCell> {
        let (tag, tag_span) = self.parse_tag_name()?;
        if tag != "cell" {
            return Err(self.err_at(
                format!("expected #cell inside #row, found #{}", tag),
                tag_span,
            ));
        }
        let args = self.parse_optional_args()?;
        args.check_known_keys(
            &[
                "width", "colspan", "span", "vmerge", "valign", "bg", "shading", "borders",
                "border", "padding", "margins", "no_wrap", "text_dir", "raw",
            ],
            "cell",
            self.src,
        )?;

        let mut props = TableCellProps::default();
        if let Some((v, sp)) = args.get_named(&["width"]) {
            props.width = Some(self.to_table_width(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["colspan", "span"]) {
            props.grid_span = Some(self.expect_u32(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["vmerge"]) {
            let s = self.expect_string_or_ident(v, sp)?;
            props.v_merge = Some(match s.as_str() {
                "restart" => VMerge::Restart,
                "continue" => VMerge::Continue,
                _ => {
                    return Err(self.err_at(
                        format!("invalid vmerge '{}' (expected 'restart' or 'continue')", s),
                        sp,
                    ));
                }
            });
        }
        if let Some((v, sp)) = args.get_named(&["valign"]) {
            props.valign = Some(self.expect_string_or_ident(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["bg", "shading"]) {
            props.shading = Some(self.to_shading(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["borders", "border"]) {
            props.borders = Some(self.to_cell_borders(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["padding", "margins"]) {
            props.margins = Some(self.to_cell_margins(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["no_wrap"]) {
            props.no_wrap = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["text_dir"]) {
            props.text_dir = Some(self.expect_string_or_ident(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["raw"]) {
            props.raw = self.to_string_list(v, sp)?;
        }

        let blocks = if self.peek_char() == Some('[') {
            self.parse_cell_content()?
        } else {
            Vec::new()
        };

        Ok(TableCell { props, blocks })
    }

    /// Cell content supports either explicit block tags (`#p`, `#h`, `#tbl`, ...) or
    /// compact inline sugar (`#cell[Alice]`, `#cell[*Header*]`) which auto-wraps into a Paragraph.
    fn parse_cell_content(&mut self) -> Result<Vec<Block>> {
        let save = self.save();
        self.advance_str("[");
        if self.peek_char() == Some(']') {
            self.advance_str("]");
            return Ok(Vec::new());
        }
        let has_nl_before_close = {
            let s2 = self.save();
            let mut saw_nl = false;
            while let Some(c) = self.peek_char() {
                if c == '\n' {
                    saw_nl = true;
                    self.next_char();
                } else if c.is_whitespace() {
                    self.next_char();
                } else {
                    break;
                }
            }
            let empty_multiline = saw_nl && self.peek_char() == Some(']');
            self.restore(s2);
            empty_multiline
        };
        if has_nl_before_close {
            self.skip_ws_and_comments()?;
            self.advance_str("]");
            return Ok(Vec::new());
        }
        self.skip_ws_and_comments()?;
        let is_block_mode = matches!(
            self.peek_tag_name(),
            Some(
                "p" | "h"
                    | "tbl"
                    | "sect"
                    | "pagebreak"
                    | "bookmark_start"
                    | "bookmark_end"
                    | "xml"
            )
        );
        self.restore(save);

        if is_block_mode {
            self.parse_block_content()
        } else {
            let inlines = self.parse_inline_bracketed()?;
            Ok(vec![Block::Paragraph(Paragraph {
                props: ParagraphProps::default(),
                attrs: Vec::new(),
                inlines,
            })])
        }
    }

    // ------------------------------------------------------------------------
    // Inline Content Parsing (with Markdown/Typst Sugar)
    // ------------------------------------------------------------------------

    fn parse_inline_bracketed(&mut self) -> Result<Vec<Inline>> {
        let open_span = self.span();
        if !self.advance_str("[") {
            return Err(self.err("expected '[' to start inline content"));
        }
        self.consume_multiline_open_indent();
        let inlines = self.parse_inlines_until(None, open_span)?;
        if !self.advance_str("]") {
            return Err(self.err_at("unclosed '[' in inline content", open_span));
        }
        Ok(inlines)
    }

    /// If `[` is immediately followed by optional spaces/tabs and a newline, consume the
    /// newline and indentation of the first content line.
    fn consume_multiline_open_indent(&mut self) {
        let save = self.save();
        self.skip_horiz_ws();
        if self.advance_str("\r\n") || self.advance_str("\n") {
            self.skip_horiz_ws();
        } else {
            self.restore(save);
        }
    }

    fn parse_inlines_until(
        &mut self,
        delimiter: Option<&str>,
        open_span: Span,
    ) -> Result<Vec<Inline>> {
        let mut out: Vec<Inline> = Vec::new();
        let mut text_buf = String::new();
        let mut prev_was_elem = false;
        let mut last_char: Option<char> = None;

        let flush_text = |buf: &mut String, out: &mut Vec<Inline>| {
            if !buf.is_empty() {
                out.push(Inline::Run(Run::text(std::mem::take(buf))));
            }
        };

        loop {
            if self.is_eof() {
                if delimiter.is_some() {
                    return Err(self.err_at("unclosed inline formatting delimiter", open_span));
                }
                break;
            }

            if let Some(delim) = delimiter
                && self.peek_str(delim)
            {
                // Closing delimiter must not be preceded by whitespace
                let valid_close = !last_char.map(|c| c.is_whitespace()).unwrap_or(false)
                    && (delim != "_"
                        || !self.rest()[delim.len()..]
                            .chars()
                            .next()
                            .map(|c| c.is_ascii_alphanumeric())
                            .unwrap_or(false));
                if valid_close {
                    flush_text(&mut text_buf, &mut out);
                    return Ok(out);
                }
            }

            let ch = self.peek_char().unwrap();

            // End of `[...]`
            if ch == ']' {
                if delimiter.is_some() {
                    return Err(self.err_at("unclosed inline formatting before ']'", open_span));
                }
                flush_text(&mut text_buf, &mut out);
                return Ok(out);
            }

            // Comments in content mode (avoid breaking `https://`)
            if self.peek_str("//") && last_char != Some(':') {
                self.skip_line_comment();
                self.skip_horiz_ws();
                continue;
            }
            if self.peek_str("/*") {
                self.skip_block_comment()?;
                continue;
            }

            // Newline & indentation handling
            if ch == '\n' || (ch == '\r' && self.peek_str("\r\n")) {
                if self.advance_str("\r\n") {
                    // consumed
                } else {
                    self.next_char();
                }
                self.skip_horiz_ws();

                // Check what follows the newline + indent
                let next = self.peek_char();
                if next == Some(']') || next.is_none() {
                    // Trailing newline before `]` -> ignore
                    continue;
                }
                if self.peek_str("//") || self.peek_str("/*") {
                    continue;
                }
                if (prev_was_elem && text_buf.is_empty()) || next == Some('#') {
                    // Layout newline between sibling elements -> ignore
                    continue;
                }
                // Bare text wrapped across lines -> single space
                if !text_buf.is_empty() && !text_buf.ends_with(' ') {
                    text_buf.push(' ');
                    last_char = Some(' ');
                }
                continue;
            }

            // Backslash escapes
            if ch == '\\' {
                self.next_char();
                if let Some(esc) = self.peek_char()
                    && matches!(esc, '#' | '[' | ']' | '*' | '_' | '~' | '`' | '\\' | ' ')
                {
                    self.next_char();
                    text_buf.push(esc);
                    last_char = Some(esc);
                    prev_was_elem = false;
                    continue;
                }
                text_buf.push('\\');
                last_char = Some('\\');
                prev_was_elem = false;
                continue;
            }

            // Inline element `#...`
            if ch == '#' && self.peek_tag_name().is_some() {
                flush_text(&mut text_buf, &mut out);
                let elem = self.parse_inline_element()?;
                out.push(elem);
                prev_was_elem = true;
                last_char = Some(']');
                continue;
            }

            // Inline sugar: `*bold*`
            if ch == '*' && delimiter != Some("*") {
                let next = self.peek_second_char();
                if next
                    .map(|c| !c.is_whitespace() && c != '*')
                    .unwrap_or(false)
                {
                    let save = self.save();
                    let sp = self.span();
                    self.next_char(); // consume opening '*'
                    if let Ok(inner) = self.parse_inlines_until(Some("*"), sp)
                        && self.advance_str("*")
                        && !inner.is_empty()
                    {
                        flush_text(&mut text_buf, &mut out);
                        let wrap = RunProps {
                            bold: Some(true),
                            ..Default::default()
                        };
                        for mut item in inner {
                            apply_run_defaults(&mut item, &wrap);
                            out.push(item);
                        }
                        prev_was_elem = true;
                        last_char = Some('*');
                        continue;
                    }
                    self.restore(save);
                }
            }

            // Inline sugar: `_italic_` (word-boundary safe for snake_case identifiers)
            if ch == '_' && delimiter != Some("_") {
                let prev_alnum = last_char
                    .map(|c| c.is_ascii_alphanumeric())
                    .unwrap_or(false);
                let next = self.peek_second_char();
                if !prev_alnum
                    && next
                        .map(|c| !c.is_whitespace() && c != '_')
                        .unwrap_or(false)
                {
                    let save = self.save();
                    let sp = self.span();
                    self.next_char(); // consume opening '_'
                    if let Ok(inner) = self.parse_inlines_until(Some("_"), sp)
                        && self.advance_str("_")
                        && !inner.is_empty()
                    {
                        flush_text(&mut text_buf, &mut out);
                        let wrap = RunProps {
                            italic: Some(true),
                            ..Default::default()
                        };
                        for mut item in inner {
                            apply_run_defaults(&mut item, &wrap);
                            out.push(item);
                        }
                        prev_was_elem = true;
                        last_char = Some('_');
                        continue;
                    }
                    self.restore(save);
                }
            }

            // Inline sugar: `~~strike~~`
            if self.peek_str("~~") && delimiter != Some("~~") {
                let after_open = self.rest()[2..].chars().next();
                if after_open
                    .map(|c| !c.is_whitespace() && c != '~')
                    .unwrap_or(false)
                {
                    let save = self.save();
                    let sp = self.span();
                    self.advance_str("~~");
                    if let Ok(inner) = self.parse_inlines_until(Some("~~"), sp)
                        && self.advance_str("~~")
                        && !inner.is_empty()
                    {
                        flush_text(&mut text_buf, &mut out);
                        let wrap = RunProps {
                            strike: Some(true),
                            ..Default::default()
                        };
                        for mut item in inner {
                            apply_run_defaults(&mut item, &wrap);
                            out.push(item);
                        }
                        prev_was_elem = true;
                        last_char = Some('~');
                        continue;
                    }
                    self.restore(save);
                }
            }

            // Inline sugar: `` `code` ``
            if ch == '`' {
                let save = self.save();
                self.next_char();
                let start = self.pos;
                let mut closed = false;
                while let Some(c) = self.peek_char() {
                    if c == '`' {
                        let code = self.src[start..self.pos].to_string();
                        self.next_char();
                        flush_text(&mut text_buf, &mut out);
                        let rpr = RunProps {
                            fonts: Some(RunFonts {
                                ascii: Some("Consolas".to_string()),
                                h_ansi: Some("Consolas".to_string()),
                                east_asia: None,
                                cs: None,
                                hint: None,
                            }),
                            ..Default::default()
                        };
                        out.push(Inline::Run(Run::with_props(rpr, vec![RunItem::Text(code)])));
                        prev_was_elem = true;
                        last_char = Some('`');
                        closed = true;
                        break;
                    }
                    if c == '\n' || c == ']' {
                        break;
                    }
                    self.next_char();
                }
                if closed {
                    continue;
                }
                self.restore(save);
            }

            // Literal character
            self.next_char();
            text_buf.push(ch);
            last_char = Some(ch);
            prev_was_elem = false;
        }

        flush_text(&mut text_buf, &mut out);
        Ok(out)
    }

    fn parse_inline_element(&mut self) -> Result<Inline> {
        let (tag, tag_span) = self.parse_tag_name()?;
        match tag.as_str() {
            "r" | "text" => {
                let args = self.parse_optional_args()?;
                let (props, attrs) = self.build_run_props(&args, &tag)?;
                let items = if self.peek_char() == Some('[') {
                    self.parse_run_items_bracketed()?
                } else {
                    Vec::new()
                };
                Ok(Inline::Run(Run {
                    props,
                    attrs,
                    items,
                }))
            }
            "t" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&[], "t", self.src)?;
                let text = self.require_positional_string(&args, 0, "t", tag_span)?;
                Ok(Inline::Run(Run::text(text)))
            }
            "br" => {
                let args = self.parse_optional_args()?;
                let item = self.build_break_item(&args)?;
                Ok(Inline::Run(Run::with_props(
                    RunProps::default(),
                    vec![item],
                )))
            }
            "pagebreak" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&[], "pagebreak", self.src)?;
                Ok(Inline::Run(Run::with_props(
                    RunProps::default(),
                    vec![RunItem::Break {
                        break_type: Some(BreakType::Page),
                        clear: None,
                    }],
                )))
            }
            "tab" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&[], "tab", self.src)?;
                Ok(Inline::Run(Run::with_props(
                    RunProps::default(),
                    vec![RunItem::Tab],
                )))
            }
            "cr" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&[], "cr", self.src)?;
                Ok(Inline::Run(Run::with_props(
                    RunProps::default(),
                    vec![RunItem::CarriageReturn],
                )))
            }
            "nbhyphen" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&[], "nbhyphen", self.src)?;
                Ok(Inline::Run(Run::with_props(
                    RunProps::default(),
                    vec![RunItem::NoBreakHyphen],
                )))
            }
            "shy" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&[], "shy", self.src)?;
                Ok(Inline::Run(Run::with_props(
                    RunProps::default(),
                    vec![RunItem::SoftHyphen],
                )))
            }
            "sym" => {
                let args = self.parse_optional_args()?;
                let item = self.build_sym_item(&args, tag_span)?;
                Ok(Inline::Run(Run::with_props(
                    RunProps::default(),
                    vec![item],
                )))
            }
            "img" => {
                let args = self.parse_optional_args()?;
                let img = self.build_inline_image(&args, tag_span)?;
                Ok(Inline::Run(Run::with_props(
                    RunProps::default(),
                    vec![RunItem::Image(img)],
                )))
            }
            "footnote" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&["id"], "footnote", self.src)?;
                let id = self.require_string_arg(&args, &["id"], 0, "footnote", tag_span)?;
                Ok(Inline::Run(Run::with_props(
                    RunProps::default(),
                    vec![RunItem::FootnoteRef { id }],
                )))
            }
            "endnote" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&["id"], "endnote", self.src)?;
                let id = self.require_string_arg(&args, &["id"], 0, "endnote", tag_span)?;
                Ok(Inline::Run(Run::with_props(
                    RunProps::default(),
                    vec![RunItem::EndnoteRef { id }],
                )))
            }
            "fld_char" => {
                let args = self.parse_optional_args()?;
                let item = self.build_fld_char_item(&args, tag_span)?;
                Ok(Inline::Run(Run::with_props(
                    RunProps::default(),
                    vec![item],
                )))
            }
            "instr" => {
                let text = self.parse_instr_arg(tag_span)?;
                Ok(Inline::Run(Run::with_props(
                    RunProps::default(),
                    vec![RunItem::InstrText(text)],
                )))
            }
            "link" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&["id", "anchor", "tooltip", "history"], "link", self.src)?;
                let mut h = Hyperlink::default();
                if let Some((v, sp)) = args.get_named(&["id"]) {
                    h.id = Some(self.expect_string_or_ident(v, sp)?);
                }
                if let Some((v, sp)) = args.get_named(&["anchor"]) {
                    h.anchor = Some(self.expect_string_or_ident(v, sp)?);
                }
                if let Some((v, sp)) = args.get_named(&["tooltip"]) {
                    h.tooltip = Some(self.expect_string_or_ident(v, sp)?);
                }
                if let Some((v, sp)) = args.get_named(&["history"]) {
                    h.history = Some(self.expect_bool(v, sp)?);
                }
                if self.peek_char() == Some('[') {
                    h.inlines = self.parse_inline_bracketed()?;
                }
                Ok(Inline::Hyperlink(h))
            }
            "fld" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&["instr"], "fld", self.src)?;
                let instr = self.require_string_arg(&args, &["instr"], 0, "fld", tag_span)?;
                let inlines = if self.peek_char() == Some('[') {
                    self.parse_inline_bracketed()?
                } else {
                    Vec::new()
                };
                Ok(Inline::SimpleField { instr, inlines })
            }
            "bookmark_start" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&["id", "name"], "bookmark_start", self.src)?;
                let id = self.require_string_arg(&args, &["id"], 0, "bookmark_start", tag_span)?;
                let name =
                    self.require_string_arg(&args, &["name"], 1, "bookmark_start", tag_span)?;
                Ok(Inline::BookmarkStart { id, name })
            }
            "bookmark_end" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&["id"], "bookmark_end", self.src)?;
                let id = self.require_string_arg(&args, &["id"], 0, "bookmark_end", tag_span)?;
                Ok(Inline::BookmarkEnd { id })
            }
            "xml" => {
                let raw = self.parse_raw_xml_arg(tag_span)?;
                Ok(Inline::RawXml(raw))
            }
            other => Err(self.err_at(format!("unexpected inline element '#{}'", other), tag_span)),
        }
    }

    // ------------------------------------------------------------------------
    // Run-Item Content Parsing (inside `#r[...]` / `#text[...]`)
    // ------------------------------------------------------------------------

    fn parse_run_items_bracketed(&mut self) -> Result<Vec<RunItem>> {
        let open_span = self.span();
        if !self.advance_str("[") {
            return Err(self.err("expected '[' to start run content"));
        }
        self.consume_multiline_open_indent();

        let mut items = Vec::new();
        let mut text_buf = String::new();
        let mut prev_was_elem = false;
        let mut last_char: Option<char> = None;

        let flush = |buf: &mut String, items: &mut Vec<RunItem>| {
            if !buf.is_empty() {
                items.push(RunItem::Text(std::mem::take(buf)));
            }
        };

        loop {
            if self.is_eof() {
                return Err(self.err_at("unclosed '[' in #r[...]", open_span));
            }
            let ch = self.peek_char().unwrap();
            if ch == ']' {
                self.next_char();
                flush(&mut text_buf, &mut items);
                return Ok(items);
            }
            if self.peek_str("//") && last_char != Some(':') {
                self.skip_line_comment();
                self.skip_horiz_ws();
                continue;
            }
            if self.peek_str("/*") {
                self.skip_block_comment()?;
                continue;
            }
            if ch == '\n' || (ch == '\r' && self.peek_str("\r\n")) {
                if !self.advance_str("\r\n") {
                    self.next_char();
                }
                self.skip_horiz_ws();
                let next = self.peek_char();
                if next == Some(']') || next.is_none() || self.peek_str("//") || self.peek_str("/*")
                {
                    continue;
                }
                if (prev_was_elem && text_buf.is_empty()) || next == Some('#') {
                    continue;
                }
                if !text_buf.is_empty() && !text_buf.ends_with(' ') {
                    text_buf.push(' ');
                    last_char = Some(' ');
                }
                continue;
            }
            if ch == '\\' {
                self.next_char();
                if let Some(esc) = self.peek_char()
                    && matches!(esc, '#' | '[' | ']' | '*' | '_' | '~' | '`' | '\\' | ' ')
                {
                    self.next_char();
                    text_buf.push(esc);
                    last_char = Some(esc);
                    prev_was_elem = false;
                    continue;
                }
                text_buf.push('\\');
                last_char = Some('\\');
                prev_was_elem = false;
                continue;
            }
            if ch == '#' && self.peek_tag_name().is_some() {
                flush(&mut text_buf, &mut items);
                let item = self.parse_run_item_element()?;
                items.push(item);
                prev_was_elem = true;
                last_char = Some(']');
                continue;
            }

            self.next_char();
            text_buf.push(ch);
            last_char = Some(ch);
            prev_was_elem = false;
        }
    }

    fn parse_run_item_element(&mut self) -> Result<RunItem> {
        let (tag, tag_span) = self.parse_tag_name()?;
        match tag.as_str() {
            "t" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&[], "t", self.src)?;
                let text = self.require_positional_string(&args, 0, "t", tag_span)?;
                Ok(RunItem::Text(text))
            }
            "br" => {
                let args = self.parse_optional_args()?;
                self.build_break_item(&args)
            }
            "tab" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&[], "tab", self.src)?;
                Ok(RunItem::Tab)
            }
            "cr" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&[], "cr", self.src)?;
                Ok(RunItem::CarriageReturn)
            }
            "nbhyphen" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&[], "nbhyphen", self.src)?;
                Ok(RunItem::NoBreakHyphen)
            }
            "shy" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&[], "shy", self.src)?;
                Ok(RunItem::SoftHyphen)
            }
            "sym" => {
                let args = self.parse_optional_args()?;
                self.build_sym_item(&args, tag_span)
            }
            "fld_char" => {
                let args = self.parse_optional_args()?;
                self.build_fld_char_item(&args, tag_span)
            }
            "instr" => {
                let text = self.parse_instr_arg(tag_span)?;
                Ok(RunItem::InstrText(text))
            }
            "footnote" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&["id"], "footnote", self.src)?;
                let id = self.require_string_arg(&args, &["id"], 0, "footnote", tag_span)?;
                Ok(RunItem::FootnoteRef { id })
            }
            "endnote" => {
                let args = self.parse_optional_args()?;
                args.check_known_keys(&["id"], "endnote", self.src)?;
                let id = self.require_string_arg(&args, &["id"], 0, "endnote", tag_span)?;
                Ok(RunItem::EndnoteRef { id })
            }
            "img" => {
                let args = self.parse_optional_args()?;
                Ok(RunItem::Image(self.build_inline_image(&args, tag_span)?))
            }
            "xml" => Ok(RunItem::RawXml(self.parse_raw_xml_arg(tag_span)?)),
            other => Err(self.err_at(
                format!("unexpected run child element '#{}' inside #r[...]", other),
                tag_span,
            )),
        }
    }

    // ------------------------------------------------------------------------
    // Code / Argument Mode Parsing
    // ------------------------------------------------------------------------

    fn parse_optional_args(&mut self) -> Result<Args> {
        if self.peek_char() != Some('(') {
            return Ok(Args::default());
        }
        let open_span = self.span();
        self.advance_str("(");
        let mut args = Args::default();

        loop {
            self.skip_ws_and_comments()?;
            if self.advance_str(")") {
                break;
            }
            if self.is_eof() {
                return Err(self.err_at("unclosed '(' in argument list", open_span));
            }

            let entry_span = self.span();
            // Look ahead for `key:` named argument
            if let Some(key) = self.try_parse_named_key()? {
                let val_span = self.span();
                let val = self.parse_value()?;
                args.named.push((key, val, val_span));
            } else {
                let val = self.parse_value()?;
                args.positional.push((val, entry_span));
            }

            self.skip_ws_and_comments()?;
            if self.advance_str(",") {
                continue;
            }
            if self.advance_str(")") {
                break;
            }
            return Err(self.err("expected ',' or ')' in argument list"));
        }

        Ok(args)
    }

    fn try_parse_named_key(&mut self) -> Result<Option<String>> {
        let save = self.save();
        if let Some(ident) = self.try_read_ident_or_quoted_key()? {
            self.skip_ws_and_comments()?;
            if self.advance_str(":") {
                self.skip_ws_and_comments()?;
                return Ok(Some(ident));
            }
        }
        self.restore(save);
        Ok(None)
    }

    fn try_read_ident_or_quoted_key(&mut self) -> Result<Option<String>> {
        match self.peek_char() {
            Some('"') => Ok(Some(self.parse_double_string()?)),
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                let start = self.pos;
                while let Some(ch) = self.peek_char() {
                    if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == ':' {
                        // Do not consume ':' if it is the key-value separator!
                        if ch == ':' {
                            // Check if this is an XML prefixed attribute name like `w14:paraId:`
                            // Wait: XML names in dicts should be quoted (`"w14:paraId": "..."`),
                            // so stop before `:`.
                            break;
                        }
                        self.next_char();
                    } else {
                        break;
                    }
                }
                Ok(Some(self.src[start..self.pos].to_string()))
            }
            _ => Ok(None),
        }
    }

    fn parse_value(&mut self) -> Result<DslValue> {
        self.skip_ws_and_comments()?;
        let ch = match self.peek_char() {
            Some(c) => c,
            None => return Err(self.err("unexpected end of input while parsing value")),
        };

        match ch {
            '"' => Ok(DslValue::String(self.parse_double_string()?)),
            '\'' => Ok(DslValue::String(self.parse_single_string()?)),
            '(' => self.parse_paren_value(),
            c if c.is_ascii_digit() || c == '-' || c == '+' => self.parse_number_or_unit(),
            c if c.is_ascii_alphabetic() || c == '_' => {
                let sp = self.span();
                let start = self.pos;
                while let Some(nc) = self.peek_char() {
                    if nc.is_ascii_alphanumeric() || nc == '_' || nc == '-' {
                        self.next_char();
                    } else {
                        break;
                    }
                }
                let ident = &self.src[start..self.pos];
                if ident == "rgb" && self.peek_char() == Some('(') {
                    return self.parse_rgb_call(sp);
                }
                match ident {
                    "true" => Ok(DslValue::Bool(true)),
                    "false" => Ok(DslValue::Bool(false)),
                    other => Ok(DslValue::Ident(other.to_string())),
                }
            }
            other => Err(self.err(format!("unexpected character '{}' in value", other))),
        }
    }

    fn parse_double_string(&mut self) -> Result<String> {
        let start = self.span();
        self.advance_str("\"");
        let mut out = String::new();
        while let Some(c) = self.next_char() {
            match c {
                '"' => return Ok(out),
                '\\' => match self.next_char() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('0') => out.push('\0'),
                    Some(other) => {
                        return Err(self.err(format!("invalid escape sequence '\\{}'", other)));
                    }
                    None => return Err(self.err_at("unterminated string escape", start)),
                },
                other => out.push(other),
            }
        }
        Err(self.err_at("unterminated string literal", start))
    }

    /// Single-quoted raw-friendly string literal (ideal for `#xml('<w:foo w:val="bar"/>')`).
    fn parse_single_string(&mut self) -> Result<String> {
        let start = self.span();
        self.advance_str("'");
        let mut out = String::new();
        while let Some(c) = self.next_char() {
            match c {
                '\'' => return Ok(out),
                '\\' => match self.peek_char() {
                    Some('\'') => {
                        self.next_char();
                        out.push('\'');
                    }
                    Some('\\') => {
                        self.next_char();
                        out.push('\\');
                    }
                    _ => out.push('\\'),
                },
                other => out.push(other),
            }
        }
        Err(self.err_at("unterminated single-quoted string literal", start))
    }

    fn parse_number_or_unit(&mut self) -> Result<DslValue> {
        let sp = self.span();
        let start = self.pos;
        if matches!(self.peek_char(), Some('-' | '+')) {
            self.next_char();
        }
        let mut has_digit = false;
        while let Some(c) = self.peek_char() {
            if c.is_ascii_digit() {
                has_digit = true;
                self.next_char();
            } else {
                break;
            }
        }
        if self.peek_char() == Some('.') {
            self.next_char();
            while let Some(c) = self.peek_char() {
                if c.is_ascii_digit() {
                    has_digit = true;
                    self.next_char();
                } else {
                    break;
                }
            }
        }
        if !has_digit {
            return Err(self.err_at("invalid numeric literal", sp));
        }
        let num_str = &self.src[start..self.pos];
        let num: f64 = num_str
            .parse()
            .map_err(|_| self.err_at(format!("invalid number '{}'", num_str), sp))?;

        let unit = if self.peek_char() == Some('%') {
            self.next_char();
            Some("%".to_string())
        } else {
            let u_start = self.pos;
            while let Some(c) = self.peek_char() {
                if c.is_ascii_alphabetic() {
                    self.next_char();
                } else {
                    break;
                }
            }
            if self.pos > u_start {
                Some(self.src[u_start..self.pos].to_ascii_lowercase())
            } else {
                None
            }
        };

        Ok(DslValue::Number(num, unit))
    }

    fn parse_rgb_call(&mut self, sp: Span) -> Result<DslValue> {
        let args = self.parse_optional_args()?;
        if !args.named.is_empty() {
            return Err(self.err_at("rgb() does not accept named arguments", sp));
        }
        match args.positional.as_slice() {
            [(DslValue::String(s), vsp)] => match Color::from_str_or_hex(s) {
                Some(Color::Hex(h)) => {
                    let r = u8::from_str_radix(&h[0..2], 16).unwrap();
                    let g = u8::from_str_radix(&h[2..4], 16).unwrap();
                    let b = u8::from_str_radix(&h[4..6], 16).unwrap();
                    Ok(DslValue::Rgb(r, g, b))
                }
                _ => Err(self.err_at(format!("invalid hex color '{}' in rgb()", s), *vsp)),
            },
            [(r, rsp), (g, gsp), (b, bsp)] => {
                let rv = self.expect_u8(r, *rsp)?;
                let gv = self.expect_u8(g, *gsp)?;
                let bv = self.expect_u8(b, *bsp)?;
                Ok(DslValue::Rgb(rv, gv, bv))
            }
            _ => Err(self.err_at(
                "rgb() expects either a hex string rgb(\"#FF0000\") or three channels rgb(255, 0, 0)",
                sp,
            )),
        }
    }

    fn parse_paren_value(&mut self) -> Result<DslValue> {
        let open_span = self.span();
        self.advance_str("(");
        self.skip_ws_and_comments()?;
        if self.advance_str(")") {
            return Ok(DslValue::List(Vec::new()));
        }

        // Determine if Dict `(k: v, ...)` or List `(v1, v2, ...)`
        if let Some(first_key) = self.try_parse_named_key()? {
            let mut entries = Vec::new();
            let first_val = self.parse_value()?;
            entries.push((first_key, first_val));
            loop {
                self.skip_ws_and_comments()?;
                if self.advance_str(")") {
                    break;
                }
                if !self.advance_str(",") {
                    return Err(self.err("expected ',' or ')' in dictionary"));
                }
                self.skip_ws_and_comments()?;
                if self.advance_str(")") {
                    break;
                }
                let k = self
                    .try_parse_named_key()?
                    .ok_or_else(|| self.err("expected 'key: value' inside dictionary"))?;
                let v = self.parse_value()?;
                entries.push((k, v));
            }
            Ok(DslValue::Dict(entries))
        } else {
            let mut items = Vec::new();
            items.push(self.parse_value()?);
            loop {
                self.skip_ws_and_comments()?;
                if self.advance_str(")") {
                    break;
                }
                if !self.advance_str(",") {
                    return Err(self.err_at("expected ',' or ')' in list", open_span));
                }
                self.skip_ws_and_comments()?;
                if self.advance_str(")") {
                    break;
                }
                items.push(self.parse_value()?);
            }
            Ok(DslValue::List(items))
        }
    }

    // ------------------------------------------------------------------------
    // Property Builders
    // ------------------------------------------------------------------------

    fn extract_heading_level(&self, args: &Args, tag_span: Span) -> Result<u8> {
        let (v, sp) = if let Some(named) = args.get_named(&["level"]) {
            named
        } else if let Some((v, sp)) = args.positional.first() {
            (v, *sp)
        } else {
            return Err(self.err_at("#h requires a heading level (1..=9)", tag_span));
        };
        let n = self.expect_u32(v, sp)?;
        if (1..=9).contains(&n) {
            Ok(n as u8)
        } else {
            Err(self.err_at(
                format!("heading level {} out of range (expected 1..=9)", n),
                sp,
            ))
        }
    }

    fn build_paragraph_props(
        &self,
        args: &Args,
        tag: &str,
        default_style: Option<String>,
    ) -> Result<(ParagraphProps, Vec<(String, String)>)> {
        let mut allowed = vec![
            "style",
            "align",
            "before",
            "space_before",
            "after",
            "space_after",
            "line",
            "line_rule",
            "before_auto",
            "after_auto",
            "left",
            "indent_left",
            "right",
            "indent_right",
            "first_line",
            "hanging",
            "list",
            "num",
            "outline",
            "keep_next",
            "keep_lines",
            "page_break_before",
            "bidi",
            "bg",
            "shading",
            "border",
            "borders",
            "tabs",
            "rpr",
            "sect",
            "attrs",
            "raw",
        ];
        if tag == "h" {
            allowed.push("level");
        }
        args.check_known_keys(&allowed, tag, self.src)?;

        let mut props = ParagraphProps {
            style: default_style,
            ..Default::default()
        };

        if let Some((v, sp)) = args.get_named(&["style"]) {
            props.style = Some(self.expect_string_or_ident(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["align"]) {
            let s = self.expect_string_or_ident(v, sp)?;
            props.align = Some(Alignment::from_ooxml(&s));
        }

        // Spacing
        let mut spacing = ParagraphSpacing::default();
        if let Some((v, sp)) = args.get_named(&["before", "space_before"]) {
            spacing.before = Some(self.to_twips(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["after", "space_after"]) {
            spacing.after = Some(self.to_twips(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["line"]) {
            let (line_val, inferred_rule) = self.to_line_spacing(v, sp)?;
            spacing.line = Some(line_val);
            spacing.line_rule = inferred_rule;
        }
        if let Some((v, sp)) = args.get_named(&["line_rule"]) {
            let s = self.expect_string_or_ident(v, sp)?;
            spacing.line_rule = Some(LineRule::from_ooxml(&s).ok_or_else(|| {
                self.err_at(
                    format!(
                        "invalid line_rule '{}' (expected auto, exact, or atLeast)",
                        s
                    ),
                    sp,
                )
            })?);
        }
        if let Some((v, sp)) = args.get_named(&["before_auto"]) {
            spacing.before_autospacing = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["after_auto"]) {
            spacing.after_autospacing = Some(self.expect_bool(v, sp)?);
        }
        if !spacing.is_empty() {
            props.spacing = Some(spacing);
        }

        // Indentation
        let mut ind = ParagraphIndent::default();
        if let Some((v, sp)) = args.get_named(&["left", "indent_left"]) {
            ind.left = Some(self.to_twips(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["right", "indent_right"]) {
            ind.right = Some(self.to_twips(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["first_line"]) {
            ind.first_line = Some(self.to_twips(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["hanging"]) {
            ind.hanging = Some(self.to_twips(v, sp)?);
        }
        if !ind.is_empty() {
            props.indent = Some(ind);
        }

        // List / numbering
        if let Some((v, sp)) = args.get_named(&["list", "num"]) {
            let dict = self.expect_dict(v, sp)?;
            let mut num_id = None;
            let mut level = 0u8;
            for (k, dv) in dict {
                match k.as_str() {
                    "id" | "num_id" => num_id = Some(self.expect_u32(dv, sp)?),
                    "level" | "ilvl" => level = self.expect_u32(dv, sp)? as u8,
                    other => {
                        return Err(
                            self.err_at(format!("unknown key '{}' in list/num dict", other), sp)
                        );
                    }
                }
            }
            let num_id =
                num_id.ok_or_else(|| self.err_at("list/num dict requires 'id' field", sp))?;
            props.num = Some(Numbering { num_id, level });
        }

        if let Some((v, sp)) = args.get_named(&["outline"]) {
            props.outline_lvl = Some(self.expect_u32(v, sp)? as u8);
        }
        if let Some((v, sp)) = args.get_named(&["keep_next"]) {
            props.keep_next = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["keep_lines"]) {
            props.keep_lines = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["page_break_before"]) {
            props.page_break_before = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["bidi"]) {
            props.bidi = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["bg", "shading"]) {
            props.shading = Some(self.to_shading(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["border", "borders"]) {
            props.borders = Some(self.to_paragraph_borders(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["tabs"]) {
            let list = self.expect_list(v, sp)?;
            for item in list {
                let d = self.expect_dict(item, sp)?;
                let mut val = "left".to_string();
                let mut pos = None;
                let mut leader = None;
                for (k, dv) in d {
                    match k.as_str() {
                        "val" | "align" => val = self.expect_string_or_ident(dv, sp)?,
                        "pos" => pos = Some(self.to_twips(dv, sp)?),
                        "leader" => leader = Some(self.expect_string_or_ident(dv, sp)?),
                        other => {
                            return Err(
                                self.err_at(format!("unknown key '{}' in tab stop", other), sp)
                            );
                        }
                    }
                }
                let pos = pos.ok_or_else(|| self.err_at("tab stop requires 'pos'", sp))?;
                props.tabs.push(TabStop { val, pos, leader });
            }
        }
        if let Some((v, sp)) = args.get_named(&["rpr"]) {
            let dict = self.expect_dict(v, sp)?;
            let sub_args = Args {
                positional: Vec::new(),
                named: dict
                    .iter()
                    .map(|(k, dv)| (k.clone(), dv.clone(), sp))
                    .collect(),
            };
            let (rpr, _) = self.build_run_props(&sub_args, "rpr")?;
            props.rpr = Some(Box::new(rpr));
        }
        if let Some((v, sp)) = args.get_named(&["sect"]) {
            let dict = self.expect_dict(v, sp)?;
            let sub_args = Args {
                positional: Vec::new(),
                named: dict
                    .iter()
                    .map(|(k, dv)| (k.clone(), dv.clone(), sp))
                    .collect(),
            };
            props.sect = Some(Box::new(self.build_section_props(&sub_args)?));
        }
        if let Some((v, sp)) = args.get_named(&["raw"]) {
            props.raw = self.to_string_list(v, sp)?;
        }

        let mut attrs = Vec::new();
        if let Some((v, sp)) = args.get_named(&["attrs"]) {
            let dict = self.expect_dict(v, sp)?;
            for (k, dv) in dict {
                attrs.push((k.clone(), self.expect_string_or_ident(dv, sp)?));
            }
        }

        Ok((props, attrs))
    }

    fn build_run_props(&self, args: &Args, tag: &str) -> Result<(RunProps, Vec<(String, String)>)> {
        args.check_known_keys(
            &[
                "style",
                "font",
                "fonts",
                "bold",
                "b",
                "bold_cs",
                "italic",
                "i",
                "italic_cs",
                "underline",
                "u",
                "strike",
                "dstrike",
                "caps",
                "small_caps",
                "vanish",
                "color",
                "size",
                "sz",
                "size_cs",
                "highlight",
                "bg",
                "shading",
                "vert",
                "script",
                "spacing",
                "lang",
                "attrs",
                "raw",
            ],
            tag,
            self.src,
        )?;

        let mut props = RunProps::default();

        if let Some((v, sp)) = args.get_named(&["style"]) {
            props.style = Some(self.expect_string_or_ident(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["font", "fonts"]) {
            props.fonts = Some(self.to_run_fonts(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["bold", "b"]) {
            props.bold = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["bold_cs"]) {
            props.bold_cs = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["italic", "i"]) {
            props.italic = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["italic_cs"]) {
            props.italic_cs = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["underline", "u"]) {
            props.underline = Some(self.to_underline(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["strike"]) {
            props.strike = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["dstrike"]) {
            props.dstrike = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["caps"]) {
            props.caps = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["small_caps"]) {
            props.small_caps = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["vanish"]) {
            props.vanish = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["color"]) {
            props.color = Some(self.to_color(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["size", "sz"]) {
            props.size = Some(self.to_half_points(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["size_cs"]) {
            props.size_cs = Some(self.to_half_points(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["highlight"]) {
            props.highlight = Some(self.expect_string_or_ident(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["bg", "shading"]) {
            props.shading = Some(self.to_shading(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["vert", "script"]) {
            let s = self.expect_string_or_ident(v, sp)?;
            props.vert_align = Some(VertAlign::from_ooxml(&s).ok_or_else(|| {
                self.err_at(
                    format!(
                        "invalid vert/script '{}' (expected superscript, subscript, or baseline)",
                        s
                    ),
                    sp,
                )
            })?);
        }
        if let Some((v, sp)) = args.get_named(&["spacing"]) {
            props.spacing = Some(self.to_twips(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["lang"]) {
            match v {
                DslValue::String(s) | DslValue::Ident(s) => {
                    props.lang = Some(RunLang {
                        val: Some(s.clone()),
                        east_asia: None,
                        bidi: None,
                    });
                }
                DslValue::Dict(d) => {
                    let mut rl = RunLang::default();
                    for (k, dv) in d {
                        let sv = self.expect_string_or_ident(dv, sp)?;
                        match k.as_str() {
                            "val" => rl.val = Some(sv),
                            "east_asia" => rl.east_asia = Some(sv),
                            "bidi" => rl.bidi = Some(sv),
                            other => {
                                return Err(self
                                    .err_at(format!("unknown key '{}' in lang dict", other), sp));
                            }
                        }
                    }
                    props.lang = Some(rl);
                }
                _ => return Err(self.err_at("lang expects a string or dict", sp)),
            }
        }
        if let Some((v, sp)) = args.get_named(&["raw"]) {
            props.raw = self.to_string_list(v, sp)?;
        }

        let mut attrs = Vec::new();
        if let Some((v, sp)) = args.get_named(&["attrs"]) {
            let dict = self.expect_dict(v, sp)?;
            for (k, dv) in dict {
                attrs.push((k.clone(), self.expect_string_or_ident(dv, sp)?));
            }
        }

        Ok((props, attrs))
    }

    fn build_section_props(&self, args: &Args) -> Result<SectionProps> {
        args.check_known_keys(
            &[
                "width",
                "height",
                "orient",
                "margins",
                "cols",
                "type",
                "title_page",
                "headers",
                "footers",
                "raw",
            ],
            "sect",
            self.src,
        )?;
        let mut sect = SectionProps::default();

        if let Some((v, sp)) = args.get_named(&["width"]) {
            sect.page_width = Some(self.to_twips(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["height"]) {
            sect.page_height = Some(self.to_twips(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["orient"]) {
            sect.orient = Some(self.expect_string_or_ident(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["margins"]) {
            let d = self.expect_dict(v, sp)?;
            let mut m = PageMargins::default();
            for (k, dv) in d {
                let tw = self.to_twips(dv, sp)?;
                match k.as_str() {
                    "top" => m.top = Some(tw),
                    "right" => m.right = Some(tw),
                    "bottom" => m.bottom = Some(tw),
                    "left" => m.left = Some(tw),
                    "header" => m.header = Some(tw),
                    "footer" => m.footer = Some(tw),
                    "gutter" => m.gutter = Some(tw),
                    "all" => {
                        m.top = Some(tw);
                        m.right = Some(tw);
                        m.bottom = Some(tw);
                        m.left = Some(tw);
                    }
                    "x" => {
                        m.left = Some(tw);
                        m.right = Some(tw);
                    }
                    "y" => {
                        m.top = Some(tw);
                        m.bottom = Some(tw);
                    }
                    other => {
                        return Err(
                            self.err_at(format!("unknown key '{}' in page margins", other), sp)
                        );
                    }
                }
            }
            if !m.is_empty() {
                sect.margins = Some(m);
            }
        }
        if let Some((v, sp)) = args.get_named(&["cols"]) {
            match v {
                DslValue::Number(_, None) => {
                    sect.cols = Some(SectionCols {
                        num: Some(self.expect_u32(v, sp)?),
                        space: None,
                        sep: None,
                    });
                }
                DslValue::Dict(d) => {
                    let mut c = SectionCols::default();
                    for (k, dv) in d {
                        match k.as_str() {
                            "num" => c.num = Some(self.expect_u32(dv, sp)?),
                            "space" => c.space = Some(self.to_twips(dv, sp)?),
                            "sep" => c.sep = Some(self.expect_bool(dv, sp)?),
                            other => {
                                return Err(self
                                    .err_at(format!("unknown key '{}' in cols dict", other), sp));
                            }
                        }
                    }
                    sect.cols = Some(c);
                }
                _ => return Err(self.err_at("cols expects an integer or dict", sp)),
            }
        }
        if let Some((v, sp)) = args.get_named(&["type"]) {
            sect.section_type = Some(self.expect_string_or_ident(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["title_page"]) {
            sect.title_page = Some(self.expect_bool(v, sp)?);
        }
        if let Some((v, sp)) = args.get_named(&["headers"]) {
            sect.header_refs = self.to_hf_refs(v, sp)?;
        }
        if let Some((v, sp)) = args.get_named(&["footers"]) {
            sect.footer_refs = self.to_hf_refs(v, sp)?;
        }
        if let Some((v, sp)) = args.get_named(&["raw"]) {
            sect.raw = self.to_string_list(v, sp)?;
        }

        Ok(sect)
    }

    fn build_break_item(&self, args: &Args) -> Result<RunItem> {
        args.check_known_keys(&["type", "clear"], "br", self.src)?;
        let break_type = if let Some((v, sp)) = args
            .get_named(&["type"])
            .or_else(|| args.positional.first().map(|(v, sp)| (v, *sp)))
        {
            let s = self.expect_string_or_ident(v, sp)?;
            Some(BreakType::from_ooxml(&s).ok_or_else(|| {
                self.err_at(
                    format!(
                        "invalid break type '{}' (expected page, column, or textWrapping)",
                        s
                    ),
                    sp,
                )
            })?)
        } else {
            None
        };
        let clear = if let Some((v, sp)) = args.get_named(&["clear"]) {
            Some(self.expect_string_or_ident(v, sp)?)
        } else {
            None
        };
        Ok(RunItem::Break { break_type, clear })
    }

    fn build_sym_item(&self, args: &Args, sp: Span) -> Result<RunItem> {
        args.check_known_keys(&["font", "char"], "sym", self.src)?;
        let font = self.require_string_arg(args, &["font"], 0, "sym", sp)?;
        let char_code = self.require_string_arg(args, &["char"], 1, "sym", sp)?;
        Ok(RunItem::Symbol { font, char_code })
    }

    fn build_fld_char_item(&self, args: &Args, sp: Span) -> Result<RunItem> {
        args.check_known_keys(&["type", "dirty"], "fld_char", self.src)?;
        let char_type = self.require_string_arg(args, &["type"], 0, "fld_char", sp)?;
        let dirty = if let Some((v, dsp)) = args.get_named(&["dirty"]) {
            Some(self.expect_bool(v, dsp)?)
        } else {
            None
        };
        Ok(RunItem::FieldChar { char_type, dirty })
    }

    fn build_inline_image(&self, args: &Args, tag_span: Span) -> Result<InlineImage> {
        args.check_known_keys(
            &["id", "width", "height", "doc_id", "name", "desc", "descr"],
            "img",
            self.src,
        )?;
        let rel_id = self.require_string_arg(args, &["id"], 0, "img", tag_span)?;
        let (wv, wsp) = args
            .get_named(&["width"])
            .ok_or_else(|| self.err_at("#img requires 'width'", tag_span))?;
        let (hv, hsp) = args
            .get_named(&["height"])
            .ok_or_else(|| self.err_at("#img requires 'height'", tag_span))?;
        let width_emu = self.to_emu(wv, wsp)?;
        let height_emu = self.to_emu(hv, hsp)?;
        let doc_pr_id = if let Some((v, sp)) = args.get_named(&["doc_id"]) {
            self.expect_u32(v, sp)?
        } else {
            1
        };
        let name = if let Some((v, sp)) = args.get_named(&["name"]) {
            self.expect_string_or_ident(v, sp)?
        } else {
            "Image".to_string()
        };
        let descr = if let Some((v, sp)) = args.get_named(&["desc", "descr"]) {
            Some(self.expect_string_or_ident(v, sp)?)
        } else {
            None
        };
        Ok(InlineImage {
            rel_id,
            width_emu,
            height_emu,
            doc_pr_id,
            name,
            descr,
        })
    }

    fn parse_raw_xml_arg(&mut self, tag_span: Span) -> Result<String> {
        let args = self.parse_optional_args()?;
        args.check_known_keys(&[], "xml", self.src)?;
        self.require_positional_string(&args, 0, "xml", tag_span)
    }

    fn parse_instr_arg(&mut self, tag_span: Span) -> Result<String> {
        let args = self.parse_optional_args()?;
        args.check_known_keys(&[], "instr", self.src)?;
        if let Some((v, sp)) = args.positional.first() {
            return self.expect_string_or_ident(v, *sp);
        }
        if self.peek_char() == Some('[') {
            let items = self.parse_run_items_bracketed()?;
            let mut s = String::new();
            for it in items {
                if let RunItem::Text(t) = it {
                    s.push_str(&t);
                }
            }
            return Ok(s);
        }
        Err(self.err_at(
            "#instr expects a string argument or [...] content",
            tag_span,
        ))
    }

    // ------------------------------------------------------------------------
    // Value Conversion Helpers
    // ------------------------------------------------------------------------

    fn require_positional_string(
        &self,
        args: &Args,
        idx: usize,
        tag: &str,
        tag_span: Span,
    ) -> Result<String> {
        let (v, sp) = args.positional.get(idx).ok_or_else(|| {
            self.err_at(
                format!("#{} requires string argument #{}", tag, idx + 1),
                tag_span,
            )
        })?;
        match v {
            DslValue::String(s) => Ok(s.clone()),
            _ => Err(self.err_at(format!("#{} expects a string argument", tag), *sp)),
        }
    }

    fn require_string_arg(
        &self,
        args: &Args,
        names: &[&str],
        pos_idx: usize,
        tag: &str,
        tag_span: Span,
    ) -> Result<String> {
        if let Some((v, sp)) = args.get_named(names) {
            return self.expect_string_or_ident(v, sp);
        }
        if let Some((v, sp)) = args.positional.get(pos_idx) {
            return self.expect_string_or_ident(v, *sp);
        }
        Err(self.err_at(format!("#{} requires '{}'", tag, names[0]), tag_span))
    }

    fn expect_string_or_ident(&self, v: &DslValue, sp: Span) -> Result<String> {
        match v {
            DslValue::String(s) | DslValue::Ident(s) => Ok(s.clone()),
            DslValue::Number(n, None) if (*n - n.round()).abs() < 1e-9 => {
                Ok(format!("{}", n.round() as i64))
            }
            _ => Err(self.err_at("expected string or identifier", sp)),
        }
    }

    fn expect_bool(&self, v: &DslValue, sp: Span) -> Result<bool> {
        match v {
            DslValue::Bool(b) => Ok(*b),
            _ => Err(self.err_at("expected boolean (true or false)", sp)),
        }
    }

    fn expect_u32(&self, v: &DslValue, sp: Span) -> Result<u32> {
        match v {
            DslValue::Number(n, None) if *n >= 0.0 && (*n - n.round()).abs() < 1e-9 => {
                Ok(n.round() as u32)
            }
            _ => Err(self.err_at("expected non-negative integer", sp)),
        }
    }

    fn expect_u8(&self, v: &DslValue, sp: Span) -> Result<u8> {
        let n = self.expect_u32(v, sp)?;
        u8::try_from(n).map_err(|_| self.err_at("expected integer in 0..=255", sp))
    }

    fn expect_dict<'b>(&self, v: &'b DslValue, sp: Span) -> Result<&'b [(String, DslValue)]> {
        match v {
            DslValue::Dict(d) => Ok(d.as_slice()),
            DslValue::List(l) if l.is_empty() => Ok(&[]),
            _ => Err(self.err_at("expected dictionary '(key: value, ...)'", sp)),
        }
    }

    fn expect_list<'b>(&self, v: &'b DslValue, sp: Span) -> Result<&'b [DslValue]> {
        match v {
            DslValue::List(l) => Ok(l.as_slice()),
            _ => Err(self.err_at("expected list '(item1, item2, ...)'", sp)),
        }
    }

    fn to_string_list(&self, v: &DslValue, sp: Span) -> Result<Vec<String>> {
        match v {
            DslValue::String(s) => Ok(vec![s.clone()]),
            DslValue::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    match it {
                        DslValue::String(s) => out.push(s.clone()),
                        _ => return Err(self.err_at("raw expects string or list of strings", sp)),
                    }
                }
                Ok(out)
            }
            _ => Err(self.err_at("raw expects string or list of strings", sp)),
        }
    }

    fn to_twips(&self, v: &DslValue, sp: Span) -> Result<i64> {
        match v {
            DslValue::Number(n, unit) => match unit.as_deref() {
                Some("pt") => Ok((n * 20.0).round() as i64),
                Some("in") => Ok((n * 1440.0).round() as i64),
                Some("cm") => Ok((n * 1440.0 / 2.54).round() as i64),
                Some("mm") => Ok((n * 1440.0 / 25.4).round() as i64),
                Some("px") => Ok((n * 15.0).round() as i64),
                Some("twip") | Some("dxa") | None => Ok(n.round() as i64),
                Some(u) => Err(self.err_at(format!("unsupported length unit '{}'", u), sp)),
            },
            _ => Err(self.err_at("expected length (e.g. 12pt, 1in, 2cm, 240dxa)", sp)),
        }
    }

    fn to_half_points(&self, v: &DslValue, sp: Span) -> Result<u32> {
        match v {
            DslValue::Number(n, unit) if *n >= 0.0 => match unit.as_deref() {
                Some("pt") | None => Ok((n * 2.0).round() as u32),
                Some("hp") => Ok(n.round() as u32),
                Some(u) => Err(self.err_at(
                    format!("unsupported font size unit '{}' (expected pt or hp)", u),
                    sp,
                )),
            },
            _ => Err(self.err_at("expected font size (e.g. 12pt, 10.5pt, 24pt)", sp)),
        }
    }

    fn to_eighth_points(&self, v: &DslValue, sp: Span) -> Result<u32> {
        match v {
            DslValue::Number(n, unit) if *n >= 0.0 => match unit.as_deref() {
                Some("pt") | None => Ok((n * 8.0).round() as u32),
                Some("ep") => Ok(n.round() as u32),
                Some(u) => Err(self.err_at(
                    format!("unsupported border size unit '{}' (expected pt or ep)", u),
                    sp,
                )),
            },
            _ => Err(self.err_at("expected border thickness (e.g. 0.5pt, 1pt)", sp)),
        }
    }

    fn to_emu(&self, v: &DslValue, sp: Span) -> Result<i64> {
        match v {
            DslValue::Number(n, unit) => match unit.as_deref() {
                Some("emu") | None => Ok(n.round() as i64),
                Some("in") => Ok((n * 914_400.0).round() as i64),
                Some("cm") => Ok((n * 360_000.0).round() as i64),
                Some("mm") => Ok((n * 36_000.0).round() as i64),
                Some("pt") => Ok((n * 12_700.0).round() as i64),
                Some("px") => Ok((n * 9_525.0).round() as i64),
                Some("dxa") | Some("twip") => Ok((n * 635.0).round() as i64),
                Some(u) => Err(self.err_at(format!("unsupported image size unit '{}'", u), sp)),
            },
            _ => Err(self.err_at("expected length for image dimension (e.g. 100pt, 5cm)", sp)),
        }
    }

    fn to_line_spacing(&self, v: &DslValue, sp: Span) -> Result<(i64, Option<LineRule>)> {
        match v {
            DslValue::Number(n, None) => Ok(((n * 240.0).round() as i64, Some(LineRule::Auto))),
            DslValue::Number(n, Some(u)) if u == "x" => {
                Ok(((n * 240.0).round() as i64, Some(LineRule::Auto)))
            }
            DslValue::Number(n, Some(u)) if u == "auto" => {
                Ok((n.round() as i64, Some(LineRule::Auto)))
            }
            DslValue::Number(_, Some(_)) => Ok((self.to_twips(v, sp)?, Some(LineRule::Exact))),
            _ => Err(self.err_at("expected line spacing (e.g. 1.5, 1.5x, or 24pt)", sp)),
        }
    }

    fn to_table_width(&self, v: &DslValue, sp: Span) -> Result<TableWidth> {
        match v {
            DslValue::Ident(s) | DslValue::String(s) if s == "auto" => Ok(TableWidth::Auto),
            DslValue::Ident(s) | DslValue::String(s) if s == "nil" => Ok(TableWidth::Nil),
            DslValue::Number(n, Some(u)) if u == "%" => {
                Ok(TableWidth::Pct((n * 50.0).round() as i64))
            }
            DslValue::Number(n, Some(u)) if u == "pct" => Ok(TableWidth::Pct(n.round() as i64)),
            _ => Ok(TableWidth::Dxa(self.to_twips(v, sp)?)),
        }
    }

    fn to_color(&self, v: &DslValue, sp: Span) -> Result<Color> {
        match v {
            DslValue::Rgb(r, g, b) => Ok(Color::Hex(format!("{:02X}{:02X}{:02X}", r, g, b))),
            DslValue::String(s) | DslValue::Ident(s) => Color::from_str_or_hex(s)
                .ok_or_else(|| self.err_at(format!("invalid color '{}'", s), sp)),
            _ => Err(self.err_at(
                "expected color (e.g. red, \"FF0000\", \"#FF0000\", or rgb(255, 0, 0))",
                sp,
            )),
        }
    }

    fn to_run_fonts(&self, v: &DslValue, sp: Span) -> Result<RunFonts> {
        match v {
            DslValue::String(s) | DslValue::Ident(s) => Ok(RunFonts::uniform(s.clone())),
            DslValue::Dict(d) => {
                let mut f = RunFonts::default();
                for (k, dv) in d {
                    let sv = self.expect_string_or_ident(dv, sp)?;
                    match k.as_str() {
                        "ascii" => f.ascii = Some(sv),
                        "h_ansi" | "hAnsi" => f.h_ansi = Some(sv),
                        "east_asia" | "eastAsia" => f.east_asia = Some(sv),
                        "cs" => f.cs = Some(sv),
                        "hint" => f.hint = Some(sv),
                        other => {
                            return Err(
                                self.err_at(format!("unknown key '{}' in font dict", other), sp)
                            );
                        }
                    }
                }
                Ok(f)
            }
            _ => Err(self.err_at("font expects a font name string or dictionary", sp)),
        }
    }

    fn to_underline(&self, v: &DslValue, sp: Span) -> Result<Underline> {
        match v {
            DslValue::Bool(true) => Ok(Underline::single()),
            DslValue::Bool(false) => Ok(Underline {
                val: "none".to_string(),
                color: None,
            }),
            DslValue::String(s) | DslValue::Ident(s) => Ok(Underline {
                val: s.clone(),
                color: None,
            }),
            DslValue::Dict(d) => {
                let mut val = "single".to_string();
                let mut color = None;
                for (k, dv) in d {
                    match k.as_str() {
                        "style" | "val" => val = self.expect_string_or_ident(dv, sp)?,
                        "color" => color = Some(self.to_color(dv, sp)?),
                        other => {
                            return Err(self
                                .err_at(format!("unknown key '{}' in underline dict", other), sp));
                        }
                    }
                }
                Ok(Underline { val, color })
            }
            _ => Err(self.err_at("underline expects bool, style name, or dict", sp)),
        }
    }

    fn to_shading(&self, v: &DslValue, sp: Span) -> Result<Shading> {
        match v {
            DslValue::Dict(d) => {
                let mut val = "clear".to_string();
                let mut color = None;
                let mut fill = None;
                for (k, dv) in d {
                    match k.as_str() {
                        "val" | "pattern" => val = self.expect_string_or_ident(dv, sp)?,
                        "color" => color = Some(self.to_color(dv, sp)?),
                        "fill" => fill = Some(self.to_color(dv, sp)?),
                        other => {
                            return Err(
                                self.err_at(format!("unknown key '{}' in shading dict", other), sp)
                            );
                        }
                    }
                }
                Ok(Shading { val, color, fill })
            }
            other => {
                let fill = self.to_color(other, sp)?;
                Ok(Shading {
                    val: "clear".to_string(),
                    color: Some(Color::Auto),
                    fill: Some(fill),
                })
            }
        }
    }

    fn to_border(&self, v: &DslValue, sp: Span) -> Result<Border> {
        match v {
            DslValue::Ident(s) | DslValue::String(s) if s == "none" || s == "nil" => Ok(Border {
                style: s.clone(),
                size: None,
                space: None,
                color: None,
            }),
            DslValue::Dict(d) => {
                let mut style = "single".to_string();
                let mut size = None;
                let mut space = None;
                let mut color = None;
                for (k, dv) in d {
                    match k.as_str() {
                        "style" | "val" => style = self.expect_string_or_ident(dv, sp)?,
                        "size" | "sz" => size = Some(self.to_eighth_points(dv, sp)?),
                        "space" => space = Some(self.expect_u32(dv, sp)?),
                        "color" => color = Some(self.to_color(dv, sp)?),
                        other => {
                            return Err(
                                self.err_at(format!("unknown key '{}' in border dict", other), sp)
                            );
                        }
                    }
                }
                Ok(Border {
                    style,
                    size,
                    space,
                    color,
                })
            }
            _ => Err(self.err_at("border expects a dictionary or 'none'", sp)),
        }
    }

    fn to_paragraph_borders(&self, v: &DslValue, sp: Span) -> Result<ParagraphBorders> {
        let d = self.expect_dict(v, sp)?;
        let mut pb = ParagraphBorders::default();
        for (k, dv) in d {
            let b = self.to_border(dv, sp)?;
            match k.as_str() {
                "all" => {
                    pb.top = Some(b.clone());
                    pb.bottom = Some(b.clone());
                    pb.left = Some(b.clone());
                    pb.right = Some(b);
                }
                "top" => pb.top = Some(b),
                "bottom" => pb.bottom = Some(b),
                "left" => pb.left = Some(b),
                "right" => pb.right = Some(b),
                "between" => pb.between = Some(b),
                "bar" => pb.bar = Some(b),
                other => {
                    return Err(self.err_at(format!("unknown border side '{}' on #p", other), sp));
                }
            }
        }
        Ok(pb)
    }

    fn to_table_borders(&self, v: &DslValue, sp: Span) -> Result<TableBorders> {
        let d = self.expect_dict(v, sp)?;
        let mut tb = TableBorders::default();
        for (k, dv) in d {
            let b = self.to_border(dv, sp)?;
            match k.as_str() {
                "all" => {
                    tb.top = Some(b.clone());
                    tb.bottom = Some(b.clone());
                    tb.left = Some(b.clone());
                    tb.right = Some(b.clone());
                    tb.inside_h = Some(b.clone());
                    tb.inside_v = Some(b);
                }
                "top" => tb.top = Some(b),
                "bottom" => tb.bottom = Some(b),
                "left" => tb.left = Some(b),
                "right" => tb.right = Some(b),
                "inside_h" | "insideH" => tb.inside_h = Some(b),
                "inside_v" | "insideV" => tb.inside_v = Some(b),
                other => {
                    return Err(self.err_at(format!("unknown border side '{}' on #tbl", other), sp));
                }
            }
        }
        Ok(tb)
    }

    fn to_cell_borders(&self, v: &DslValue, sp: Span) -> Result<CellBorders> {
        let d = self.expect_dict(v, sp)?;
        let mut cb = CellBorders::default();
        for (k, dv) in d {
            let b = self.to_border(dv, sp)?;
            match k.as_str() {
                "all" => {
                    cb.top = Some(b.clone());
                    cb.bottom = Some(b.clone());
                    cb.left = Some(b.clone());
                    cb.right = Some(b);
                }
                "top" => cb.top = Some(b),
                "bottom" => cb.bottom = Some(b),
                "left" => cb.left = Some(b),
                "right" => cb.right = Some(b),
                "tl2br" => cb.tl2br = Some(b),
                "tr2bl" => cb.tr2bl = Some(b),
                other => {
                    return Err(
                        self.err_at(format!("unknown border side '{}' on #cell", other), sp)
                    );
                }
            }
        }
        Ok(cb)
    }

    fn to_cell_margins(&self, v: &DslValue, sp: Span) -> Result<CellMargins> {
        let d = self.expect_dict(v, sp)?;
        let mut m = CellMargins::default();
        for (k, dv) in d {
            let tw = self.to_twips(dv, sp)?;
            match k.as_str() {
                "all" => {
                    m.top = Some(tw);
                    m.bottom = Some(tw);
                    m.left = Some(tw);
                    m.right = Some(tw);
                }
                "x" => {
                    m.left = Some(tw);
                    m.right = Some(tw);
                }
                "y" => {
                    m.top = Some(tw);
                    m.bottom = Some(tw);
                }
                "top" => m.top = Some(tw),
                "bottom" => m.bottom = Some(tw),
                "left" => m.left = Some(tw),
                "right" => m.right = Some(tw),
                other => {
                    return Err(self.err_at(
                        format!("unknown margin key '{}' in cell margins", other),
                        sp,
                    ));
                }
            }
        }
        Ok(m)
    }

    fn to_hf_refs(&self, v: &DslValue, sp: Span) -> Result<Vec<HeaderFooterRef>> {
        let list = self.expect_list(v, sp)?;
        let mut out = Vec::new();
        for item in list {
            let d = self.expect_dict(item, sp)?;
            let mut ref_type = "default".to_string();
            let mut rel_id = None;
            for (k, dv) in d {
                match k.as_str() {
                    "type" => ref_type = self.expect_string_or_ident(dv, sp)?,
                    "id" => rel_id = Some(self.expect_string_or_ident(dv, sp)?),
                    other => {
                        return Err(self
                            .err_at(format!("unknown key '{}' in header/footer ref", other), sp));
                    }
                }
            }
            let rel_id =
                rel_id.ok_or_else(|| self.err_at("header/footer ref requires 'id'", sp))?;
            out.push(HeaderFooterRef { ref_type, rel_id });
        }
        Ok(out)
    }
}

fn apply_run_defaults(inline: &mut Inline, defaults: &RunProps) {
    match inline {
        Inline::Run(run) => run.props.merge_defaults(defaults),
        Inline::Hyperlink(h) => {
            for child in &mut h.inlines {
                apply_run_defaults(child, defaults);
            }
        }
        Inline::SimpleField { inlines, .. } => {
            for child in inlines {
                apply_run_defaults(child, defaults);
            }
        }
        _ => {}
    }
}
