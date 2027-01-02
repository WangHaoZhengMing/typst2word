use serde::{Deserialize, Serialize};

use crate::ast::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DslWriteOptions {
    /// Spaces per indentation level (default: 2).
    pub indent: usize,
    /// Emit Typst/Markdown syntactic sugar (`#h(1)[...]`, `*bold*`, `_italic_`, `~~strike~~`,
    /// bare text runs, `#pagebreak()`, compact `#cell[text]`). Default: `true`.
    pub use_sugar: bool,
    /// Format standard RGB colors as named colors (`FF0000` -> `red`). Default: `true`.
    pub use_named_colors: bool,
}

impl Default for DslWriteOptions {
    fn default() -> Self {
        Self {
            indent: 2,
            use_sugar: true,
            use_named_colors: true,
        }
    }
}

/// Serialize an `AstRoot` into idiomatic Typst-like OpenXML DSL text.
pub fn write_dsl(root: &AstRoot, opts: &DslWriteOptions) -> String {
    let mut w = DslWriter::new(opts);
    match root {
        AstRoot::Document(doc) => w.write_document(doc),
        AstRoot::Fragment(blocks) => {
            for (idx, block) in blocks.iter().enumerate() {
                if idx > 0 {
                    w.out.push('\n');
                }
                w.write_block(block, 0);
            }
        }
    }
    w.finish()
}

struct DslWriter<'a> {
    opts: &'a DslWriteOptions,
    out: String,
}

impl<'a> DslWriter<'a> {
    fn new(opts: &'a DslWriteOptions) -> Self {
        Self {
            opts,
            out: String::new(),
        }
    }

    fn finish(mut self) -> String {
        while self.out.ends_with('\n') {
            self.out.pop();
        }
        self.out
    }

    fn push_indent(&mut self, depth: usize) {
        for _ in 0..(depth * self.opts.indent) {
            self.out.push(' ');
        }
    }

    // ------------------------------------------------------------------------
    // Document & Blocks
    // ------------------------------------------------------------------------

    fn write_document(&mut self, doc: &Document) {
        self.out.push_str("#doc");

        let mut args = Vec::new();
        // Omit `xmlns` when it matches the default auto-emitted namespaces so DSL stays clean.
        if !doc.namespaces.is_empty() && !is_default_namespaces(&doc.namespaces, &doc.blocks) {
            let entries: Vec<String> = doc
                .namespaces
                .iter()
                .map(|(k, v)| {
                    let key = if k.is_empty() || !is_simple_ident(k) {
                        format_quoted_string(k)
                    } else {
                        k.clone()
                    };
                    format!("{}: {}", key, format_quoted_string(v))
                })
                .collect();
            args.push(format!("xmlns: ({})", entries.join(", ")));
        }
        if !doc.extra_attrs.is_empty() {
            args.push(format!("attrs: {}", format_str_dict(&doc.extra_attrs)));
        }
        if !args.is_empty() {
            self.out.push('(');
            self.out.push_str(&args.join(", "));
            self.out.push(')');
        }

        if doc.blocks.is_empty() {
            self.out.push_str("[]");
            return;
        }

        self.out.push_str("[\n");
        for (i, block) in doc.blocks.iter().enumerate() {
            if i > 0 {
                self.out.push('\n');
            }
            self.write_block(block, 1);
            self.out.push('\n');
        }
        self.out.push(']');
    }

    fn write_block(&mut self, block: &Block, depth: usize) {
        match block {
            Block::Paragraph(p) => self.write_paragraph(p, depth),
            Block::Table(t) => self.write_table(t, depth),
            Block::Section(s) => {
                self.push_indent(depth);
                self.out.push_str("#sect");
                let args = self.format_section_args(s);
                if !args.is_empty() {
                    self.out.push('(');
                    self.out.push_str(&args.join(", "));
                    self.out.push(')');
                } else {
                    self.out.push_str("()");
                }
            }
            Block::BookmarkStart { id, name } => {
                self.push_indent(depth);
                self.out.push_str(&format!(
                    "#bookmark_start(id: {}, name: {})",
                    format_quoted_string(id),
                    format_quoted_string(name)
                ));
            }
            Block::BookmarkEnd { id } => {
                self.push_indent(depth);
                self.out
                    .push_str(&format!("#bookmark_end({})", format_quoted_string(id)));
            }
            Block::RawXml(raw) => {
                self.push_indent(depth);
                self.out
                    .push_str(&format!("#xml({})", format_xml_string(raw)));
            }
        }
    }

    // ------------------------------------------------------------------------
    // Paragraph
    // ------------------------------------------------------------------------

