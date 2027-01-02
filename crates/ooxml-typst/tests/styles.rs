use ooxml_typst::styles::{Selection, inspect_docx};
use std::io::{Cursor, Write};
use zip::{ZipWriter, write::SimpleFileOptions};

fn package(parts: &[(&str, &str)]) -> Cursor<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, xml) in parts {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap()
}

#[test]
fn read_related_styles_trace_pagination_and_ignore_non_word_runs() {
    let doc = r#"<x:document xmlns:x="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
                 xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
      <x:body>
        <x:p><x:r><x:t>Title</x:t></x:r></x:p>
        <x:tbl><x:tr><x:tc><x:p>
          <x:pPr><x:pStyle x:val="Heading1"/><x:keepNext x:val="0"/></x:pPr>
          <x:r><x:t>A &amp; B</x:t></x:r>
          <a:p><a:r><a:t>not part of the paragraph</a:t></a:r></a:p>
          <x:hyperlink><x:r><x:t>表格</x:t></x:r></x:hyperlink>
        </x:p></x:tc></x:tr></x:tbl>
      </x:body></x:document>"#;
    let rels = r#"<Relationships>
       <Relationship Type="http://example/relationships/styles" Target="../format/styles.xml"/>
       <Relationship Type="http://example/relationships/styles" TargetMode="External" Target="https://example.invalid"/>
    </Relationships>"#;
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:style w:styleId="Heading1" w:type="paragraph"><w:basedOn w:val="Base"/></w:style>
      <w:style w:styleId="Base" w:type="paragraph"><w:pPr><w:keepNext/></w:pPr></w:style>
    </w:styles>"#;
    let docx = package(&[
        ("word/document.xml", doc),
        ("word/_rels/document.xml.rels", rels),
        ("format/styles.xml", styles),
    ]);
    let select = Selection {
        table: Some(1),
        style: Some("Heading1"),
        ..Default::default()
    };
    let report = inspect_docx(docx, "document", select).unwrap();
    let paragraphs = report["paragraphs"].as_array().unwrap();
    assert_eq!(paragraphs.len(), 1);
    let p = &paragraphs[0];
    assert_eq!(p["index"], 2);
    assert_eq!(p["text"], "A & B表格");
    assert_eq!(p["runs"].as_array().unwrap().len(), 2);
    let keep = &p["properties"]["keepNext"];
    assert_eq!(keep["value"], "false");
    assert_eq!(keep["source"], "direct pPr");
    assert_eq!(keep["overrides"][0]["source"], "paragraph style Base");
    assert_eq!(p["table"]["properties"]["cantSplit"]["value"], "false");
}

#[test]
fn headers_and_footers_have_independent_indices_and_cycles_are_bounded() {
    let header = r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:p><w:r><w:t>Header</w:t></w:r></w:p></w:hdr>"#;
    let footer = header.replace("hdr", "ftr").replace("Header", "Footer");
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:style w:styleId="A" w:type="paragraph" w:default="1"><w:basedOn w:val="B"/></w:style>
      <w:style w:styleId="B" w:type="paragraph"><w:basedOn w:val="A"/></w:style>
    </w:styles>"#;
    let docx = package(&[
        ("word/header1.xml", header),
        ("word/footer3.xml", &footer),
        ("word/styles.xml", styles),
    ]);
    let report = inspect_docx(docx, "all-hf", Selection::default()).unwrap();
    assert_eq!(report["paragraphs"][0]["text"], "Footer");
    assert_eq!(report["paragraphs"][1]["index"], 1);
    assert_eq!(report["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(
        report["warnings"][0],
        "Cyclic paragraph basedOn chain A -> B -> A"
    );
}
