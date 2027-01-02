#![cfg(feature = "standalone")]

use std::io::{Cursor, Read};
use typst2word::{
    compiler::{TypstWorld, compile_world},
    docx_writer::write_docx_to_bytes,
    extract::extract_document_ir_with_embed_mode,
    ir::{BlockNode, DocumentIr, FontEmbedMode},
    word_construct::build_word_document,
};

fn export(src: &str) -> (DocumentIr, String) {
    let world = TypstWorld::from_str(src, None);
    let compiled = compile_world(&world).unwrap();
    let ir = extract_document_ir_with_embed_mode(&compiled, &world, FontEmbedMode::None);
    let bytes = write_docx_to_bytes(&build_word_document(&ir)).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    zip.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    (ir, xml)
}

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

#[test]
fn literal_counters_keep_their_font_tab_alignment_and_group_boundaries() {
    let (_, xml) = export(
        r#"
#set text(size: 12pt)
#set par(justify: true)
#set enum(numbering: "[1]", body-indent: 5pt)
#block(inset: (left: 4pt, right: 6pt))[
  #block(breakable: false, enum([Alpha], [Bravo], [Charlie]))
  #enum(start: 4, [Delta], [Echo])
]
"#,
    );
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let paragraphs: Vec<_> = doc
        .descendants()
        .filter(|n| n.has_tag_name((W, "p")))
        .filter(|p| p.descendants().any(|n| n.has_tag_name((W, "tab"))))
        .collect();
    assert_eq!(paragraphs.len(), 5, "{xml}");
    for (i, p) in paragraphs.iter().enumerate() {
        let has = |name| p.descendants().any(|n| n.has_tag_name((W, name)));
        assert_eq!(has("keepLines"), i < 3);
        assert_eq!(has("keepNext"), i < 2);
        let tag = |name| p.descendants().find(|n| n.has_tag_name((W, name))).unwrap();
        assert_eq!(tag("jc").attribute((W, "val")), Some("both"));
        assert_eq!(tag("ind").attribute((W, "right")), Some("120"));
        let stop = tag("tab");
        assert_eq!(stop.attribute((W, "val")), Some("left"));
        assert_eq!(
            stop.attribute((W, "pos")),
            tag("ind").attribute((W, "left"))
        );
        let runs: Vec<_> = p.children().filter(|n| n.has_tag_name((W, "r"))).collect();
        let label = format!("[{}]", i + 1);
        assert_eq!(tag("t").text(), Some(label.as_str()));
        assert!(runs[0].descendants().any(|n| n.has_tag_name((W, "rFonts"))));
        assert!(
            runs[0]
                .descendants()
                .any(|n| n.has_tag_name((W, "sz")) && n.attribute((W, "val")) == Some("24"))
        );
        assert!(runs[1].children().any(|n| n.has_tag_name((W, "tab"))));
    }
}

#[test]
fn custom_marker_body_uses_the_same_spacing_as_an_equally_indented_paragraph() {
    let (ir, xml) = export(
        r#"
#set page(width: 340pt, margin: 20pt)
#set text(font: "Times New Roman", size: 12pt)
#set par(justify: true)
#let body = [In olden times when wishing still helped one, there lived a king whose daughters were all beautiful, and the youngest was so beautiful that the sun itself wondered.]
#block(inset: (left: 28pt), body)
#context enum(numbering: "[1]", body-indent: 28pt - measure("[1]").width, body)
"#,
    );
    let [
        BlockNode::Paragraph { id: normal, .. },
        BlockNode::Enum { items, .. },
    ] = ir.blocks.as_slice()
    else {
        panic!("expected a paragraph and a numbered list");
    };
    let body = items[0].blocks[0].node_id();
    let counts = &ir.layout(*normal).unwrap().line_char_counts;
    assert!(counts.len() > 1);
    assert_eq!(counts, &ir.layout(body).unwrap().line_char_counts);

    let doc = roxmltree::Document::parse(&xml).unwrap();
    let spacing: Vec<Vec<_>> = doc
        .descendants()
        .filter(|n| n.has_tag_name((W, "p")))
        .map(|p| {
            p.descendants()
                .filter(|n| n.has_tag_name((W, "spacing")))
                .filter_map(|n| n.attribute((W, "val")))
                .collect()
        })
        .collect();
    assert_eq!(spacing.len(), 2);
    assert!(!spacing[0].is_empty(), "expected a measurable correction");
    assert_eq!(spacing[0], spacing[1]);
    assert_eq!(xml.matches("<w:tab/>").count(), 1);
    assert!(!xml.contains("<w:br/>"));
}

