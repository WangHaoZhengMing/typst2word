#![cfg(feature = "standalone")]

use std::io::{Cursor, Read};
use typst2word::{
    compiler::{TypstWorld, compile_world},
    docx_writer::write_docx_to_bytes,
    extract::extract_document_ir_with_embed_mode,
    ir::{BlockNode, DocumentIr, FontEmbedMode},
    word_construct::build_word_document,
};

fn document_ir(body: &str) -> DocumentIr {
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
    extract_document_ir_with_embed_mode(&compiled, &world, FontEmbedMode::None)
}

fn document_xml(body: &str) -> String {
    xml_from_ir(&document_ir(body))
}

fn xml_from_ir(ir: &DocumentIr) -> String {
    let bytes = write_docx_to_bytes(&build_word_document(ir)).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    zip.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

#[test]
fn fixed_height_text_groups_reserve_bottom_space_without_an_extra_table() {
    for body in [
        "#block(width: 100%, height: 100pt)[First\n\nLast]",
        r"#block(width: 100%, height: 100pt)[First\ Last]",
        "#block(width: 100%, height: 100pt)[\n= Heading\n]",
    ] {
        let xml = document_xml(body);
        assert!(!xml.contains("<w:tbl>"));
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let gap = doc
            .descendants()
            .filter(|n| n.tag_name().name() == "spacing")
            .filter_map(|n| n.attributes().find(|a| a.name() == "after"))
            .last()
            .unwrap();
        assert!(gap.value().parse::<u32>().unwrap() > 800, "{body}: {xml}");
    }
}

#[test]
fn a_fixed_title_and_a_flexible_frame_retain_different_height_constraints() {
    let src = r#"
#block(width: 100%, height: 35pt)[#align(center + horizon)[Report]]
#block(width: 100%, stroke: line)[Body #v(2fr)]
"#;
    let ir = document_ir(src);
    let [
        BlockNode::Paragraph { style, .. },
        BlockNode::Container(frame),
    ] = &ir.blocks[..]
    else {
        panic!("expected a plain title followed by its frame");
    };
    assert_eq!(style.explicit_block_height_pt, Some(35.0));
    assert!(!style.sticky);
    assert_eq!(frame.trailing_space_fr, Some(2.0));
    assert_eq!(frame.explicit_height_pt, None);
    let word = build_word_document(&ir);
    let BlockNode::Table(table) = &word.blocks[1] else {
        panic!("expected a native frame")
    };
    let h = table.rows[0].height_pt.unwrap();
    assert!(
        (142.0..=145.0).contains(&h),
        "unexpected remaining height {h}"
    );
    let xml = xml_from_ir(&ir);
    assert!(xml.contains(r#"w:hRule="atLeast""#));
    assert!(!xml.contains("<w:cantSplit"));
    assert!(!xml.split_once("<w:tbl>").unwrap().0.contains("<w:keepNext"));
}

#[test]
fn a_flexible_multi_page_frame_sizes_only_its_last_row() {
    let xml = document_xml(
        r#"
#block(width: 100%, stroke: line, breakable: true)[
  #for i in range(25) { par([Entry #i]) }
  #v(1fr)
]"#,
    );
    assert_eq!(xml.matches("<w:tbl>").count(), 1);
    let rows: Vec<_> = xml.split("<w:tr>").skip(1).collect();
    assert_eq!(rows.len(), 2);
    assert!(!rows[0].contains("w:trHeight") && !rows[0].contains("w:cantSplit"));
    assert!(rows[1].contains("w:cantSplit") && rows[1].contains(r#"w:hRule="atLeast""#));
    let text: String = roxmltree::Document::parse(&xml)
        .unwrap()
        .descendants()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
        .collect();
    assert_eq!(text.matches("Entry").count(), 25);
}

#[test]
fn a_resumed_frame_keeps_the_paragraph_whole_and_fills_only_after_its_last_line() {
    let xml = document_xml(
        r#"
#show heading: set block(width: 100%, stroke: (bottom: line))
#block(width: 100%, stroke: line, breakable: true)[
  = Comments
  #block(width: 100%, breakable: true, inset: (y: 4pt))[
    One\ Two\ Three\ Four\ Five\ Six\ Seven\ Eight\ Nine\ Ten\ Eleven\ Twelve

    Ending
  ]
  #v(1fr)
]"#,
    );
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let row = doc
        .descendants()
        .find(|n| n.tag_name().name() == "tr")
        .unwrap();
    assert!(!xml.contains("<w:trHeight") && !xml.contains("<w:cantSplit"));
    assert_eq!(xml.matches("<w:tr>").count(), 1);
    let p = row
        .descendants()
        .filter(|n| n.tag_name().name() == "p")
        .last()
        .unwrap();
    assert!(xml[p.range()].contains("Ending"));
    let spacing = p
        .descendants()
        .find(|n| n.tag_name().name() == "spacing")
        .unwrap();
    let after = spacing.attributes().find(|a| a.name() == "after").unwrap();
    assert!(after.value().parse::<u32>().unwrap() > 0);
}

#[test]
fn ordinary_frames_and_internal_fractional_gaps_do_not_request_a_tail_row() {
    let xml = document_xml(
        r#"
#block(width: 100%, stroke: line)[Plain]
#block(width: 100%, stroke: line)[Start #v(1fr) End]
"#,
    );
    assert!(!xml.contains("<w:trHeight"));
}

#[test]
fn explicit_frame_height_is_a_bounded_minimum_even_with_cell_padding() {
    let mut ir =
        document_ir(r#"#block(width: 100%, stroke: 0.5pt, inset: 5pt, height: 80pt)[Editable]"#);
    let xml = xml_from_ir(&ir);
    // Word adds both cell margins outside the minimum row height.
    let outer_height = |xml: &str| {
        let doc = roxmltree::Document::parse(xml).unwrap();
        let tag = |name| {
            doc.descendants()
                .find(|n| n.tag_name().name() == name)
                .unwrap()
        };
        let twips = |node: roxmltree::Node<'_, '_>, key| {
            node.attributes()
                .find(|a| a.name() == key)
                .unwrap()
                .value()
                .parse::<i64>()
                .unwrap()
        };
        let height = tag("trHeight");
        assert!(
            height
                .attributes()
                .any(|a| a.name() == "hRule" && a.value() == "atLeast")
        );
        let margins: i64 = tag("tcMar")
            .children()
            .filter(|n| matches!(n.tag_name().name(), "top" | "bottom"))
            .map(|n| twips(n, "w"))
            .sum();
        assert!(margins > 0);
        twips(height, "val") + margins
    };
    assert_eq!(outer_height(&xml), 1580); // 80pt minus two 0.5pt borders
    let BlockNode::Container(frame) = &mut ir.blocks[0] else {
        panic!("expected an editable container");
    };
    frame.explicit_height_pt = Some(2000.0);
    assert_eq!(outer_height(&xml_from_ir(&ir)), 31680);
}

#[test]
fn long_frame_flows_below_its_title_without_changing_other_headings() {
    let xml = document_xml(
        r#"
= Outside
#pagebreak()
#block(width: 100%, height: 35pt)[#align(center)[Report]]
#block(width: 100%, stroke: line, breakable: true)[
  = Opening
  #lorem(120)
  == Subheading
  #lorem(75)
  #block(breakable: false)[Signature\ Date]
]"#,
    );
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let paragraph = |text: &str| {
        let p = doc
            .descendants()
            .find(|p| {
                p.tag_name().name() == "p"
                    && p.descendants()
                        .any(|t| t.is_text() && t.text().unwrap().contains(text))
            })
            .unwrap_or_else(|| panic!("missing paragraph {text}"));
        &xml[p.range()]
    };
    assert!(paragraph("Report").contains("pageBreakBefore"));
    assert!(
        paragraph("Opening").contains(r#"<w:pStyle w:val="Heading1"/><w:keepNext w:val="0"/>"#)
    );
    assert!(!paragraph("Outside").contains("keepNext"));
    assert!(!paragraph("Subheading").contains("keepNext"));
    assert!(paragraph("Signature").contains("<w:keepLines/>"));
    assert_eq!(xml.matches("<w:tbl>").count(), 1);
    assert!(!xml.contains("<w:cantSplit"));
    let end = xml.rsplit_once("</w:tbl>").unwrap().1;
    assert!(end.starts_with(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="20" w:lineRule="exact"/>"#
    ));
}

#[test]
fn a_resumed_paragraph_keeps_its_line_grid_without_a_second_bottom_inset() {
    let xml = document_xml(
        r#"
#set text(size: 12pt, top-edge: 0.88em, bottom-edge: -0.12em)
#set par(leading: 11.4pt, spacing: 11.4pt)
#show heading: set block(width: 100%, stroke: (bottom: line), inset: (y: 7pt))
#block(width: 100%, height: 35pt)[#align(center)[Report]]
#block(width: 100%, stroke: line, breakable: true)[
  = Opening
  #block(width: 100%, inset: (x: 5pt, y: 7pt), breakable: true)[
    Introductory text.

    Start #lorem(41)

    Next paragraph

    #v(25pt)
    #block(breakable: false)[Signature\ Date]
  ]
]"#,
    );
    let resumed = xml.split("<w:p>").find(|p| p.contains(">Start")).unwrap();
    assert!(!resumed.contains("keepLines"));
    assert!(resumed.contains(r#"w:after="0" w:line="468" w:lineRule="exact""#));
    let next = xml
        .split("<w:p>")
        .find(|p| p.contains("Next paragraph"))
        .unwrap();
    assert!(!next.contains(r#"w:after="0""#));
}

#[test]
fn ruled_frame_heading_override_respects_breakability_and_semantic_tables() {
    let xml = document_xml(
        r#"
#show heading: set block(width: 100%, stroke: (bottom: line))
#block(width: 100%, stroke: line, breakable: true)[
  = Comments
  Body
]
#block(width: 100%, stroke: line, breakable: false)[
  = Fixed
  Body
]
#table(columns: 1, [
  = Data
  Body
])
"#,
    );
    let (frame, rest) = xml.split_once("</w:tbl>").unwrap();
    assert!(frame.contains("Comments") && frame.contains(r#"<w:keepNext w:val="0"/>"#));
    // An indivisible block can be represented by a DrawingML text box.
    let (fixed, data) = rest.split_once("<w:tbl>").unwrap();
    assert!(fixed.contains("Fixed"));
    assert!(data.contains("Data") && data.contains("Heading1"));
    assert!(!rest.contains(r#"<w:keepNext w:val="0"/>"#));
    assert!(xml.contains("</w:tbl><w:sectPr>"));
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
