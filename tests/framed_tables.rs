#![cfg(feature = "standalone")]

use std::io::{Cursor, Read};
use typst2word::{
    compiler::{TypstWorld, compile_world},
    docx_writer::write_docx_to_bytes,
    extract::extract_document_ir_with_embed_mode,
    ir::FontEmbedMode,
    word_construct::build_word_document,
};

fn document_xml(body: &str) -> String {
    let preamble = r#"
#set page(width: 280pt, height: 220pt, margin: 20pt)
#set block(spacing: 0pt)
#set par(leading: 0pt, spacing: 0pt)
#set text(size: 11pt, top-edge: 13pt, bottom-edge: -5pt)
#let line = 0.48pt
#let dash = (thickness: line, dash: (2pt, 0.5pt))
#let frame(body, top: true, bottom: true) = {
  let lower = if bottom { line }
  block(width: 100%, stroke: (top: if top { line } else { dash }, bottom: lower),
    inset: (top: if top { 2 * line } else { 0pt }, bottom: if bottom { 2 * line } else { 0pt }),
    block(width: 100%, stroke: (top: if top { line }, bottom: lower),
      inset: (top: line, bottom: if bottom { line } else { 0pt }),
      block(width: 100%, stroke: (x: 2 * line), outset: (x: -line),
        inset: (left: 5pt, right: 7pt), body)))
}
"#;
    let src = format!("{preamble}\n{body}");
    let world = TypstWorld::from_str(&src, None);
    let compiled = compile_world(&world).unwrap();
    let ir = extract_document_ir_with_embed_mode(&compiled, &world, FontEmbedMode::None);
    let bytes = write_docx_to_bytes(&build_word_document(&ir)).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    zip.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

#[test]
fn split_frame_preserves_native_edges_dividers_and_continuous_text() {
    let xml = document_xml(
        r#"
#frame[
  Caption
  #block(width: 100%, height: 1pt, stroke: (top: dash), outset: (left: 5pt, right: 7pt))
  #par[#lorem(80)]
  #block(width: 100%, height: 1pt, stroke: (top: line), outset: (left: 5pt, right: 7pt))
  Signature
]"#,
    );
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let count = |name: &str| {
        doc.descendants()
            .filter(|n| n.tag_name().name() == name)
            .count()
    };
    assert_eq!(count("tbl"), 1);
    assert_eq!(count("tr"), 3);
    assert_eq!(count("p"), 3);
    assert_eq!(count("drawing"), 0);
    assert_eq!(count("cantSplit"), 0);
    assert_eq!(xml.matches(r#"w:val="double""#).count(), 2);
    assert_eq!(xml.matches(r#"w:val="dashed""#).count(), 2);
    assert_eq!(xml.matches(r#"<w:right w:val="single""#).count(), 3);
    assert_eq!(xml.matches(r#"<w:left w:val="single""#).count(), 3);
    assert!(xml.contains(r#"w:line="360" w:lineRule="exact""#));
}

#[test]
fn complementary_caption_and_body_share_one_table() {
    let xml = document_xml(
        r#"
#frame(bottom: false)[Caption]
#frame(top: false)[Body]
"#,
    );
    assert_eq!(xml.matches("<w:tbl>").count(), 1);
    assert_eq!(xml.matches("<w:tr>").count(), 2);
    assert_eq!(xml.matches(r#"w:val="double""#).count(), 2);
    assert_eq!(xml.matches(r#"w:val="dashed""#).count(), 2);
}

#[test]
fn framed_form_keeps_space_for_handwritten_comments() {
    let xml = document_xml(
        r#"
#frame[
  Comments
  #block(height: 80pt)
]"#,
    );
    // 80pt of breakable space is a 1pt line plus 79pt of paragraph spacing.
    assert_eq!(xml.matches("<w:tbl>").count(), 1);
    assert!(xml.contains(r#"w:after="1580""#));
    assert!(xml.contains(r#"w:line="20" w:lineRule="exact""#));
}

#[test]
fn distinct_nested_boxes_and_short_rules_keep_their_own_structure() {
    let xml = document_xml(
        r#"
#block(width: 100%, stroke: (y: 1pt), inset: 10pt)[
  #block(width: 100%, stroke: (x: 1pt), inset: 4pt)[
    First
    #block(width: 50%, height: 1pt, stroke: (top: line))
    Last
  ]
]"#,
    );
    assert_eq!(xml.matches("<w:tbl>").count(), 2);
    assert_eq!(xml.matches("<w:tr>").count(), 2);
    assert!(xml.contains("First") && xml.contains("Last"));
}
