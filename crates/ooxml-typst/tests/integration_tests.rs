use ooxml_typst::{
    DslWriteOptions, XmlWriteOptions, dsl_to_xml, dsl_to_xml_with_options, parse_dsl,
    parse_openxml, write_dsl, write_openxml, xml_to_dsl, xml_to_dsl_with_options,
};

/// Verify `DSL -> XML -> DSL -> XML` produces byte-identical OpenXML AND identical ASTs.
fn assert_dsl_roundtrip(dsl: &str) -> (String, String) {
    let ast1 = parse_dsl(dsl).expect("initial DSL parse failed");
    let xml1 = write_openxml(&ast1, &XmlWriteOptions::default());

    let ast2 = parse_openxml(&xml1).expect("XML parse failed");
    assert_eq!(
        ast1, ast2,
        "AST mismatch after DSL -> XML -> AST\nXML:\n{}",
        xml1
    );

    let dsl2 = write_dsl(&ast2, &DslWriteOptions::default());
    let ast3 = parse_dsl(&dsl2)
        .unwrap_or_else(|e| panic!("re-generated DSL parse failed: {}\nDSL:\n{}", e, dsl2));
    assert_eq!(
        ast2, ast3,
        "AST mismatch after XML -> DSL -> AST\nDSL:\n{}",
        dsl2
    );

    let xml2 = write_openxml(&ast3, &XmlWriteOptions::default());
    assert_eq!(xml1, xml2, "XML mismatch after DSL -> XML -> DSL -> XML");

    // Also test strict canonical no-sugar DSL mode
    let no_sugar = DslWriteOptions {
        use_sugar: false,
        use_named_colors: false,
        ..Default::default()
    };
    let dsl_strict = write_dsl(&ast2, &no_sugar);
    let ast_strict = parse_dsl(&dsl_strict)
        .unwrap_or_else(|e| panic!("strict DSL parse failed: {}\nDSL:\n{}", e, dsl_strict));
    assert_eq!(
        ast2, ast_strict,
        "AST mismatch in strict (no-sugar) mode\nDSL:\n{}",
        dsl_strict
    );

    (xml1, dsl2)
}

/// Verify `XML -> DSL -> XML` preserves AST losslessly and stabilizes on second cycle.
fn assert_xml_roundtrip(xml: &str) -> (String, String) {
    let ast1 = parse_openxml(xml).expect("initial XML parse failed");
    let dsl1 = write_dsl(&ast1, &DslWriteOptions::default());
    let ast2 = parse_dsl(&dsl1)
        .unwrap_or_else(|e| panic!("generated DSL parse failed: {}\nDSL:\n{}", e, dsl1));
    assert_eq!(
        ast1, ast2,
        "AST mismatch after XML -> DSL -> AST\nGenerated DSL:\n{}",
        dsl1
    );

    let xml2 = write_openxml(&ast2, &XmlWriteOptions::default());
    let ast3 = parse_openxml(&xml2).expect("re-emitted XML parse failed");
    assert_eq!(ast2, ast3, "AST mismatch after re-emitting XML");

    let dsl2 = write_dsl(&ast3, &DslWriteOptions::default());
    assert_eq!(dsl1, dsl2, "DSL output did not stabilize after one cycle");

    (dsl1, xml2)
}

#[test]
fn test_user_prompt_examples_exact_equivalence() {
    let dsl_explicit = r#"
#p(align: "center")[
  #r(bold: true, color: "FF0000", size: 24pt)[你好，世界]
  ，这是普通文字。
]
"#;

    let dsl_sugar = r#"
#p(align: "center")[
  *#text(color: red, size: 24pt)[你好，世界]*，这是普通文字。
]
"#;

    let xml_expected = r#"<w:p>
  <w:pPr>
    <w:jc w:val="center"/>
  </w:pPr>
  <w:r>
    <w:rPr>
      <w:b/>
      <w:color w:val="FF0000"/>
      <w:sz w:val="48"/>
    </w:rPr>
    <w:t>你好，世界</w:t>
  </w:r>
  <w:r>
    <w:t>，这是普通文字。</w:t>
  </w:r>
</w:p>"#;

    let xml1 = dsl_to_xml(dsl_explicit).unwrap();
    let xml2 = dsl_to_xml(dsl_sugar).unwrap();

    assert_eq!(xml1, xml_expected);
    assert_eq!(xml2, xml_expected);

    assert_dsl_roundtrip(dsl_explicit);
    assert_dsl_roundtrip(dsl_sugar);
    assert_xml_roundtrip(xml_expected);
}

