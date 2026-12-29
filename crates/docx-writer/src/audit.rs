//! Checks over emitted Word parts. Extraction counts cannot detect a broken
//! field, an orphaned bookmark, or the number of tables after lowering.
use std::collections::BTreeSet;
use word_construct::model::{
    ConversionQuality as Quality, ConversionReport, NodeId, WordOutputReport,
};

use crate::writer::DocxWriter;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

#[derive(Default)]
pub(crate) struct Fallbacks {
    pub tables: BTreeSet<NodeId>,
    pub framed: bool,
    pub split_table: bool,
    pub literal_marker: bool,
    pub static_outline: bool,
}

impl DocxWriter<'_> {
    pub(crate) fn audit_output<'a>(
        &self,
        source: &ConversionReport,
        parts: impl Iterator<Item = (&'a str, &'a str)>,
        numbering: &'a str,
    ) -> WordOutputReport {
        let mut output = inspect_parts(parts, numbering);
        let mut note = |condition, quality, text: &str| {
            if condition {
                output.quality = output.quality.max(quality);
                output.notes.push(text.to_owned());
            }
        };
        let f = &self.fallbacks;
        note(
            f.framed,
            Quality::Approximate,
            "带边框或底色的容器用 Word 表格排版，分页可能有差异。",
        );
        note(
            f.split_table,
            Quality::Degraded,
            "为保留分组表头或重复表尾，部分表格已拆分。修改内容后请复查分页。",
        );
        note(
            f.literal_marker,
            Quality::Degraded,
            "自定义列表标记按文字保留，无法自动重新编号。",
        );
        note(
            f.static_outline,
            Quality::Degraded,
            "自定义目录保留原条目，更新域时不会重新收集标题。",
        );
        if !source.font_fallback_warnings.is_empty() {
            output.quality = output.quality.max(Quality::Approximate);
        }
        if !source.unsupported_elements.is_empty() {
            output.quality = output.quality.max(Quality::Unsupported);
        }
        if output.footnotes_count < source.footnotes_count {
            output.structural_errors.push(format!(
                "源文档有 {} 条脚注，Word 仅输出 {} 条。",
                source.footnotes_count, output.footnotes_count
            ));
        }
        if !output.structural_errors.is_empty() {
            output.quality = Quality::Loss;
        }
        output
    }
}