#[test]
fn split_frame_resumes_the_enum_without_losing_the_marker_column() {
    let (ir, xml) = export(
        r#"
#set page(width: 300pt, height: 145pt, margin: 12pt)
#set text(size: 12pt)
#set enum(numbering: "[1]", body-indent: 5pt, spacing: 8pt)
#block(width: 100%, stroke: 0.5pt, breakable: true)[
  #block(inset: (x: 6pt), breakable: true)[
    #enum(..range(1, 27).map(n => [Entry #n]))
  ]
]
"#,
    );
    let frame = ir
        .blocks
        .iter()
        .find_map(|b| match b {
            BlockNode::Container(c) => Some(c),
            _ => None,
        })
        .expect("expected bordered list");
    let items = frame
        .body
        .iter()
        .find_map(|b| match b {
            BlockNode::Enum { items, .. } => Some(items),
            _ => None,
        })
        .expect("expected numbered list");
    assert_eq!(items.len(), 26);
    for (index, item) in items.iter().enumerate() {
        assert_eq!(item.number, Some(1 + index as u64));
        assert_eq!(item.marker_text, format!("[{}]", index + 1));
        assert!(!item.marker_runs.is_empty());
        let BlockNode::Paragraph { style, .. } = &item.blocks[0] else {
            panic!("expected a list item paragraph");
        };
        assert!((style.right_indent_pt - 6.0).abs() < 0.01, "item {index}");
    }
    assert!(items[0].marker_offset_pt > items[9].marker_offset_pt);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let stops: Vec<_> = doc
        .descendants()
        .filter(|n| n.has_tag_name((W, "tab")))
        .filter_map(|n| n.attribute((W, "pos")))
        .collect();
    assert_eq!(stops.len(), 26);
    assert!(stops.iter().all(|s| *s == stops[0]));
}

#[test]
fn alphabetic_custom_bullets_stay_a_list_across_frames() {
    let (ir, xml) = export(
        r#"
#set page(width: 280pt, height: 150pt, margin: 12pt)
#block(width: 100%, stroke: 0.5pt, breakable: true)[
  #list(marker: [Key], ..range(18).map(n => [Item #n]))
]
"#,
    );
    let frame = ir
        .blocks
        .iter()
        .find_map(|b| match b {
            BlockNode::Container(c) => Some(c),
            _ => None,
        })
        .expect("expected bordered list");
    assert!(matches!(&frame.body[..], [BlockNode::List { items, .. }] if items.len() == 18));
    assert_eq!(xml.matches(">Key</w:t>").count(), 18);
    assert_eq!(xml.matches("<w:tab/>").count(), 18);
    assert!(!xml.contains("<w:numPr>"));
}

#[test]
fn heading_preserves_regular_weight_and_separately_shaped_numbering() {
    let (_, xml) = export(
        r#"
#set heading(numbering: "1.")
#show heading: set text(font: "Libertinus Serif", weight: "regular", tracking: 0.2pt)
= #text(font: "DejaVu Sans Mono")[Example]
"#,
    );
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let runs: Vec<_> = doc
        .descendants()
        .filter(|n| n.has_tag_name((W, "r")))
        .collect();
    let number = runs[0];
    let family = |n: roxmltree::Node<'_, '_>| {
        n.descendants()
            .find(|r| r.has_tag_name((W, "rFonts")))
            .unwrap()
            .attribute((W, "ascii"))
            .unwrap()
            .to_owned()
    };
    assert_eq!(family(number), "Libertinus Serif");
    assert_ne!(family(number), family(runs[1]));
    assert!(
        number
            .descendants()
            .any(|n| n.has_tag_name((W, "spacing")) && n.attribute((W, "val")) == Some("4"))
    );
    for run in runs {
        assert!(
            run.descendants()
                .any(|n| n.has_tag_name((W, "b")) && n.attribute((W, "val")) == Some("0")),
            "{xml}"
        );
    }
}