    fn write_paragraph(&mut self, p: &Paragraph, depth: usize) {
        self.push_indent(depth);

        // Sugar: standalone pagebreak paragraph `<w:p><w:r><w:br w:type="page"/></w:r></w:p>`
        if self.opts.use_sugar
            && p.props.is_empty()
            && p.attrs.is_empty()
            && p.inlines.len() == 1
            && let Inline::Run(ref r) = p.inlines[0]
            && r.props.is_empty()
            && r.attrs.is_empty()
            && r.items.len() == 1
            && matches!(
                r.items[0],
                RunItem::Break {
                    break_type: Some(BreakType::Page),
                    clear: None
                }
            )
        {
            self.out.push_str("#pagebreak()");
            return;
        }

        // Sugar: Heading1..Heading9 -> `#h(N, ...)[...]`
        let heading_level = if self.opts.use_sugar {
            p.props
                .style
                .as_deref()
                .and_then(|s| s.strip_prefix("Heading"))
                .and_then(|rest| rest.parse::<u8>().ok())
                .filter(|&lvl| (1..=9).contains(&lvl))
        } else {
            None
        };

        let mut args = Vec::new();
        if let Some(lvl) = heading_level {
            self.out.push_str("#h");
            args.push(lvl.to_string());
        } else {
            self.out.push_str("#p");
        }

        self.collect_paragraph_args(&p.props, &p.attrs, heading_level.is_some(), &mut args);

        if !args.is_empty() {
            self.out.push('(');
            self.out.push_str(&args.join(", "));
            self.out.push(')');
        }

        self.write_inline_bracketed(&p.inlines, depth);
    }

    fn collect_paragraph_args(
        &self,
        props: &ParagraphProps,
        attrs: &[(String, String)],
        skip_style: bool,
        args: &mut Vec<String>,
    ) {
        if !skip_style && let Some(ref style) = props.style {
            args.push(format!("style: {}", format_quoted_string(style)));
        }
        if let Some(ref align) = props.align {
            args.push(format!("align: {}", format_enum_val(align.to_ooxml())));
        }
        if let Some(ref sp) = props.spacing {
            if let Some(v) = sp.before {
                args.push(format!("before: {}", format_twips(v)));
            }
            if let Some(v) = sp.after {
                args.push(format!("after: {}", format_twips(v)));
            }
            if let Some(line) = sp.line {
                match sp.line_rule {
                    Some(LineRule::Auto) | None => {
                        let mult = line as f64 / 240.0;
                        args.push(format!("line: {}", format_float(mult)));
                    }
                    Some(LineRule::Exact) => {
                        args.push(format!("line: {}", format_twips(line)));
                    }
                    Some(LineRule::AtLeast) => {
                        args.push(format!("line: {}", format_twips(line)));
                        args.push("line_rule: atLeast".to_string());
                    }
                }
            } else if let Some(ref r) = sp.line_rule {
                args.push(format!("line_rule: {}", r.to_ooxml()));
            }
            if let Some(v) = sp.before_autospacing {
                args.push(format!("before_auto: {}", v));
            }
            if let Some(v) = sp.after_autospacing {
                args.push(format!("after_auto: {}", v));
            }
        }
        if let Some(ref ind) = props.indent {
            if let Some(v) = ind.left {
                args.push(format!("left: {}", format_twips(v)));
            }
            if let Some(v) = ind.right {
                args.push(format!("right: {}", format_twips(v)));
            }
            if let Some(v) = ind.first_line {
                args.push(format!("first_line: {}", format_twips(v)));
            }
            if let Some(v) = ind.hanging {
                args.push(format!("hanging: {}", format_twips(v)));
            }
        }
        if let Some(ref num) = props.num {
            args.push(format!("list: (id: {}, level: {})", num.num_id, num.level));
        }
        if let Some(lvl) = props.outline_lvl {
            args.push(format!("outline: {}", lvl));
        }
        if let Some(v) = props.keep_next {
            args.push(format!("keep_next: {}", v));
        }
        if let Some(v) = props.keep_lines {
            args.push(format!("keep_lines: {}", v));
        }
        if let Some(v) = props.page_break_before {
            args.push(format!("page_break_before: {}", v));
        }
        if let Some(v) = props.bidi {
            args.push(format!("bidi: {}", v));
        }
        if let Some(ref shd) = props.shading {
            args.push(format!("bg: {}", self.format_shading(shd)));
        }
        if let Some(ref bdr) = props.borders
            && !bdr.is_empty()
        {
            args.push(format!("borders: {}", self.format_p_borders(bdr)));
        }
        if !props.tabs.is_empty() {
            let items: Vec<String> = props
                .tabs
                .iter()
                .map(|t| {
                    let mut parts = vec![
                        format!("pos: {}", format_twips(t.pos)),
                        format!("val: {}", format_enum_val(&t.val)),
                    ];
                    if let Some(ref l) = t.leader {
                        parts.push(format!("leader: {}", format_enum_val(l)));
                    }
                    format!("({})", parts.join(", "))
                })
                .collect();
            args.push(format!("tabs: {}", format_typst_list(&items)));
        }
        if let Some(ref rpr) = props.rpr
            && !rpr.is_empty()
        {
            let r_args = self.format_run_args(rpr, &[]);
            args.push(format!("rpr: ({})", r_args.join(", ")));
        }
        if let Some(ref sect) = props.sect {
            let s_args = self.format_section_args(sect);
            args.push(format!("sect: ({})", s_args.join(", ")));
        }
        if !attrs.is_empty() {
            args.push(format!("attrs: {}", format_str_dict(attrs)));
        }
        if !props.raw.is_empty() {
            args.push(format!("raw: {}", format_xml_list(&props.raw)));
        }
    }

    // ------------------------------------------------------------------------
    // Inlines & Runs
    // ------------------------------------------------------------------------

