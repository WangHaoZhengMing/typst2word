//! Auxiliary OOXML part parsers: `core.xml`, `footnotes.xml`, `endnotes.xml`, `comments.xml`.

use crate::ir::{CommentItem, DocumentMetadata, FootnoteItem};
use crate::ooxml::DocxPackage;
use crate::ooxml::xml::{attr, collect_plain_text_from_subtree};

use super::context::ParseContext;

pub fn parse_metadata(pkg: &DocxPackage) -> DocumentMetadata {
    let mut meta = DocumentMetadata::default();
    let Some(xml) = pkg.read_text("docProps/core.xml") else {
        return meta;
    };
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return meta;
    };
    for node in doc.descendants().filter(|n| n.is_element()) {
        let val = node
            .text()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        match node.tag_name().name() {
            "title" => meta.title = val,
            "subject" => meta.subject = val,
            "creator" => meta.creator = val,
            "description" => meta.description = val,
            "keywords" => meta.keywords = val,
            "created" => meta.created = val,
            "modified" => meta.modified = val,
            _ => {}
        }
    }
    meta
}

pub fn parse_footnotes(pkg: &DocxPackage, ctx: &mut ParseContext<'_>, part: &str, is_endnote: bool) {
    let Some(xml) = pkg.read_text(part) else {
        return;
    };
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return;
    };
    let tag = if is_endnote { "endnote" } else { "footnote" };
    for node in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == tag)
    {
        let Some(id) = attr(node, "id") else {
            continue;
        };
        if let Some(t) = attr(node, "type")
            && matches!(t, "separator" | "continuationSeparator" | "continuationNotice")
        {
            continue;
        }
        if id == "-1" || id == "0" {
            continue;
        }
        let text = collect_plain_text_from_subtree(node).trim().to_string();
        if text.is_empty() {
            continue;
        }
        let item = FootnoteItem {
            id: id.to_string(),
            is_endnote,
            text,
        };
        if is_endnote {
            ctx.endnotes.insert(id.to_string(), item);
        } else {
            ctx.footnotes.insert(id.to_string(), item);
        }
    }
}

pub fn parse_comments(pkg: &DocxPackage, ctx: &mut ParseContext<'_>) {
    let Some(xml) = pkg.read_text("word/comments.xml") else {
        return;
    };
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return;
    };
    for node in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "comment")
    {
        let id = attr(node, "id").unwrap_or("").to_string();
        let author = attr(node, "author").map(str::to_string);
        let date = attr(node, "date").map(str::to_string);
        let text = collect_plain_text_from_subtree(node).trim().to_string();
        if !text.is_empty() {
            ctx.comments.push(CommentItem {
                id,
                author,
                date,
                text,
            });
        }
    }
}