#[test]
fn test_all_paragraph_properties_roundtrip() {
    let dsl = r#"
#doc[
  #h(1, align: center, before: 12pt, after: 6pt, keep_next: true, keep_lines: true, outline: 0)[标题一]

  #p(
    style: "BodyText",
    align: both,
    before: 6pt,
    after: 12pt,
    line: 1.5x,
    before_auto: false,
    after_auto: true,
    left: 24pt,
    right: 12pt,
    first_line: 21pt,
    list: (id: 2, level: 1),
    page_break_before: true,
    bidi: false,
    bg: "F5F5F5",
    borders: (
      top: (style: single, size: 1pt, space: 4, color: "CCCCCC"),
      bottom: (style: double, size: 1.5pt, color: navy),
    ),
    tabs: ((pos: 72pt, val: left), (pos: 432pt, val: right, leader: dot)),
    rpr: (size: 10.5pt, font: "宋体"),
    attrs: ("w14:paraId": "1A2B3C4D"),
  )[段落正文内容]

  #p(line: 24pt)[固定行距 24pt]
  #p(line: 18pt, line_rule: atLeast, hanging: 18pt)[最小行距与悬挂缩进]
]
"#;

    let (xml, _dsl) = assert_dsl_roundtrip(dsl);
    assert!(xml.contains(r#"<w:pStyle w:val="Heading1"/>"#));
    assert!(xml.contains(r#"<w:jc w:val="both"/>"#));
    assert!(
        xml.contains(r#"<w:spacing w:before="120" w:after="240" w:line="360" w:lineRule="auto""#)
    );
    assert!(xml.contains(r#"<w:spacing w:line="480" w:lineRule="exact"/>"#));
    assert!(xml.contains(r#"<w:spacing w:line="360" w:lineRule="atLeast"/>"#));
    assert!(xml.contains(r#"<w:ind w:hanging="360"/>"#));
    assert!(xml.contains(r#"w14:paraId="1A2B3C4D""#));
}

#[test]
fn test_all_run_properties_and_units_roundtrip() {
    let dsl = r##"
#p[
  #r(
    style: "Strong",
    font: (ascii: "Calibri", h_ansi: "Calibri", east_asia: "微软雅黑", cs: "Arial", hint: "eastAsia"),
    bold: true,
    bold_cs: false,
    italic: false,
    italic_cs: true,
    underline: (style: wave, color: red),
    strike: true,
    dstrike: false,
    caps: true,
    small_caps: false,
    vanish: false,
    color: rgb(18, 52, 86),
    size: 10.5pt,
    size_cs: 11pt,
    highlight: yellow,
    bg: (val: pct15, color: gray, fill: white),
    vert: superscript,
    spacing: 1.5pt,
    lang: (val: "en-US", east_asia: "zh-CN", bidi: "ar-SA"),
  )[全属性测试]
  #r(font: "Consolas", underline: true, vert: subscript, color: "#0f0")[H2O]
]
"##;

    let (xml, _) = assert_dsl_roundtrip(dsl);
    assert!(xml.contains(r#"<w:b/>"#));
    assert!(xml.contains(r#"<w:bCs w:val="0"/>"#));
    assert!(xml.contains(r#"<w:i w:val="0"/>"#));
    assert!(xml.contains(r#"<w:color w:val="123456"/>"#));
    assert!(xml.contains(r#"<w:sz w:val="21"/>"#));
    assert!(xml.contains(r#"<w:szCs w:val="22"/>"#));
    assert!(xml.contains(r#"<w:u w:val="wave" w:color="FF0000"/>"#));
    assert!(xml.contains(r#"<w:color w:val="00FF00"/>"#));
}

#[test]
fn test_inline_sugar_and_safety_cases() {
    let dsl = r#"
#p[Hello *world*, _italic text_, *_both_*, ~~deleted~~, `let x = 1;`, snake_case_var, 1~3月, 2 * 3, https://example.com/a/b, escaped \*not bold\* \#tag \[ok\] \\slash!]
"#;

    let (xml, dsl_back) = assert_dsl_roundtrip(dsl);
    assert!(xml.contains("<w:t>world</w:t>"));
    assert!(xml.contains("<w:t>italic text</w:t>"));
    assert!(xml.contains("<w:t>both</w:t>"));
    assert!(xml.contains("<w:t>deleted</w:t>"));
    assert!(xml.contains("<w:t>let x = 1;</w:t>"));
    // Safety: snake_case_var, 1~3月, 2 * 3, https://example.com preserved verbatim
    assert!(xml.contains("snake_case_var"));
    assert!(xml.contains("1~3月"));
    assert!(xml.contains("2 * 3"));
    assert!(xml.contains("https://example.com/a/b"));
    assert!(xml.contains("*not bold* #tag [ok] \\slash!"));

    // Verify snake_case and URL stay readable in regenerated DSL
    assert!(dsl_back.contains("snake_case_var"));
    assert!(dsl_back.contains("https://example.com/a/b"));
}

#[test]
fn test_whitespace_and_run_boundary_preservation() {
    let xml = r#"<w:p>
  <w:r>
    <w:t xml:space="preserve">  leading</w:t>
  </w:r>
  <w:r>
    <w:t xml:space="preserve"> and  trailing  </w:t>
  </w:r>
  <w:r>
    <w:t xml:space="preserve"> </w:t>
  </w:r>
  <w:r>
    <w:t/>
  </w:r>
  <w:r>
    <w:t xml:space="preserve">a // b /* c */
line2	tab</w:t>
  </w:r>
  <w:r>
    <w:t>foo</w:t>
  </w:r>
  <w:r>
    <w:rPr>
      <w:i/>
    </w:rPr>
    <w:t>bar</w:t>
  </w:r>
  <w:r>
    <w:t>baz</w:t>
  </w:r>
</w:p>"#;

    let (_dsl, xml2) = assert_xml_roundtrip(xml);
    assert!(xml2.contains(r#"<w:t xml:space="preserve">  leading</w:t>"#));
    assert!(xml2.contains(r#"<w:t xml:space="preserve"> and  trailing  </w:t>"#));
    assert!(xml2.contains(r#"<w:t xml:space="preserve"> </w:t>"#));
    assert!(xml2.contains("a // b /* c */\nline2\ttab"));
}

#[test]
fn test_special_inlines_links_fields_bookmarks_images() {
    let dsl = r#"
#doc[
  #bookmark_start(id: "0", name: "sec_intro")
  #p[
    Line 1#br()Line 2#tab()After tab#cr()CR#nbhyphen()NB#shy()SHY
    #sym(font: "Wingdings", char: "F0FC")
    #link(id: "rId1", tooltip: "Homepage", history: true)[#r(color: blue, underline: true)[OpenXML]]
    #link(anchor: "sec_intro")[Jump]
    Page #fld("PAGE")[1] of #r[#fld_char(type: begin, dirty: true)#instr(" NUMPAGES ")#fld_char(type: separate)10#fld_char(type: end)]
    #footnote("1")#endnote("2")
    #img(id: "rId4", width: 100pt, height: 5cm, doc_id: 7, name: "Chart", desc: "Revenue Chart")
  ]
  #bookmark_end("0")
  #pagebreak()
]
"#;

    let (xml, _) = assert_dsl_roundtrip(dsl);
    assert!(xml.contains("xmlns:wp="));
    assert!(xml.contains("xmlns:a="));
    assert!(xml.contains("xmlns:pic="));
    assert!(xml.contains(r#"<a:blip r:embed="rId4"/>"#));
    assert!(xml.contains(r#"cx="1270000" cy="1800000""#));
    assert!(xml.contains(r#"<w:hyperlink r:id="rId1" w:tooltip="Homepage" w:history="1">"#));
    assert!(xml.contains(r#"<w:fldSimple w:instr="PAGE">"#));
    assert!(xml.contains(r#"<w:br w:type="page"/>"#));
}

#[test]
fn test_complex_tables_merged_cells_and_nested_tables() {
    let dsl = r#"
#tbl(
  style: "TableGrid",
  width: 100%,
  align: center,
  indent: 12pt,
  layout: fixed,
  cols: (120pt, 180pt, 180pt),
  borders: (all: (style: single, size: 0.5pt, color: "D9D9D9")),
  bg: "FFFFFF",
  padding: (top: 4pt, bottom: 4pt, left: 6pt, right: 6pt),
)[
  #row(header: true, cant_split: true, height: 24pt, height_rule: atLeast)[
    #cell(width: 25%, bg: "E8EEF5", valign: center, no_wrap: true)[#p(align: center)[*项目*]]
    #cell(width: 75%, colspan: 2, bg: "E8EEF5", valign: center)[#p(align: center)[*详情*]]
  ]
  #row[
    #cell(vmerge: restart, valign: center)[分组 A]
    #cell[第一行]
    #cell(borders: (bottom: none, tl2br: (style: single, size: 0.5pt, color: gray)))[
      #p[多段落单元格 - 1]
      #tbl(width: auto, cols: (60pt, 60pt))[
        #row[
          #cell[内嵌 1]
          #cell[   ]
        ]
      ]
    ]
  ]
  #row[
    #cell(vmerge: continue)[#p[]]
    #cell(text_dir: tbRl)[第二行]
    #cell[]
  ]
]
"#;

    let (xml, _) = assert_dsl_roundtrip(dsl);
    assert!(xml.contains(r#"<w:tblW w:w="5000" w:type="pct"/>"#));
    assert!(xml.contains(r#"<w:gridSpan w:val="2"/>"#));
    assert!(xml.contains(r#"<w:vMerge w:val="restart"/>"#));
    assert!(xml.contains(r#"<w:vMerge/>"#));
    assert!(xml.contains(r#"<w:tblHeader/>"#));
    assert!(xml.contains(r#"<w:cantSplit/>"#));
    assert!(xml.contains(r#"<w:t xml:space="preserve">   </w:t>"#));
}

#[test]
fn test_section_and_mid_document_section_break() {
    let dsl = r#"
#doc[
  #p(sect: (
    type: nextPage,
    width: 210mm,
    height: 297mm,
    margins: (top: 1in, bottom: 1in, left: 1.25in, right: 1.25in, header: 0.5in, footer: 0.5in, gutter: 0pt),
  ))[Section 1]
  #p[Section 2 landscape]
  #sect(
    width: 297mm,
    height: 210mm,
    orient: landscape,
    cols: (num: 2, space: 36pt, sep: true),
    title_page: true,
    headers: ((type: default, id: "rId10"), (type: first, id: "rId11")),
    footers: ((type: default, id: "rId12"),),
  )
]
"#;

    let (xml, _) = assert_dsl_roundtrip(dsl);
    assert!(xml.contains(r#"<w:pgSz w:w="11906" w:h="16838"/>"#));
    assert!(xml.contains(r#"<w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/>"#));
    assert!(xml.contains(r#"<w:cols w:num="2" w:space="720" w:sep="1"/>"#));
    assert!(xml.contains(r#"<w:headerReference w:type="default" r:id="rId10"/>"#));
    assert!(xml.contains(r#"<w:titlePg/>"#));
}

#[test]
fn test_lossless_raw_xml_escape_hatch_on_real_world_ooxml() {
    let real_world_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="w14">
  <w:body>
    <w:sdt>
      <w:sdtPr><w:alias w:val="Cover"/></w:sdtPr>
      <w:sdtContent><w:p><w:r><w:t>Structured Doc Tag</w:t></w:r></w:p></w:sdtContent>
    </w:sdt>
    <w:p w14:paraId="00000001">
      <w:pPr>
        <w:widowControl/>
        <w:jc w:val="left"/>
      </w:pPr>
      <w:proofErr w:type="spellStart"/>
      <w:r>
        <w:rPr>
          <w:color w:val="4472C4" w:themeColor="accent1"/>
          <w:b/>
        </w:rPr>
        <w:t>Hello</w:t>
      </w:r>
      <w:proofErr w:type="spellEnd"/>
      <w:ins w:id="1" w:author="Alice" w:date="2026-12-01T00:00:00Z">
        <w:r><w:t> inserted</w:t></w:r>
      </w:ins>
    </w:p>
  </w:body>
</w:document>"#;

    let (dsl, xml_out) = assert_xml_roundtrip(real_world_xml);
    // Custom namespaces and mc:Ignorable preserved
    assert!(dsl.contains("w14"));
    assert!(dsl.contains("mc:Ignorable"));
    // Unknown elements preserved via #xml(...) / raw:
    assert!(dsl.contains("#xml("));
    assert!(xml_out.contains("<w:sdt>"));
    assert!(xml_out.contains(r#"<w:widowControl/>"#));
    assert!(xml_out.contains(r#"<w:proofErr w:type="spellStart"/>"#));
    assert!(xml_out.contains(r#"w:themeColor="accent1""#));
    assert!(xml_out.contains(r#"<w:ins w:id="1""#));
}

#[test]
fn test_compact_xml_output_option() {
    let dsl = r#"#p(align: center)[*Hello* world]"#;
    let compact = dsl_to_xml_with_options(
        dsl,
        &XmlWriteOptions {
            pretty: false,
            indent: 0,
            xml_declaration: false,
        },
    )
    .unwrap();
    assert!(!compact.contains('\n'));
    assert_eq!(
        compact,
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>Hello</w:t></w:r><w:r><w:t xml:space="preserve"> world</w:t></w:r></w:p>"#
    );
    let back = xml_to_dsl(&compact).unwrap();
    assert_eq!(back, "#p(align: center)[*Hello* world]");
}

#[test]
fn test_example_files_roundtrip() {
    let hello = include_str!("../examples/hello.otml");
    assert_dsl_roundtrip(hello);

    let report = include_str!("../examples/report.otml");
    assert_dsl_roundtrip(report);

    let sample_xml = include_str!("../examples/sample.xml");
    let (dsl, _) = assert_xml_roundtrip(sample_xml);
    // Verify massive size reduction on sample.xml
    assert!(
        dsl.len() < sample_xml.len() / 2,
        "expected DSL ({} bytes) to be <50% of XML ({} bytes)",
        dsl.len(),
        sample_xml.len()
    );
}

#[test]
fn test_xml_entities_and_cdata() {
    let xml = r#"<w:p>
  <w:r>
    <w:t>5 &lt; 10 &amp; &quot;hi&quot; &apos;ok&apos; &#x1F680;</w:t>
  </w:r>
  <w:r>
    <w:t><![CDATA[raw <tag> & stuff]]></w:t>
  </w:r>
</w:p>"#;
    let (dsl, xml2) = assert_xml_roundtrip(xml);
    assert!(dsl.contains("5 < 10 & \"hi\" 'ok' 🚀"));
    assert!(dsl.contains("raw <tag> & stuff"));
    assert!(xml2.contains("5 &lt; 10 &amp;"));
    assert!(xml2.contains("raw &lt;tag&gt; &amp; stuff"));
}

#[test]
fn test_error_diagnostics_report_line_and_col() {
    let bad_dsl = "#p(align: center)[\n  #r(unknown_prop: 123)[hi]\n]";
    let err = parse_dsl(bad_dsl).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("line 2"), "expected line 2 in error:\n{}", msg);
    assert!(
        msg.contains("unknown_prop"),
        "expected param name in error:\n{}",
        msg
    );

    let bad_xml = "<w:p>\n  <w:r><w:t>oops</w:r>\n</w:p>";
    let xml_err = parse_openxml(bad_xml).unwrap_err();
    let xmsg = xml_err.to_string();
    assert!(xmsg.contains("line 2"), "got:\n{}", xmsg);
    assert!(xmsg.contains("</w:t>"), "got:\n{}", xmsg);
}

#[test]
fn test_hex_colors_option() {
    let xml = r#"<w:p><w:r><w:rPr><w:color w:val="FF0000"/></w:rPr><w:t>Hi</w:t></w:r></w:p>"#;
    let dsl_named = xml_to_dsl(xml).unwrap();
    assert!(dsl_named.contains("color: red"));

    let dsl_hex = xml_to_dsl_with_options(
        xml,
        &DslWriteOptions {
            use_named_colors: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(dsl_hex.contains(r#"color: "FF0000""#));
}

#[test]
fn test_ast_serde_json_roundtrip() {
    let report = include_str!("../examples/report.otml");
    let ast = parse_dsl(report).unwrap();
    let json = serde_json::to_string_pretty(&ast).unwrap();
    let ast_back: ooxml_typst::AstRoot = serde_json::from_str(&json).unwrap();
    assert_eq!(ast, ast_back);
}

#[test]
fn test_typst_preview_file_parses_and_roundtrips() {
    let preview_inline = include_str!("../examples/preview_inline.typ");
    let (xml, dsl_back) = assert_dsl_roundtrip(preview_inline);
    assert!(xml.contains(r#"<w:gridSpan w:val="2"/>"#));
    assert!(xml.contains(r#"<w:vMerge w:val="restart"/>"#));
    assert!(xml.contains(r#"<w:vMerge/>"#));
    // Re-emitted DSL uses native Typst syntax (`"continue"`, `pt` lengths, float line spacing)
    assert!(dsl_back.contains(r#"vmerge: "continue""#));
    assert!(!dsl_back.contains("dxa"));
}