    fn write_inline_bracketed(&mut self, inlines: &[Inline], depth: usize) {
        if inlines.is_empty() {
            self.out.push_str("[]");
            return;
        }

        // Render each inline segment as a string first so we can decide single-line vs multi-line
        // cleanly and preserve run boundaries losslessly.
        let rendered: Vec<(String, bool)> = (0..inlines.len())
            .map(|i| {
                let prev_is_bare_text =
                    i > 0 && self.would_render_as_bare_text(&inlines[i - 1], inlines, i - 1);
                let next_is_bare_text = i + 1 < inlines.len()
                    && self.would_render_as_bare_text(&inlines[i + 1], inlines, i + 1);
                let force_explicit = prev_is_bare_text || next_is_bare_text;
                let adj_alnum = inline_touches_ascii_alnum(inlines, i);
                let s = self.format_inline(&inlines[i], force_explicit, !adj_alnum);
                let is_bare = !s.starts_with('#')
                    && !s.starts_with('*')
                    && !s.starts_with('_')
                    && !s.starts_with("~~");
                (s, is_bare)
            })
            .collect();

        let total_len: usize = rendered.iter().map(|(s, _)| s.len()).sum();
        let any_bare_with_edge_ws = rendered.iter().any(|(s, is_bare)| {
            *is_bare && (s.starts_with(char::is_whitespace) || s.ends_with(char::is_whitespace))
        });

        let multiline = inlines.len() > 2 && total_len > 90 && !any_bare_with_edge_ws;

        if !multiline {
            self.out.push('[');
            for (idx, (seg, is_bare)) in rendered.iter().enumerate() {
                // If bare text starts with an identifier char right after a tag-less element? No, tags end in `]` or `)`.
                // However if previous item ended with `#foo`? All tags end with `]` or `)`.
                let _ = (idx, is_bare);
                self.out.push_str(seg);
            }
            self.out.push(']');
        } else {
            self.out.push_str("[\n");
            for (seg, is_bare) in &rendered {
                self.push_indent(depth + 1);
                if *is_bare && (seg.starts_with(' ') || seg.ends_with(' ')) {
                    // Wrap bare text with edge spaces into single-line #r[...] so indent stripping never eats spaces
                    self.out.push_str("#r[");
                    self.out.push_str(seg);
                    self.out.push_str("]\n");
                } else {
                    self.out.push_str(seg);
                    self.out.push('\n');
                }
            }
            self.push_indent(depth);
            self.out.push(']');
        }
    }

    fn would_render_as_bare_text(&self, inline: &Inline, _all: &[Inline], _idx: usize) -> bool {
        if !self.opts.use_sugar {
            return false;
        }
        if let Inline::Run(r) = inline
            && r.props.is_empty()
            && r.attrs.is_empty()
            && let Some(t) = r.as_single_text()
        {
            return !t.is_empty() && !needs_explicit_t(t);
        }
        false
    }

    fn format_inline(
        &self,
        inline: &Inline,
        force_explicit_run: bool,
        allow_italic_sugar: bool,
    ) -> String {
        match inline {
            Inline::Run(r) => self.format_run(r, force_explicit_run, allow_italic_sugar),
            Inline::Hyperlink(h) => {
                let mut args = Vec::new();
                if let Some(ref id) = h.id {
                    args.push(format!("id: {}", format_quoted_string(id)));
                }
                if let Some(ref anchor) = h.anchor {
                    args.push(format!("anchor: {}", format_quoted_string(anchor)));
                }
                if let Some(ref tip) = h.tooltip {
                    args.push(format!("tooltip: {}", format_quoted_string(tip)));
                }
                if let Some(hist) = h.history {
                    args.push(format!("history: {}", hist));
                }
                let mut s = String::from("#link");
                if !args.is_empty() {
                    s.push('(');
                    s.push_str(&args.join(", "));
                    s.push(')');
                }
                s.push('[');
                for (i, ch) in h.inlines.iter().enumerate() {
                    let prev_bare = i > 0
                        && self.would_render_as_bare_text(&h.inlines[i - 1], &h.inlines, i - 1);
                    let next_bare = i + 1 < h.inlines.len()
                        && self.would_render_as_bare_text(&h.inlines[i + 1], &h.inlines, i + 1);
                    let adj_alnum = inline_touches_ascii_alnum(&h.inlines, i);
                    s.push_str(&self.format_inline(ch, prev_bare || next_bare, !adj_alnum));
                }
                s.push(']');
                s
            }
            Inline::SimpleField { instr, inlines } => {
                let mut s = format!("#fld({})[", format_quoted_string(instr));
                for (i, ch) in inlines.iter().enumerate() {
                    let prev_bare =
                        i > 0 && self.would_render_as_bare_text(&inlines[i - 1], inlines, i - 1);
                    let next_bare = i + 1 < inlines.len()
                        && self.would_render_as_bare_text(&inlines[i + 1], inlines, i + 1);
                    let adj_alnum = inline_touches_ascii_alnum(inlines, i);
                    s.push_str(&self.format_inline(ch, prev_bare || next_bare, !adj_alnum));
                }
                s.push(']');
                s
            }
            Inline::BookmarkStart { id, name } => {
                format!(
                    "#bookmark_start(id: {}, name: {})",
                    format_quoted_string(id),
                    format_quoted_string(name)
                )
            }
            Inline::BookmarkEnd { id } => {
                format!("#bookmark_end({})", format_quoted_string(id))
            }
            Inline::RawXml(raw) => format!("#xml({})", format_xml_string(raw)),
        }
    }