fn inspect_parts<'a>(
    parts: impl Iterator<Item = (&'a str, &'a str)>,
    numbering: &'a str,
) -> WordOutputReport {
    let mut result = WordOutputReport::default();
    let errors = &mut result.structural_errors;
    let mut bookmarks = BTreeSet::new();
    let mut targets = BTreeSet::new();
    let mut notes = BTreeSet::new();
    let mut references = BTreeSet::new();
    let mut numbers = BTreeSet::new();
    let mut used_numbers = BTreeSet::new();

    for (part, xml) in parts.chain(std::iter::once(("numbering", numbering))) {
        let doc = match roxmltree::Document::parse(xml) {
            Ok(doc) => doc,
            Err(err) => {
                errors.push(format!("无法解析 {part}.xml，{err}"));
                continue;
            }
        };
        let mut open = BTreeSet::new();
        let mut fields = Vec::new();
        for n in doc
            .descendants()
            .filter(|n| n.tag_name().namespace() == Some(W))
        {
            let attr = |key| n.attribute((W, key)).unwrap_or("");
            let id = attr("id");
            match n.tag_name().name() {
                "tbl" => result.tables_count += 1,
                "bookmarkStart" => {
                    let name = attr("name");
                    if !bookmarks.insert(name.to_owned()) {
                        errors.push(format!("书签 {name} 重复。"));
                    }
                    if !open.insert(id) {
                        errors.push(format!("{part} 重复打开书签 {id}。"));
                    }
                }
                "bookmarkEnd" if !open.remove(id) => {
                    errors.push(format!("{part} 中的书签 {id} 缺少起始标记。"))
                }
                "hyperlink" if !attr("anchor").is_empty() => {
                    targets.insert(attr("anchor").to_owned());
                }
                "fldChar" => match attr("fldCharType") {
                    "begin" => fields.push(false),
                    "separate" if fields.last() == Some(&false) => {
                        *fields.last_mut().unwrap() = true
                    }
                    "end" if fields.pop().is_some() => (),
                    _ => errors.push(format!("{part} 中的域标记不匹配。")),
                },
                "instrText" | "fldSimple" => {
                    let code = if n.has_tag_name((W, "fldSimple")) {
                        attr("instr")
                    } else {
                        if fields.last() != Some(&false) {
                            errors.push(format!("{part} 中的域代码位于域之外。"));
                        }
                        n.text().unwrap_or_default()
                    };
                    let mut args = code.split_whitespace();
                    match args.next() {
                        Some("PAGEREF" | "REF" | "NOTEREF") => {
                            targets.insert(
                                args.next().unwrap_or_default().trim_matches('"').to_owned(),
                            );
                        }
                        Some("TOC") => result.dynamic_tocs_count += 1,
                        _ => {}
                    }
                }
                "footnote" if attr("type").is_empty() => {
                    if !notes.insert(id.to_owned()) {
                        errors.push(format!("脚注 {id} 的正文重复。"));
                    }
                    if !n.descendants().any(|child| {
                        child.has_tag_name((W, "t"))
                            && child.text().is_some_and(|t| !t.trim().is_empty())
                            || child.has_tag_name((W, "drawing"))
                            || child.tag_name().name() == "oMath"
                    }) {
                        errors.push(format!("脚注 {id} 正文为空。"));
                    }
                }
                "footnoteReference" => {
                    references.insert(id.to_owned());
                }
                "num" => {
                    numbers.insert(attr("numId").to_owned());
                }
                "numId" if attr("val") != "0" => {
                    used_numbers.insert(attr("val").to_owned());
                }
                _ => {}
            }
        }
        if !open.is_empty() || !fields.is_empty() {
            errors.push(format!(
                "{part} 有 {} 个未闭合的书签、{} 个未闭合的域。",
                open.len(),
                fields.len()
            ));
        }
    }
    result.footnotes_count = notes.len();
    for name in targets.difference(&bookmarks) {
        errors.push(format!("内部引用缺少目标书签 {name}。"));
    }
    for id in notes.symmetric_difference(&references) {
        errors.push(format!("脚注 {id} 的引用与正文不匹配。"));
    }
    for id in used_numbers.difference(&numbers) {
        errors.push(format!("列表缺少编号定义 {id}。"));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use word_construct::{WordDocument, model::UnsupportedIr};

    fn check(body: &str, notes: &str, source: &ConversionReport) -> WordOutputReport {
        let body = format!(r#"<w:document xmlns:w="{W}">{body}</w:document>"#);
        let notes = format!(r#"<w:footnotes xmlns:w="{W}">{notes}</w:footnotes>"#);
        let doc = WordDocument::default();
        DocxWriter::new(&doc).audit_output(
            source,
            [("document", body.as_str()), ("footnotes", notes.as_str())].into_iter(),
            &format!(r#"<w:numbering xmlns:w="{W}"/>"#),
        )
    }

    #[test]
    fn missing_targets_are_detected_even_when_all_tags_exist() {
        let body = r#"<w:bookmarkStart w:id="1" w:name="A"/><w:bookmarkEnd w:id="1"/>
            <w:hyperlink w:anchor="B"/><w:fldSimple w:instr="PAGEREF C"/>
            <w:footnoteReference w:id="3"/><w:numPr><w:numId w:val="4"/></w:numPr>"#;
        let result = check(
            body,
            r#"<w:footnote w:id="2"><w:p><w:r><w:t>Note</w:t></w:r></w:p></w:footnote>"#,
            &Default::default(),
        );
        assert_eq!(result.quality, Quality::Loss);
        assert_eq!(result.structural_errors.len(), 5);
        for missing in ["B", "C", "2", "3", "4"] {
            assert!(
                result
                    .structural_errors
                    .iter()
                    .any(|detail| detail.contains(missing))
            );
        }
    }

    #[test]
    fn orphaned_fields_duplicate_bookmarks_and_blank_notes_are_reported() {
        let body = r#"<w:bookmarkStart w:id="1" w:name="A"/><w:bookmarkEnd w:id="1"/>
            <w:bookmarkStart w:id="2" w:name="A"/><w:bookmarkEnd w:id="2"/>
            <w:fldChar w:fldCharType="begin"/><w:footnoteReference w:id="1"/>"#;
        let result = check(
            body,
            r#"<w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r></w:p></w:footnote>"#,
            &Default::default(),
        );
        assert_eq!(result.quality, Quality::Loss);
        assert_eq!(result.structural_errors.len(), 3);
    }

    #[test]
    fn quality_reports_the_most_severe_detected_issue() {
        let mut report = ConversionReport::default();
        assert_eq!(check("", "", &report).quality, Quality::Complete);
        report.font_fallback_warnings.push("fallback".into());
        assert_eq!(check("", "", &report).quality, Quality::Approximate);
        report.unsupported_elements.push(UnsupportedIr {
            element_name: "example".into(),
            reason: "example".into(),
            source_location: None,
        });
        assert_eq!(check("", "", &report).quality, Quality::Unsupported);
        report.footnotes_count = 1;
        assert_eq!(check("", "", &report).quality, Quality::Loss);
    }
}
