#![cfg(feature = "standalone")]

use std::io::{Cursor, Read};
use typst2word::{
    compiler::{TypstWorld, compile_world},
    docx_writer::write_docx_with_report,
    extract::extract_document_ir_with_embed_mode,
    ir::{ConversionQuality, FontEmbedMode, WordOutputReport},
    word_construct::build_word_document,
};

struct Export {
    body: String,
    styles: String,
    settings: String,
    numbering: String,
    notes: String,
    pages: usize,
    output: WordOutputReport,
}

fn export(source: &str) -> Export {
    let world = TypstWorld::from_str(source, None);
    let compiled = compile_world(&world).unwrap();
    let mut ir = extract_document_ir_with_embed_mode(&compiled, &world, FontEmbedMode::None);
    assert!(ir.report.output.is_none());
    let bytes = write_docx_with_report(
        &build_word_document(&ir),
        Default::default(),
        &mut ir.report,
    )
    .unwrap();
    let output = ir.report.output.unwrap();
    assert!(
        output.structural_errors.is_empty(),
        "{:?}",
        output.structural_errors
    );
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut part = |name| {
        let mut xml = String::new();
        archive
            .by_name(name)
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        roxmltree::Document::parse(&xml).unwrap();
        xml
    };
    Export {
        body: part("word/document.xml"),
        styles: part("word/styles.xml"),
        settings: part("word/settings.xml"),
        numbering: part("word/numbering.xml"),
        notes: part("word/footnotes.xml"),
        pages: ir.report.pages_count,
        output,
    }
}

#[test]
fn adjacent_independent_frames_keep_widths_and_boundaries() {
    let x = export(
        r#"
#block(width: 120pt, stroke: 1pt, inset: 4pt)[A]
#block(width: 280pt, stroke: 1pt, inset: 10pt)[B]
#block(width: 200pt, stroke: 1pt, inset: 8pt)[C]
#block(width: 200pt, stroke: 1pt, inset: 8pt)[D]
"#,
    );
    assert_eq!(x.body.matches("<w:tbl>").count(), 4);
    let xml = roxmltree::Document::parse(&x.body).unwrap();
    let widths: Vec<_> = xml
        .descendants()
        .filter(|n| n.tag_name().name() == "gridCol")
        .map(|n| n.attributes().find(|a| a.name() == "w").unwrap().value())
        .collect();
    assert_eq!(widths, ["2400", "5600", "4000", "4000"]);
    assert_eq!(x.output.tables_count, 4);
    assert_eq!(x.output.quality, ConversionQuality::Approximate);
}

#[test]
fn header_groups_exclude_data_rows() {
    let x = export(
        r#"
#set page(width: 300pt, height: 250pt, margin: 15pt)
#table(columns: (1fr, 1fr),table.header([TopicA], [Description]), [EntryA],[Original],
  table.header([TopicB],[Description]), ..range(1,49).map(i=>[B#i]))
"#,
    );
    assert!(x.pages > 1);
    assert_eq!(x.body.matches("<w:tbl>").count(), 2);
    let xml = roxmltree::Document::parse(&x.body).unwrap();
    let rows: Vec<_> = xml
        .descendants()
        .filter(|n| n.tag_name().name() == "tr")
        .collect();
    assert_eq!(rows.len(), 27);
    let headers: Vec<_> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, row)| {
            row.descendants()
                .any(|n| n.tag_name().name() == "tblHeader")
                .then_some(i)
        })
        .collect();
    assert_eq!(headers, [0, 2]);
    assert_eq!(x.body.matches("EntryA").count(), 1);
}