    fn format_run(&self, run: &Run, force_explicit: bool, allow_italic_sugar: bool) -> String {
        // Standalone non-text single-item default runs (like `#br()`, `#tab()`, `#img(...)`)
        if self.opts.use_sugar
            && run.props.is_empty()
            && run.attrs.is_empty()
            && run.items.len() == 1
        {
            match &run.items[0] {
                RunItem::Text(t) => {
                    if !force_explicit && !t.is_empty() && !needs_explicit_t(t) {
                        return escape_inline_content(t);
                    }
                    if t.is_empty() || needs_explicit_t(t) {
                        return format!("#t({})", format_quoted_string(t));
                    }
                    return format!("#r[{}]", escape_run_content(t));
                }
                other => return self.format_run_item(other),
            }
        }

        // Inline sugar for single-text runs with ONLY bold, ONLY italic, or ONLY strike
        if self.opts.use_sugar
            && run.attrs.is_empty()
            && let Some(t) = run.as_single_text()
            && !t.is_empty()
            && !needs_explicit_t(t)
            && !t.starts_with(char::is_whitespace)
            && !t.ends_with(char::is_whitespace)
            && !t.contains('*')
            && !t.contains('_')
            && !t.contains('~')
        {
            if is_only_bold(&run.props) {
                return format!("*{}*", escape_inline_content(t));
            }
            if allow_italic_sugar && is_only_italic(&run.props) {
                return format!("_{}_", escape_inline_content(t));
            }
            if is_only_strike(&run.props) {
                return format!("~~{}~~", escape_inline_content(t));
            }
        }

        let mut s = String::from("#r");
        let args = self.format_run_args(&run.props, &run.attrs);
        if !args.is_empty() {
            s.push('(');
            s.push_str(&args.join(", "));
            s.push(')');
        }
        s.push('[');
        for (idx, item) in run.items.iter().enumerate() {
            match item {
                RunItem::Text(t) => {
                    // If two Text items sit back-to-back in one run, keep boundaries via #t("...")
                    let adj_text = (idx > 0 && matches!(run.items[idx - 1], RunItem::Text(_)))
                        || (idx + 1 < run.items.len()
                            && matches!(run.items[idx + 1], RunItem::Text(_)));
                    if adj_text || t.is_empty() || needs_explicit_t(t) {
                        s.push_str(&format!("#t({})", format_quoted_string(t)));
                    } else {
                        s.push_str(&escape_run_content(t));
                    }
                }
                other => s.push_str(&self.format_run_item(other)),
            }
        }
        s.push(']');
        s
    }

    fn format_run_item(&self, item: &RunItem) -> String {
        match item {
            RunItem::Text(t) => format!("#t({})", format_quoted_string(t)),
            RunItem::Break { break_type, clear } => {
                let mut args = Vec::new();
                if let Some(bt) = break_type {
                    args.push(format!("type: {}", bt.to_ooxml()));
                }
                if let Some(cl) = clear {
                    args.push(format!("clear: {}", format_enum_val(cl)));
                }
                format!("#br({})", args.join(", "))
            }
            RunItem::Tab => "#tab()".to_string(),
            RunItem::CarriageReturn => "#cr()".to_string(),
            RunItem::NoBreakHyphen => "#nbhyphen()".to_string(),
            RunItem::SoftHyphen => "#shy()".to_string(),
            RunItem::Symbol { font, char_code } => {
                format!(
                    "#sym(font: {}, char: {})",
                    format_quoted_string(font),
                    format_quoted_string(char_code)
                )
            }
            RunItem::FieldChar { char_type, dirty } => {
                let mut args = vec![format!("type: {}", format_enum_val(char_type))];
                if let Some(d) = dirty {
                    args.push(format!("dirty: {}", d));
                }
                format!("#fld_char({})", args.join(", "))
            }
            RunItem::InstrText(t) => format!("#instr({})", format_quoted_string(t)),
            RunItem::FootnoteRef { id } => format!("#footnote({})", format_quoted_string(id)),
            RunItem::EndnoteRef { id } => format!("#endnote({})", format_quoted_string(id)),
            RunItem::Image(img) => {
                let mut args = vec![
                    format!("id: {}", format_quoted_string(&img.rel_id)),
                    format!("width: {}", format_emu(img.width_emu)),
                    format!("height: {}", format_emu(img.height_emu)),
                ];
                if img.doc_pr_id != 1 {
                    args.push(format!("doc_id: {}", img.doc_pr_id));
                }
                if img.name != "Image" {
                    args.push(format!("name: {}", format_quoted_string(&img.name)));
                }
                if let Some(ref descr) = img.descr {
                    args.push(format!("desc: {}", format_quoted_string(descr)));
                }
                format!("#img({})", args.join(", "))
            }
            RunItem::RawXml(raw) => format!("#xml({})", format_xml_string(raw)),
        }
    }

    fn format_run_args(&self, props: &RunProps, attrs: &[(String, String)]) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(ref style) = props.style {
            args.push(format!("style: {}", format_quoted_string(style)));
        }
        if let Some(ref fonts) = props.fonts {
            if let Some(u) = fonts.as_uniform() {
                args.push(format!("font: {}", format_quoted_string(u)));
            } else {
                let mut parts = Vec::new();
                if let Some(ref v) = fonts.ascii {
                    parts.push(format!("ascii: {}", format_quoted_string(v)));
                }
                if let Some(ref v) = fonts.h_ansi {
                    parts.push(format!("h_ansi: {}", format_quoted_string(v)));
                }
                if let Some(ref v) = fonts.east_asia {
                    parts.push(format!("east_asia: {}", format_quoted_string(v)));
                }
                if let Some(ref v) = fonts.cs {
                    parts.push(format!("cs: {}", format_quoted_string(v)));
                }
                if let Some(ref v) = fonts.hint {
                    parts.push(format!("hint: {}", format_quoted_string(v)));
                }
                args.push(format!("font: ({})", parts.join(", ")));
            }
        }
        if let Some(b) = props.bold {
            args.push(format!("bold: {}", b));
        }
        if let Some(b) = props.bold_cs {
            args.push(format!("bold_cs: {}", b));
        }
        if let Some(i) = props.italic {
            args.push(format!("italic: {}", i));
        }
        if let Some(i) = props.italic_cs {
            args.push(format!("italic_cs: {}", i));
        }
        if let Some(ref u) = props.underline {
            if u.color.is_none() {
                if u.val == "single" {
                    args.push("underline: true".to_string());
                } else {
                    args.push(format!("underline: {}", format_enum_val(&u.val)));
                }
            } else {
                let mut parts = vec![format!("style: {}", format_enum_val(&u.val))];
                if let Some(ref c) = u.color {
                    parts.push(format!("color: {}", self.format_color(c)));
                }
                args.push(format!("underline: ({})", parts.join(", ")));
            }
        }
        if let Some(v) = props.strike {
            args.push(format!("strike: {}", v));
        }
        if let Some(v) = props.dstrike {
            args.push(format!("dstrike: {}", v));
        }
        if let Some(v) = props.caps {
            args.push(format!("caps: {}", v));
        }
        if let Some(v) = props.small_caps {
            args.push(format!("small_caps: {}", v));
        }
        if let Some(v) = props.vanish {
            args.push(format!("vanish: {}", v));
        }
        if let Some(ref c) = props.color {
            args.push(format!("color: {}", self.format_color(c)));
        }
        if let Some(sz) = props.size {
            args.push(format!("size: {}", format_half_points(sz)));
        }
        if let Some(sz) = props.size_cs {
            args.push(format!("size_cs: {}", format_half_points(sz)));
        }
        if let Some(ref hl) = props.highlight {
            args.push(format!("highlight: {}", format_enum_val(hl)));
        }
        if let Some(ref shd) = props.shading {
            args.push(format!("bg: {}", self.format_shading(shd)));
        }
        if let Some(ref va) = props.vert_align {
            args.push(format!("vert: {}", va.to_ooxml()));
        }
        if let Some(sp) = props.spacing {
            args.push(format!("spacing: {}", format_twips(sp)));
        }
        if let Some(ref lang) = props.lang {
            if lang.east_asia.is_none() && lang.bidi.is_none() {
                if let Some(ref v) = lang.val {
                    args.push(format!("lang: {}", format_quoted_string(v)));
                }
            } else {
                let mut parts = Vec::new();
                if let Some(ref v) = lang.val {
                    parts.push(format!("val: {}", format_quoted_string(v)));
                }
                if let Some(ref v) = lang.east_asia {
                    parts.push(format!("east_asia: {}", format_quoted_string(v)));
                }
                if let Some(ref v) = lang.bidi {
                    parts.push(format!("bidi: {}", format_quoted_string(v)));
                }
                args.push(format!("lang: ({})", parts.join(", ")));
            }
        }
        if !attrs.is_empty() {
            args.push(format!("attrs: {}", format_str_dict(attrs)));
        }
        if !props.raw.is_empty() {
            args.push(format!("raw: {}", format_xml_list(&props.raw)));
        }
        args
    }

    // ------------------------------------------------------------------------
    // Tables
    // ------------------------------------------------------------------------

    fn write_table(&mut self, table: &Table, depth: usize) {
        self.push_indent(depth);
        self.out.push_str("#tbl");

        let mut args = Vec::new();
        if let Some(ref style) = table.props.style {
            args.push(format!("style: {}", format_quoted_string(style)));
        }
        if let Some(ref w) = table.props.width {
            args.push(format!("width: {}", format_table_width(w)));
        }
        if let Some(ref align) = table.props.align {
            args.push(format!("align: {}", format_enum_val(align.to_ooxml())));
        }
        if let Some(ref ind) = table.props.indent {
            args.push(format!("indent: {}", format_table_width(ind)));
        }
        if let Some(ref layout) = table.props.layout {
            args.push(format!("layout: {}", format_enum_val(layout)));
        }
        if !table.grid_cols.is_empty() {
            let cols: Vec<String> = table.grid_cols.iter().map(|c| format_twips(*c)).collect();
            args.push(format!("cols: {}", format_typst_list(&cols)));
        }
        if let Some(ref bdr) = table.props.borders
            && !bdr.is_empty()
        {
            args.push(format!("borders: {}", self.format_tbl_borders(bdr)));
        }
        if let Some(ref shd) = table.props.shading {
            args.push(format!("bg: {}", self.format_shading(shd)));
        }
        if let Some(ref mar) = table.props.cell_margins
            && !mar.is_empty()
        {
            args.push(format!("padding: {}", self.format_cell_margins(mar)));
        }
        if !table.props.raw.is_empty() {
            args.push(format!("raw: {}", format_xml_list(&table.props.raw)));
        }

        if !args.is_empty() {
            self.out.push('(');
            self.out.push_str(&args.join(", "));
            self.out.push(')');
        }

        if table.rows.is_empty() {
            self.out.push_str("[]");
            return;
        }

        self.out.push_str("[\n");
        for row in &table.rows {
            self.write_table_row(row, depth + 1);
            self.out.push('\n');
        }
        self.push_indent(depth);
        self.out.push(']');
    }

    fn write_table_row(&mut self, row: &TableRow, depth: usize) {
        self.push_indent(depth);
        self.out.push_str("#row");

        let mut args = Vec::new();
        if let Some(h) = row.props.height {
            args.push(format!("height: {}", format_twips(h)));
        }
        if let Some(ref r) = row.props.height_rule {
            args.push(format!("height_rule: {}", format_enum_val(r)));
        }
        if let Some(hdr) = row.props.header {
            args.push(format!("header: {}", hdr));
        }
        if let Some(cs) = row.props.cant_split {
            args.push(format!("cant_split: {}", cs));
        }
        if !row.props.raw.is_empty() {
            args.push(format!("raw: {}", format_xml_list(&row.props.raw)));
        }
        if !args.is_empty() {
            self.out.push('(');
            self.out.push_str(&args.join(", "));
            self.out.push(')');
        }

        if row.cells.is_empty() {
            self.out.push_str("[]");
            return;
        }

        self.out.push_str("[\n");
        for cell in &row.cells {
            self.write_table_cell(cell, depth + 1);
            self.out.push('\n');
        }
        self.push_indent(depth);
        self.out.push(']');
    }

    fn write_table_cell(&mut self, cell: &TableCell, depth: usize) {
        self.push_indent(depth);
        self.out.push_str("#cell");

        let mut args = Vec::new();
        if let Some(ref w) = cell.props.width {
            args.push(format!("width: {}", format_table_width(w)));
        }
        if let Some(span) = cell.props.grid_span {
            args.push(format!("colspan: {}", span));
        }
        if let Some(ref vm) = cell.props.v_merge {
            let v = match vm {
                VMerge::Restart => "restart",
                VMerge::Continue => "\"continue\"",
            };
            args.push(format!("vmerge: {}", v));
        }
        if let Some(ref va) = cell.props.valign {
            args.push(format!("valign: {}", format_enum_val(va)));
        }
        if let Some(ref shd) = cell.props.shading {
            args.push(format!("bg: {}", self.format_shading(shd)));
        }
        if let Some(ref bdr) = cell.props.borders
            && !bdr.is_empty()
        {
            args.push(format!("borders: {}", self.format_cell_borders(bdr)));
        }
        if let Some(ref mar) = cell.props.margins
            && !mar.is_empty()
        {
            args.push(format!("padding: {}", self.format_cell_margins(mar)));
        }
        if let Some(nw) = cell.props.no_wrap {
            args.push(format!("no_wrap: {}", nw));
        }
        if let Some(ref td) = cell.props.text_dir {
            args.push(format!("text_dir: {}", format_enum_val(td)));
        }
        if !cell.props.raw.is_empty() {
            args.push(format!("raw: {}", format_xml_list(&cell.props.raw)));
        }
        if !args.is_empty() {
            self.out.push('(');
            self.out.push_str(&args.join(", "));
            self.out.push(')');
        }

        if cell.blocks.is_empty() {
            self.out.push_str("[]");
            return;
        }

        // Compact inline sugar when cell has a single default-property non-empty paragraph
        if self.opts.use_sugar
            && cell.blocks.len() == 1
            && let Block::Paragraph(ref p) = cell.blocks[0]
            && p.props.is_empty()
            && p.attrs.is_empty()
            && !p.inlines.is_empty()
            && !matches!(
                p.inlines.first(),
                Some(Inline::RawXml(_) | Inline::BookmarkStart { .. } | Inline::BookmarkEnd { .. })
            )
        {
            self.write_inline_bracketed(&p.inlines, depth);
            return;
        }

        // Single short block inline: `#cell[#p(align: center)[*Header*]]`
        if cell.blocks.len() == 1
            && let Block::Paragraph(ref p) = cell.blocks[0]
        {
            let mut sub = DslWriter::new(self.opts);
            sub.write_paragraph(p, 0);
            let rendered = sub.finish();
            if !rendered.contains('\n') && rendered.len() <= 80 {
                self.out.push('[');
                self.out.push_str(&rendered);
                self.out.push(']');
                return;
            }
        }

        self.out.push_str("[\n");
        for block in &cell.blocks {
            self.write_block(block, depth + 1);
            self.out.push('\n');
        }
        self.push_indent(depth);
        self.out.push(']');
    }

    // ------------------------------------------------------------------------
    // Section & Visual Primitive Formatters
    // ------------------------------------------------------------------------

    fn format_section_args(&self, s: &SectionProps) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(w) = s.page_width {
            args.push(format!("width: {}", format_twips(w)));
        }
        if let Some(h) = s.page_height {
            args.push(format!("height: {}", format_twips(h)));
        }
        if let Some(ref o) = s.orient {
            args.push(format!("orient: {}", format_enum_val(o)));
        }
        if let Some(ref m) = s.margins
            && !m.is_empty()
        {
            let mut parts = Vec::new();
            if let Some(v) = m.top {
                parts.push(format!("top: {}", format_twips(v)));
            }
            if let Some(v) = m.right {
                parts.push(format!("right: {}", format_twips(v)));
            }
            if let Some(v) = m.bottom {
                parts.push(format!("bottom: {}", format_twips(v)));
            }
            if let Some(v) = m.left {
                parts.push(format!("left: {}", format_twips(v)));
            }
            if let Some(v) = m.header {
                parts.push(format!("header: {}", format_twips(v)));
            }
            if let Some(v) = m.footer {
                parts.push(format!("footer: {}", format_twips(v)));
            }
            if let Some(v) = m.gutter {
                parts.push(format!("gutter: {}", format_twips(v)));
            }
            args.push(format!("margins: ({})", parts.join(", ")));
        }
        if let Some(ref c) = s.cols {
            if c.space.is_none() && c.sep.is_none() {
                if let Some(n) = c.num {
                    args.push(format!("cols: {}", n));
                }
            } else {
                let mut parts = Vec::new();
                if let Some(n) = c.num {
                    parts.push(format!("num: {}", n));
                }
                if let Some(sp) = c.space {
                    parts.push(format!("space: {}", format_twips(sp)));
                }
                if let Some(sep) = c.sep {
                    parts.push(format!("sep: {}", sep));
                }
                args.push(format!("cols: ({})", parts.join(", ")));
            }
        }
        if let Some(ref st) = s.section_type {
            args.push(format!("type: {}", format_enum_val(st)));
        }
        if let Some(tp) = s.title_page {
            args.push(format!("title_page: {}", tp));
        }
        if !s.header_refs.is_empty() {
            args.push(format!("headers: {}", format_hf_refs(&s.header_refs)));
        }
        if !s.footer_refs.is_empty() {
            args.push(format!("footers: {}", format_hf_refs(&s.footer_refs)));
        }
        if !s.raw.is_empty() {
            args.push(format!("raw: {}", format_xml_list(&s.raw)));
        }
        args
    }

    fn format_color(&self, c: &Color) -> String {
        if self.opts.use_named_colors
            && let Some(name) = c.to_named()
        {
            return name.to_string();
        }
        match c {
            Color::Auto => "auto".to_string(),
            Color::Hex(h) => format!("\"{}\"", h),
        }
    }

    fn format_shading(&self, shd: &Shading) -> String {
        // Simple solid fill: `(val: "clear", color: auto, fill: X)` -> shorthand `X`
        if shd.val == "clear"
            && matches!(shd.color, Some(Color::Auto))
            && let Some(ref fill) = shd.fill
        {
            return self.format_color(fill);
        }
        let mut parts = vec![format!("val: {}", format_enum_val(&shd.val))];
        if let Some(ref c) = shd.color {
            parts.push(format!("color: {}", self.format_color(c)));
        }
        if let Some(ref f) = shd.fill {
            parts.push(format!("fill: {}", self.format_color(f)));
        }
        format!("({})", parts.join(", "))
    }

    fn format_border(&self, b: &Border) -> String {
        if (b.style == "none" || b.style == "nil")
            && b.size.is_none()
            && b.space.is_none()
            && b.color.is_none()
        {
            return b.style.clone();
        }
        let mut parts = vec![format!("style: {}", format_enum_val(&b.style))];
        if let Some(sz) = b.size {
            parts.push(format!("size: {}", format_eighth_points(sz)));
        }
        if let Some(sp) = b.space {
            parts.push(format!("space: {}", sp));
        }
        if let Some(ref c) = b.color {
            parts.push(format!("color: {}", self.format_color(c)));
        }
        format!("({})", parts.join(", "))
    }

    fn format_p_borders(&self, b: &ParagraphBorders) -> String {
        let mut parts = Vec::new();
        for (name, val) in [
            ("top", &b.top),
            ("bottom", &b.bottom),
            ("left", &b.left),
            ("right", &b.right),
            ("between", &b.between),
            ("bar", &b.bar),
        ] {
            if let Some(border) = val {
                parts.push(format!("{}: {}", name, self.format_border(border)));
            }
        }
        format!("({})", parts.join(", "))
    }

    fn format_tbl_borders(&self, b: &TableBorders) -> String {
        if let Some(all) = b.all_same() {
            return format!("(all: {})", self.format_border(all));
        }
        let mut parts = Vec::new();
        for (name, val) in [
            ("top", &b.top),
            ("bottom", &b.bottom),
            ("left", &b.left),
            ("right", &b.right),
            ("inside_h", &b.inside_h),
            ("inside_v", &b.inside_v),
        ] {
            if let Some(border) = val {
                parts.push(format!("{}: {}", name, self.format_border(border)));
            }
        }
        format!("({})", parts.join(", "))
    }

    fn format_cell_borders(&self, b: &CellBorders) -> String {
        let mut parts = Vec::new();
        for (name, val) in [
            ("top", &b.top),
            ("bottom", &b.bottom),
            ("left", &b.left),
            ("right", &b.right),
            ("tl2br", &b.tl2br),
            ("tr2bl", &b.tr2bl),
        ] {
            if let Some(border) = val {
                parts.push(format!("{}: {}", name, self.format_border(border)));
            }
        }
        format!("({})", parts.join(", "))
    }

    fn format_cell_margins(&self, m: &CellMargins) -> String {
        let mut parts = Vec::new();
        for (name, val) in [
            ("top", m.top),
            ("bottom", m.bottom),
            ("left", m.left),
            ("right", m.right),
        ] {
            if let Some(v) = val {
                parts.push(format!("{}: {}", name, format_twips(v)));
            }
        }
        format!("({})", parts.join(", "))
    }
}