#[test]
fn disabling_a_later_header_retires_the_previous_group() {
    let x = export(
        r#"
#set page(width: 300pt, height: 250pt, margin: 15pt)
#table(columns: (1fr, 1fr),
  table.header([First], [Description]), [RowA],[Original],
  table.header(repeat: false, [Second],[Description]), ..range(1,49).map(i=>[B#i]))
"#,
    );
    assert!(x.pages > 1);
    let parts: Vec<_> = x.body.split("<w:tbl>").skip(1).collect();
    assert_eq!(parts.len(), 2);
    assert!(parts[0].contains("<w:tblHeader"));
    assert!(parts[1].contains("Second") && !parts[1].contains("<w:tblHeader"));
}

#[test]
fn nested_headers_retain_the_parent_on_continuation_pages() {
    let x = export(
        r#"
#set page(width: 300pt, height: 250pt, margin: 15pt)
#table(columns: (1fr, 1fr),
  table.header([Parent], [Description]), [RowA],[Original],
  table.header(level: 2, [Child], [Description]), ..range(1,49).map(i=>[B#i]),
  table.footer(repeat: false, [Summary], [End]))
"#,
    );
    assert!(x.pages > 1);
    assert_eq!(x.body.matches("Parent").count(), x.pages);
    assert_eq!(x.body.matches("Child").count(), x.pages);
    assert_eq!(x.body.matches("Summary").count(), 1);
    assert_eq!(x.body.matches("RowA").count(), 1);
    for i in 1..=48 {
        assert_eq!(x.body.matches(&format!(">B{i}<")).count(), 1);
    }
}

#[test]
fn footer_repeats_once_per_source_page_without_repeating_the_header() {
    let x = export(
        r#"
#set page(height: 148pt, width: 250pt, margin: 16pt)
#table(columns: 2, table.header(repeat: false, [Heading], [Title]),
  ..range(1,31).map(i=>[Item#i]), table.footer(repeat: true,[Total],[Done]))
"#,
    );
    assert!(x.pages > 1);
    assert!(!x.body.contains("<w:tblHeader"));
    assert_eq!(x.body.matches("Heading").count(), 1);
    assert_eq!(x.body.matches("Total").count(), x.pages);
    assert_eq!(x.body.matches("<w:pageBreakBefore").count(), x.pages - 1);
    for i in 1..=30 {
        assert_eq!(x.body.matches(&format!(">Item{i}<")).count(), 1);
    }
}

#[test]
fn repeated_headers_and_footers_keep_one_link_destination() {
    let x = export(
        r#"
#set page(height: 148pt, width: 250pt, margin: 16pt)
#table(columns: 2, table.header([Heading], [Title]),
  ..range(1,31).map(i=>[Item#i]), table.footer([Total],[Done])) <data>
#link(<data>)[Back]
"#,
    );
    assert!(x.pages > 1);
    let tables = x.body.matches("<w:tbl>").count();
    assert!(tables > 1);
    assert_eq!(x.body.matches("Heading").count(), tables);
    assert_eq!(x.body.matches("Total").count(), tables);
    let xml = roxmltree::Document::parse(&x.body).unwrap();
    let target = xml
        .descendants()
        .find(|n| n.tag_name().name() == "hyperlink")
        .unwrap()
        .attributes()
        .find(|a| a.name() == "anchor")
        .unwrap()
        .value();
    assert_eq!(
        xml.descendants()
            .filter(|n| n.tag_name().name() == "bookmarkStart"
                && n.attributes()
                    .any(|a| a.name() == "name" && a.value() == target))
            .count(),
        1
    );
}

#[test]
fn native_headers_and_nonrepeating_footers_stay_in_one_table() {
    let x = export(
        r#"
#set page(height: 180pt, width: 300pt, margin: 15pt)
#table(columns: (1fr,1fr), row-gutter: 2pt, table.header([Name],[Description]),
  ..range(1,41).map(i=>[Number #i]),table.footer(repeat: false,[Total],[Done]))
"#,
    );
    assert!(x.pages > 1);
    assert_eq!(x.body.matches("<w:tbl>").count(), 1);
    assert_eq!(x.body.matches("<w:tblHeader").count(), 1);
    assert_eq!(x.body.matches("Total").count(), 1);
}

#[test]
fn invisible_text_keeps_advance_without_becoming_automatic_color() {
    let x = export(
        r##"
A #text(fill: rgb("#ff000000"))[DO-NOT-SHOW] Z
#par[#text(fill: rgb("#ff000080"))[visible]]
#block(fill: black)[#text(fill: white.transparentize(100%))[INVISIBLE]]
"##,
    );
    assert!(!x.body.contains("DO-NOT-SHOW") && !x.body.contains("INVISIBLE"));
    assert!(x.body.contains("<w:drawing>"));
    assert!(x.body.contains("FF7F7F") && x.body.contains("visible"));
}

#[test]
fn native_numbering_restarts_only_at_discontinuities_and_keeps_custom_bullets() {
    let x = export(
        r#"
#enum([One], enum.item(4)[Four], enum.item(6)[Six], [Seven])
#par[Between]
#enum(reversed: true, [Third], [Second], [First])
#list(marker: [XXX], [A], [B])
"#,
    );
    let numbering = roxmltree::Document::parse(&x.numbering).unwrap();
    let starts: Vec<_> = numbering
        .descendants()
        .filter(|n| n.tag_name().name() == "startOverride")
        .map(|n| n.attributes().find(|a| a.name() == "val").unwrap().value())
        .collect();
    assert_eq!(starts, ["1", "4", "6", "3", "2", "1"]);
    assert_eq!(x.body.matches("<w:numPr>").count(), 7);
    assert_eq!(x.body.matches("XXX").count(), 2);
    assert_eq!(x.output.quality, ConversionQuality::Degraded);
    // Resolve each paragraph's actual numbering instance. Correct overrides
    // are insufficient if the paragraphs still use a shared numId.
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let mut counters = std::collections::HashMap::new();
    for num in numbering
        .descendants()
        .filter(|n| n.has_tag_name((W, "num")))
    {
        if let Some(start) = num
            .descendants()
            .find(|n| n.has_tag_name((W, "startOverride")))
        {
            counters.insert(
                num.attribute((W, "numId")).unwrap(),
                start
                    .attribute((W, "val"))
                    .unwrap()
                    .parse::<usize>()
                    .unwrap(),
            );
        }
    }
    let body = roxmltree::Document::parse(&x.body).unwrap();
    let mut actual = Vec::new();
    for p in body.descendants().filter(|n| n.has_tag_name((W, "p"))) {
        if let Some(id) = p.descendants().find(|n| n.has_tag_name((W, "numId"))) {
            let next = counters.get_mut(id.attribute((W, "val")).unwrap()).unwrap();
            let text = p
                .descendants()
                .find(|n| n.has_tag_name((W, "t")))
                .unwrap()
                .text()
                .unwrap();
            actual.push((text, *next));
            *next += 1;
        }
    }
    assert_eq!(
        actual,
        [
            ("One", 1),
            ("Four", 4),
            ("Six", 6),
            ("Seven", 7),
            ("Third", 3),
            ("Second", 2),
            ("First", 1)
        ]
    );
}

#[test]
fn references_reuse_the_declaration_without_blank_notes() {
    let x = export(
        r#"First#footnote[Apple text.]<ap>, again#footnote(<ap>), again#footnote(<ap>) and next#footnote[Orange text.]."#,
    );
    assert_eq!(x.body.matches("<w:footnoteReference ").count(), 2);
    assert_eq!(x.body.matches("NOTEREF _typst_note_1 ").count(), 2);
    assert_eq!(x.body.matches(r#"w:name="_typst_note_1""#).count(), 1);
    assert_eq!(x.notes.matches("<w:footnote w:id=").count(), 2);
    assert_eq!(x.notes.matches("Apple text.").count(), 1);
    assert_eq!(x.notes.matches("Orange text.").count(), 1);
    assert!(!x.body.contains("_typst_note_2"));
}

#[test]
fn explicit_blank_pages_are_preserved_but_weak_breaks_stay_weak() {
    for source in [
        "First#pagebreak()#pagebreak()Third",
        "#pagebreak()#pagebreak()Only body.#pagebreak()#pagebreak()",
        "#pagebreak(weak: true)Only body.#pagebreak(weak: true)",
    ] {
        let x = export(source);
        assert_eq!(
            x.body.matches("<w:pageBreakBefore").count() + 1,
            x.pages,
            "{source}"
        );
    }
}

#[test]
fn links_to_labeled_inline_table_and_block_each_have_one_destination() {
    let x = export(
        r#"
#link(<last>)[heading] #link(<span>)[word] #link(<tbl>)[table] #link(<frame>)[block]
#par[Text before #strong[Important]<span> after.]
#table(columns: 2, [alpha],[beta]) <tbl>
#block(stroke: 1pt)[Inside] <frame>
= Last <last>
"#,
    );
    let doc = roxmltree::Document::parse(&x.body).unwrap();
    let targets: Vec<_> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "hyperlink")
        .filter_map(|n| {
            n.attributes()
                .find(|a| a.name() == "anchor")
                .map(|a| a.value())
        })
        .collect();
    assert_eq!(targets.len(), 4);
    for name in targets {
        assert_eq!(
            doc.descendants()
                .filter(|n| n.tag_name().name() == "bookmarkStart"
                    && n.attributes()
                        .any(|a| a.name() == "name" && a.value() == name))
                .count(),
            1,
            "{name}"
        );
    }
}

#[test]
fn multipage_frame_keeps_a_single_unbroken_paragraph_and_bookmark() {
    let x = export(
        r#"
#set page(width: 300pt, height: 180pt, margin: 15pt)
#set par(justify: false)
#block(width: 100%, stroke: 0.5pt, inset: 6pt)[#par[#for i in range(1,161) { [Token#i ] }]]
"#,
    );
    assert!(x.pages >= 3);
    assert_eq!(x.body.matches("<w:p>").count(), 1);
    assert_eq!(x.body.matches("<w:bookmarkStart ").count(), 1);
    let xml = roxmltree::Document::parse(&x.body).unwrap();
    let text: String = xml
        .descendants()
        .filter(|n| n.tag_name().name() == "t")
        .filter_map(|n| n.text())
        .collect();
    assert_eq!(
        text.trim(),
        (1..=160)
            .map(|i| format!("Token{i}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
}

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

#[test]
fn dynamic_toc_wraps_only_cached_entries_and_respects_depth() {
    let x = export(
        r#"
#outline(title: [Directory], depth: 2)
= Opening
== Details
=== Deeper
#heading(outlined: false)[Private]
= Ending
"#,
    );
    let xml = roxmltree::Document::parse(&x.body).unwrap();
    let mut depth = 0;
    let mut page_refs = 0;
    let mut cached = String::new();
    let mut instructions = Vec::new();
    for n in xml
        .descendants()
        .filter(|n| n.tag_name().namespace() == Some(W))
    {
        match n.tag_name().name() {
            "fldChar" => match n.attribute((W, "fldCharType")).unwrap() {
                "begin" => {
                    depth += 1;
                    assert!(n.attribute((W, "dirty")).is_none());
                }
                "end" => {
                    assert!(depth > 0);
                    depth -= 1;
                }
                _ => {}
            },
            "instrText" => {
                let code = n.text().unwrap().trim();
                if code.starts_with("TOC ") {
                    assert_eq!(depth, 1);
                    instructions.push(code);
                } else if code.starts_with("PAGEREF ") {
                    assert_eq!(depth, 2);
                    page_refs += 1;
                }
            }
            "t" if depth == 1 => cached.push_str(n.text().unwrap_or_default()),
            _ => {}
        }
    }
    assert_eq!(instructions, [r#"TOC \o "1-2" \h \z"#]);
    assert_eq!(depth, 0);
    assert_eq!(page_refs, 3);
    assert_eq!(
        cached.split_whitespace().collect::<Vec<_>>(),
        ["Opening", "Details", "Ending"]
    );
    assert_eq!(x.output.dynamic_tocs_count, 1);
    assert_eq!(x.body.matches("UnlistedHeading1").count(), 2);
    assert_eq!(outline_level(&x, "UnlistedHeading1"), Some(9));
}

fn outline_level(export: &Export, style: &str) -> Option<u8> {
    let xml = roxmltree::Document::parse(&export.styles).unwrap();
    xml.descendants()
        .find(|n| n.attribute((W, "styleId")) == Some(style))?
        .descendants()
        .find(|n| n.has_tag_name((W, "outlineLvl")))?
        .attribute((W, "val"))?
        .parse()
        .ok()
}

#[test]
fn empty_toc_can_be_updated_and_deep_heading_styles_are_defined_on_demand() {
    let empty = export("#outline()\nBody only.");
    assert_eq!(empty.output.dynamic_tocs_count, 1);
    assert!(!empty.body.contains(" PAGEREF "));
    assert_eq!(outline_level(&empty, "Heading9"), None);

    let deep =
        export("#outline(title: none)\n#heading(level: 7)[Seventh]\n#heading(level: 9)[Ninth]");
    assert!(deep.body.contains(r#"TOC \o "1-9""#));
    assert_eq!(deep.body.matches(" PAGEREF ").count(), 2);
    assert_eq!(outline_level(&deep, "Heading7"), Some(6));
    assert_eq!(outline_level(&deep, "Heading9"), Some(8));
}

#[test]
fn outline_across_pages_stays_one_field_and_custom_selectors_keep_their_targets() {
    let multiple = export(
        r#"
#set page(width: 300pt, height: 180pt, margin: 15pt)
#outline(title: none)
#pagebreak()
#for i in range(1,26) {heading([Section #i])}
"#,
    );
    assert!(multiple.pages >= 3);
    assert_eq!(multiple.output.dynamic_tocs_count, 1);
    assert_eq!(multiple.body.matches(" PAGEREF ").count(), 25);

    let figures = export(
        r#"
#outline(target: figure, title: [Diagrams])
= Unrelated
#figure(rect(width: 3cm, height: 1cm), caption: [A drawing])
"#,
    );
    assert_eq!(figures.output.dynamic_tocs_count, 0);
    assert_eq!(figures.output.quality, ConversionQuality::Degraded);
    assert!(figures.body.contains(" PAGEREF "));
    assert_eq!(figures.body.matches("Unrelated").count(), 1);
}

#[test]
fn citations_target_the_correct_entry_in_bibliography_order() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("refs.bib"),
        r#"
@article{knuth84, title={Literate Programming}, author={Knuth, Donald}, year={1984}}
@article{adams20, title={Document Review}, author={Adams, Anne}, year={2020}}
"#,
    )
    .unwrap();
    let (bytes, ir) = typst2word::convert_typst_str_to_docx_bytes(
        r#"
See @knuth84 and #cite(<adams20>) and @knuth84.
#bibliography("refs.bib", style: "apa")
"#,
        Some(root.path()),
    )
    .unwrap();
    assert!(ir.report.output.unwrap().structural_errors.is_empty());
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut body = String::new();
    zip.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut body)
        .unwrap();
    let doc = roxmltree::Document::parse(&body).unwrap();
    let mut targets = Vec::new();
    for link in doc
        .descendants()
        .filter(|n| n.has_tag_name((W, "hyperlink")))
    {
        let Some(anchor) = link.attribute((W, "anchor")) else {
            continue;
        };
        let destination = doc
            .descendants()
            .find(|n| {
                n.has_tag_name((W, "bookmarkStart")) && n.attribute((W, "name")) == Some(anchor)
            })
            .unwrap();
        let text: String = destination
            .parent()
            .unwrap()
            .descendants()
            .filter(|n| n.has_tag_name((W, "t")))
            .filter_map(|n| n.text())
            .collect();
        targets.push(text);
    }
    assert_eq!(targets.len(), 3);
    assert!(targets[0].contains("Knuth") && targets[1].contains("Adams"));
    assert_eq!(targets[0], targets[2]);
}

#[test]
fn native_table_rows_preserve_cell_order_and_merged_coordinates() {
    let x = export(
        r#"
#table(columns: 3,table.header([Left],[Middle],[Right]),
table.cell(rowspan: 2)[A],table.cell(colspan: 2)[B],[C],[D])
"#,
    );
    let doc = roxmltree::Document::parse(&x.body).unwrap();
    let mut rows = Vec::new();
    for row in doc.descendants().filter(|n| n.has_tag_name((W, "tr"))) {
        let mut values = Vec::new();
        for cell in row.children().filter(|n| n.has_tag_name((W, "tc"))) {
            let text: String = cell
                .descendants()
                .filter(|n| n.has_tag_name((W, "t")))
                .filter_map(|n| n.text())
                .collect();
            let prop = |name| {
                cell.descendants()
                    .find(|n| n.has_tag_name((W, name)))
                    .map(|n| n.attribute((W, "val")).unwrap_or("continue"))
            };
            values.push((text, prop("gridSpan").unwrap_or("1"), prop("vMerge")));
        }
        rows.push(values);
    }
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0].iter().map(|v| v.0.as_str()).collect::<Vec<_>>(),
        ["Left", "Middle", "Right"]
    );
    assert_eq!(
        rows[1],
        vec![("A".into(), "1", Some("restart")), ("B".into(), "2", None)]
    );
    assert_eq!(
        rows[2],
        vec![
            ("".into(), "1", Some("continue")),
            ("C".into(), "1", None),
            ("D".into(), "1", None)
        ]
    );
}

#[test]
fn mixed_runs_keep_native_scripts_math_and_tracking_while_wrapping() {
    let doc = export(
        r#"
#set page(width: 295pt, margin: 20pt)
#set text(font: "Times New Roman", size: 12pt, tracking: 0.18pt)
#set par(justify: true)
A measurement#super[12] includes x#sub[0] and $y + 1$ in the same sentence.
The rest of the paragraph can still stretch or shrink its spaces to keep
the original line breaks when people open the document for editing.
"#,
    );
    assert!(doc.settings.contains(r#"<w:characterSpacingControl w:val="doNotCompress"/>"#));
    assert!(doc.body.contains(r#"<w:vertAlign w:val="superscript"/>"#));
    assert!(doc.body.contains(r#"<w:vertAlign w:val="subscript"/>"#));
    assert_eq!(doc.body.matches("<m:oMath>").count(), 1);
    assert!(!doc.body.contains("<w:br"));
    assert!(doc.body.contains(r#"<w:spacing w:val="4"/>"#));
    assert!(doc.body.contains(r#"<w:spacing w:val="-"#));
}