// ============================================================================
// Formatting & Escaping Helpers
// ============================================================================

fn is_only_bold(p: &RunProps) -> bool {
    let probe = RunProps {
        bold: Some(true),
        ..Default::default()
    };
    p == &probe
}

fn inline_touches_ascii_alnum(inlines: &[Inline], idx: usize) -> bool {
    let prev_alnum = idx > 0
        && match &inlines[idx - 1] {
            Inline::Run(r) if r.props.is_empty() && r.attrs.is_empty() => r
                .as_single_text()
                .and_then(|t| t.chars().last())
                .map(|c| c.is_ascii_alphanumeric())
                .unwrap_or(false),
            _ => false,
        };
    let next_alnum = idx + 1 < inlines.len()
        && match &inlines[idx + 1] {
            Inline::Run(r) if r.props.is_empty() && r.attrs.is_empty() => r
                .as_single_text()
                .and_then(|t| t.chars().next())
                .map(|c| c.is_ascii_alphanumeric())
                .unwrap_or(false),
            _ => false,
        };
    prev_alnum || next_alnum
}

fn is_only_italic(p: &RunProps) -> bool {
    let probe = RunProps {
        italic: Some(true),
        ..Default::default()
    };
    p == &probe
}

fn is_only_strike(p: &RunProps) -> bool {
    let probe = RunProps {
        strike: Some(true),
        ..Default::default()
    };
    p == &probe
}

fn needs_explicit_t(s: &str) -> bool {
    s.contains('\n') || s.contains('\r') || s.contains('\t') || has_comment_seq(s)
}

fn has_comment_seq(s: &str) -> bool {
    if s.contains("/*") {
        return true;
    }
    let bytes = s.as_bytes();
    for i in 0..bytes.len().saturating_sub(1) {
        if bytes[i] == b'/' && bytes[i + 1] == b'/' && (i == 0 || bytes[i - 1] != b':') {
            return true;
        }
    }
    false
}

fn escape_inline_content(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        match ch {
            '\\' | '#' | '[' | ']' | '*' | '`' => {
                out.push('\\');
                out.push(ch);
            }
            '_' => {
                // Only escape `_` if it's NOT an intraword underscore (like `foo_bar`)
                let prev_alnum = i > 0 && chars[i - 1].is_ascii_alphanumeric();
                let next_alnum = i + 1 < chars.len() && chars[i + 1].is_ascii_alphanumeric();
                if prev_alnum && next_alnum {
                    out.push('_');
                } else {
                    out.push_str("\\_");
                }
            }
            '~' => {
                out.push_str("\\~");
            }
            other => out.push(other),
        }
    }
    out
}

fn escape_run_content(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' | '#' | '[' | ']' | '~' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out
}

fn format_quoted_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Format raw XML snippets as standard double-quoted strings for full Typst syntax compatibility.
fn format_xml_string(s: &str) -> String {
    format_quoted_string(s)
}

fn format_xml_list(items: &[String]) -> String {
    if items.len() == 1 {
        format_xml_string(&items[0])
    } else {
        let formatted: Vec<String> = items.iter().map(|s| format_xml_string(s)).collect();
        format_typst_list(&formatted)
    }
}

fn format_typst_list(items: &[String]) -> String {
    if items.len() == 1 {
        format!("({},)", items[0])
    } else {
        format!("({})", items.join(", "))
    }
}

fn format_enum_val(s: &str) -> String {
    if is_simple_ident(s) && !is_typst_keyword(s) {
        s.to_string()
    } else {
        format_quoted_string(s)
    }
}

fn is_typst_keyword(s: &str) -> bool {
    matches!(
        s,
        "true"
            | "false"
            | "not"
            | "and"
            | "or"
            | "let"
            | "set"
            | "show"
            | "context"
            | "if"
            | "else"
            | "for"
            | "in"
            | "while"
            | "break"
            | "continue"
            | "return"
            | "import"
            | "include"
            | "as"
    )
}

fn is_simple_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn format_str_dict(entries: &[(String, String)]) -> String {
    let parts: Vec<String> = entries
        .iter()
        .map(|(k, v)| {
            let key = if is_simple_ident(k) {
                k.clone()
            } else {
                format_quoted_string(k)
            };
            format!("{}: {}", key, format_quoted_string(v))
        })
        .collect();
    format!("({})", parts.join(", "))
}

fn format_hf_refs(refs: &[HeaderFooterRef]) -> String {
    let parts: Vec<String> = refs
        .iter()
        .map(|r| {
            format!(
                "(type: {}, id: {})",
                format_enum_val(&r.ref_type),
                format_quoted_string(&r.rel_id)
            )
        })
        .collect();
    format_typst_list(&parts)
}

fn is_default_namespaces(ns: &[(String, String)], blocks: &[Block]) -> bool {
    ns == default_namespaces_for_blocks(blocks).as_slice()
}
