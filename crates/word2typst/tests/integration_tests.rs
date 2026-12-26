use std::io::{Cursor, Write};

use word2typst::{ConvertOptions, convert_docx_bytes};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default();
        for (name, data) in entries {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

#[test]
fn end_to_end_rich_docx_extraction() {
    let core_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties"
                       xmlns:dc="http://purl.org/dc/elements/1.1/">
      <dc:title>Q3 Technical Report</dc:title>
      <dc:creator>Alice</dc:creator>
    </cp:coreProperties>"#;

    let theme_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
      <a:themeElements>
        <a:clrScheme name="Office">
          <a:dk1><a:srgbClr val="111111"/></a:dk1>
          <a:accent1><a:srgbClr val="2B579A"/></a:accent1>
        </a:clrScheme>
        <a:fontScheme name="Office">
          <a:majorFont>
            <a:latin typeface="Calibri Light"/>
            <a:font script="Hans" typeface="SimHei"/>
          </a:majorFont>
          <a:minorFont>
            <a:latin typeface="Times New Roman"/>
            <a:font script="Hans" typeface="SimSun"/>
          </a:minorFont>
        </a:fontScheme>
      </a:themeElements>
    </a:theme>"#;

    let styles_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:docDefaults>
        <w:rPrDefault>
          <w:rPr>
            <w:rFonts w:asciiTheme="minorHAnsi" w:eastAsiaTheme="minorEastAsia"/>
            <w:sz w:val="21"/>
          </w:rPr>
        </w:rPrDefault>
        <w:pPrDefault>
          <w:pPr>
            <w:spacing w:line="300" w:lineRule="auto"/>
          </w:pPr>
        </w:pPrDefault>
      </w:docDefaults>
      <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
        <w:name w:val="Normal"/>
        <w:pPr>
          <w:jc w:val="both"/>
          <w:ind w:firstLineChars="200"/>
        </w:pPr>
      </w:style>
      <w:style w:type="paragraph" w:styleId="Heading1">
        <w:name w:val="heading 1"/>
        <w:basedOn w:val="Normal"/>
        <w:pPr>
          <w:outlineLvl w:val="0"/>
          <w:spacing w:before="240" w:after="120"/>
        </w:pPr>
        <w:rPr>
          <w:rFonts w:eastAsiaTheme="majorEastAsia"/>
          <w:b/>
          <w:sz w:val="32"/>
          <w:color w:themeColor="accent1"/>
        </w:rPr>
      </w:style>
    </w:styles>"#;

    let numbering_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:abstractNum w:abstractNumId="1">
        <w:lvl w:ilvl="0">
          <w:start w:val="1"/>
          <w:numFmt w:val="decimal"/>
          <w:lvlText w:val="%1."/>
        </w:lvl>
      </w:abstractNum>
      <w:num w:numId="1">
        <w:abstractNumId w:val="1"/>
      </w:num>
    </w:numbering>"#;

    let footnotes_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:footnote w:id="1">
        <w:p><w:r><w:t>Source: Internal benchmark 2026.</w:t></w:r></w:p>
      </w:footnote>
    </w:footnotes>"#;

    let comments_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:comment w:id="0" w:author="Bob" w:date="2026-11-20T10:00:00Z">
        <w:p><w:r><w:t>Please verify the Q3 revenue chart.</w:t></w:r></w:p>
      </w:comment>
    </w:comments>"#;

    let chart_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
                  xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
      <c:chart>
        <c:title><c:tx><c:rich><a:p><a:r><a:t>Revenue Growth</a:t></a:r></a:p></c:rich></c:tx></c:title>
        <c:plotArea>
          <c:barChart>
            <c:ser>
              <c:tx><c:strRef><c:strCache><c:pt idx="0"><c:v>2026</c:v></c:pt></c:strCache></c:strRef></c:tx>
              <c:cat><c:strRef><c:strCache>
                <c:pt idx="0"><c:v>Q1</c:v></c:pt>
                <c:pt idx="1"><c:v>Q2</c:v></c:pt>
              </c:strCache></c:strRef></c:cat>
              <c:val><c:numRef><c:numCache>
                <c:pt idx="0"><c:v>120</c:v></c:pt>
                <c:pt idx="1"><c:v>185</c:v></c:pt>
              </c:numCache></c:numRef></c:val>
            </c:ser>
          </c:barChart>
        </c:plotArea>
      </c:chart>
    </c:chartSpace>"#;

    let smartart_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <dgm:dataModel xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram"
                   xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
      <dgm:ptLst>
        <dgm:pt modelId="1"><dgm:t><a:p><a:r><a:t>Plan</a:t></a:r></a:p></dgm:t></dgm:pt>
        <dgm:pt modelId="2"><dgm:t><a:p><a:r><a:t>Build</a:t></a:r></a:p></dgm:t></dgm:pt>
        <dgm:pt modelId="3"><dgm:t><a:p><a:r><a:t>Ship</a:t></a:r></a:p></dgm:t></dgm:pt>
      </dgm:ptLst>
    </dgm:dataModel>"#;

    let rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
      <Relationship Id="rIdLink" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://typst.app" TargetMode="External"/>
      <Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>
      <Relationship Id="rIdEmf" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/vector.emf"/>
      <Relationship Id="rIdChart" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="charts/chart1.xml"/>
      <Relationship Id="rIdDgm" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData" Target="diagrams/data1.xml"/>
    </Relationships>"#;

    let document_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"
                xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
                xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
                xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
                xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram"
                xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
      <w:body>
        <w:p>
          <w:pPr><w:pStyle w:val="Heading1"/></w:pPr>
          <w:bookmarkStart w:id="0" w:name="sec_intro"/>
          <w:r><w:t>1. Overview</w:t></w:r>
        </w:p>
        <w:p>
          <w:r><w:t>Hello </w:t></w:r>
          <w:r><w:t>world! </w:t></w:r>
          <w:r><w:rPr><w:b/></w:rPr><w:t>Bold text</w:t></w:r>
          <w:r><w:t> with </w:t></w:r>
          <w:hyperlink r:id="rIdLink"><w:r><w:t>Typst</w:t></w:r></w:hyperlink>
          <w:ins w:id="1"><w:r><w:t> accepted</w:t></w:r></w:ins>
          <w:del w:id="2"><w:r><w:delText> deleted</w:delText></w:r></w:del>
          <w:r><w:footnoteReference w:id="1"/></w:r>
        </w:p>
        <w:p>
          <w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>
          <w:r><w:t>First ordered item</w:t></w:r>
        </w:p>
        <w:p>
          <m:oMathPara>
            <m:oMath>
              <m:r><m:t>E=mc</m:t></m:r>
              <m:sSup><m:e><m:r><m:t>c</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup>
            </m:oMath>
          </m:oMathPara>
        </w:p>
        <w:tbl>
          <w:tblPr>
            <w:tblBorders>
              <w:top w:val="single"/>
              <w:bottom w:val="single"/>
              <w:left w:val="none"/>
              <w:right w:val="none"/>
              <w:insideV w:val="none"/>
            </w:tblBorders>
          </w:tblPr>
          <w:tblGrid>
            <w:gridCol w:w="2000"/>
            <w:gridCol w:w="4000"/>
          </w:tblGrid>
          <w:tr>
            <w:trPr><w:tblHeader/></w:trPr>
            <w:tc><w:p><w:r><w:t>Metric</w:t></w:r></w:p></w:tc>
            <w:tc><w:p><w:r><w:t>Value</w:t></w:r></w:p></w:tc>
          </w:tr>
          <w:tr>
            <w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>Merged</w:t></w:r></w:p></w:tc>
            <w:tc><w:p><w:r><w:t>Row 1</w:t></w:r></w:p></w:tc>
          </w:tr>
          <w:tr>
            <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
            <w:tc><w:p><w:r><w:t>Row 2</w:t></w:r></w:p></w:tc>
          </w:tr>
        </w:tbl>
        <w:p>
          <w:r>
            <w:drawing>
              <wp:inline>
                <wp:extent cx="2540000" cy="1270000"/>
                <wp:docPr id="1" name="Diagram" descr="Architecture"/>
                <a:graphic><a:graphicData><a:blip r:embed="rIdImg"/></a:graphicData></a:graphic>
              </wp:inline>
            </w:drawing>
          </w:r>
        </w:p>
        <w:p>
          <w:r>
            <w:drawing>
              <wp:inline>
                <a:graphic><a:graphicData><a:blip r:embed="rIdEmf"/></a:graphicData></a:graphic>
              </wp:inline>
            </w:drawing>
          </w:r>
        </w:p>
        <w:p>
          <w:r>
            <w:drawing>
              <a:graphic><a:graphicData><c:chart r:id="rIdChart"/></a:graphicData></a:graphic>
            </w:drawing>
          </w:r>
        </w:p>
        <w:p>
          <w:r>
            <w:drawing>
              <a:graphic><a:graphicData><dgm:relIds r:dm="rIdDgm"/></a:graphicData></a:graphic>
            </w:drawing>
          </w:r>
        </w:p>
        <w:p>
          <mc:AlternateContent>
            <mc:Choice>
              <w:r><w:drawing><w:txbxContent><w:p><w:r><w:t>Sidebar Note Only Once</w:t></w:r></w:p></w:txbxContent></w:drawing></w:r>
            </mc:Choice>
            <mc:Fallback>
              <w:r><w:pict><w:txbxContent><w:p><w:r><w:t>Sidebar Note Only Once</w:t></w:r></w:p></w:txbxContent></w:pict></w:r>
            </mc:Fallback>
          </mc:AlternateContent>
        </w:p>
        <w:sectPr>
          <w:pgSz w:w="11906" w:h="16838"/>
          <w:pgMar w:top="1440" w:bottom="1440" w:left="1800" w:right="1800"/>
        </w:sectPr>
      </w:body>
    </w:document>"#;

    let bytes = build_zip(&[
        ("docProps/core.xml", core_xml.as_bytes()),
        ("word/theme/theme1.xml", theme_xml.as_bytes()),
        ("word/styles.xml", styles_xml.as_bytes()),
        ("word/numbering.xml", numbering_xml.as_bytes()),
        ("word/footnotes.xml", footnotes_xml.as_bytes()),
        ("word/comments.xml", comments_xml.as_bytes()),
        ("word/charts/chart1.xml", chart_xml.as_bytes()),
        ("word/diagrams/data1.xml", smartart_xml.as_bytes()),
        ("word/_rels/document.xml.rels", rels_xml.as_bytes()),
        ("word/document.xml", document_xml.as_bytes()),
        ("word/media/image1.png", b"\x89PNG\r\n\x1a\nFAKE"),
        ("word/media/vector.emf", b"FAKE_EMF"),
    ]);

    let bundle = convert_docx_bytes("report.docx", &bytes).expect("conversion succeeded");

    // Verify metadata & design system
    assert_eq!(bundle.document.metadata.title.as_deref(), Some("Q3 Technical Report"));
    assert_eq!(bundle.document.design_system.body_run.size_pt, Some(10.5));
    assert_eq!(
        bundle.document.design_system.body_run.font_east_asia.as_deref(),
        Some("SimSun")
    );
    assert_eq!(
        bundle.document.design_system.body_run.font_ascii.as_deref(),
        Some("Times New Roman")
    );

    // Verify Typst draft content
    assert!(bundle.draft_typ.contains("= 1. Overview <sec_intro>"));
    assert!(bundle.draft_typ.contains("Hello world! #strong[Bold text]"));
    assert!(bundle.draft_typ.contains("#link(\"https://typst.app\")[Typst]"));
    assert!(bundle.draft_typ.contains("accepted"));
    assert!(!bundle.draft_typ.contains("deleted"));
    assert!(bundle.draft_typ.contains("#footnote[Source: Internal benchmark 2026.]"));
    assert!(bundle.draft_typ.contains("+ First ordered item"));
    assert!(bundle.draft_typ.contains("table.header("));
    assert!(bundle.draft_typ.contains("table.cell(rowspan: 2)[Merged]"));
    assert!(bundle.draft_typ.contains("#image(\"assets/fig-01.png\""));
    assert!(bundle.draft_typ.contains("Unsupported image format for Typst: assets/fig-02.emf"));

    // Verify Chart, SmartArt, and deduplicated TextBox fallbacks (exactly 3 fallbacks, not 4!)
    assert_eq!(bundle.document.fallbacks.len(), 3);
    assert!(bundle.context_md.contains("Revenue Growth"));
    assert!(bundle.context_md.contains("Categories: [Q1, Q2]"));
    assert!(bundle.context_md.contains("Plan"));
    assert!(bundle.context_md.contains("Sidebar Note Only Once"));
    assert!(bundle.context_md.contains("Please verify the Q3 revenue chart."));
    assert!(bundle.context_md.contains("五号"));

    // Verify bundle persistence
    let tmp = tempfile::tempdir().unwrap();
    bundle
        .write_to_dir(tmp.path(), &ConvertOptions::default())
        .unwrap();
    assert!(tmp.path().join("draft.typ").exists());
    assert!(tmp.path().join("context.md").exists());
    assert!(tmp.path().join("style_spec.json").exists());
    assert!(tmp.path().join("assets/fig-01.png").exists());
    assert!(tmp.path().join("assets/fig-02.emf").exists());
}

#[test]
fn converts_three_line_table_callout_box_svg_blip_and_vector_drawing() {
    let rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
      <Relationship Id="rIdPng" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/fallback.png"/>
      <Relationship Id="rIdSvg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/crisp.svg"/>
    </Relationships>"#;

    let document_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
                xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
                xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
                xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main">
      <w:body>
        <!-- Academic three-line table encoded via cell tcBorders -->
        <w:tbl>
          <w:tblGrid><w:gridCol w:w="2400"/><w:gridCol w:w="2000"/></w:tblGrid>
          <w:tr>
            <w:trPr><w:tblHeader/></w:trPr>
            <w:tc>
              <w:tcPr>
                <w:tcBorders>
                  <w:top w:val="single" w:sz="12" w:color="000000"/>
                  <w:bottom w:val="single" w:sz="6" w:color="000000"/>
                  <w:left w:val="none"/><w:right w:val="none"/>
                </w:tcBorders>
                <w:vAlign w:val="center"/>
              </w:tcPr>
              <w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:t>Model</w:t></w:r></w:p>
            </w:tc>
            <w:tc>
              <w:tcPr>
                <w:tcBorders>
                  <w:top w:val="single" w:sz="12" w:color="000000"/>
                  <w:bottom w:val="single" w:sz="6" w:color="000000"/>
                  <w:left w:val="none"/><w:right w:val="none"/>
                </w:tcBorders>
                <w:vAlign w:val="center"/>
              </w:tcPr>
              <w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>Score</w:t></w:r></w:p>
            </w:tc>
          </w:tr>
          <w:tr>
            <w:tc>
              <w:tcPr>
                <w:tcBorders>
                  <w:top w:val="none"/><w:bottom w:val="single" w:sz="12" w:color="000000"/>
                  <w:left w:val="none"/><w:right w:val="none"/>
                </w:tcBorders>
                <w:vAlign w:val="center"/>
              </w:tcPr>
              <w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:t>Alpha</w:t></w:r></w:p>
            </w:tc>
            <w:tc>
              <w:tcPr>
                <w:tcBorders>
                  <w:top w:val="none"/><w:bottom w:val="single" w:sz="12" w:color="000000"/>
                  <w:left w:val="none"/><w:right w:val="none"/>
                </w:tcBorders>
                <w:vAlign w:val="center"/>
              </w:tcPr>
              <w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>99.1</w:t></w:r></w:p>
            </w:tc>
          </w:tr>
        </w:tbl>

        <!-- 1x1 Callout box table -->
        <w:tbl>
          <w:tblGrid><w:gridCol w:w="8000"/></w:tblGrid>
          <w:tr>
            <w:tc>
              <w:tcPr>
                <w:shd w:fill="EEF6FF"/>
                <w:tcBorders>
                  <w:left w:val="single" w:sz="24" w:color="1565C0"/>
                  <w:top w:val="none"/><w:bottom w:val="none"/><w:right w:val="none"/>
                </w:tcBorders>
              </w:tcPr>
              <w:p><w:r><w:t>Important callout message.</w:t></w:r></w:p>
            </w:tc>
          </w:tr>
        </w:tbl>

        <!-- DrawingML vector shape -> assets/draw-01.svg -->
        <w:p>
          <w:r>
            <w:drawing>
              <wp:inline>
                <wp:extent cx="1905000" cy="635000"/>
                <a:graphic>
                  <a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">
                    <wps:wsp>
                      <wps:spPr>
                        <a:xfrm><a:off x="0" y="0"/><a:ext cx="1905000" cy="635000"/></a:xfrm>
                        <a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom>
                        <a:solidFill><a:srgbClr val="E8F5E9"/></a:solidFill>
                        <a:ln w="12700"><a:solidFill><a:srgbClr val="2E7D32"/></a:solidFill></a:ln>
                      </wps:spPr>
                      <wps:txbx>
                        <w:txbxContent><w:p><w:r><w:t>Flow Step</w:t></w:r></w:p></w:txbxContent>
                      </wps:txbx>
                    </wps:wsp>
                  </a:graphicData>
                </a:graphic>
              </wp:inline>
            </w:drawing>
          </w:r>
        </w:p>

        <!-- Picture with svgBlip should prefer crisp.svg over fallback.png -->
        <w:p>
          <w:r>
            <w:drawing>
              <wp:inline>
                <wp:extent cx="1270000" cy="1270000"/>
                <a:graphic>
                  <a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">
                    <a:blip r:embed="rIdPng">
                      <a:extLst><a:ext><asvg:svgBlip r:embed="rIdSvg"/></a:ext></a:extLst>
                    </a:blip>
                  </a:graphicData>
                </a:graphic>
              </wp:inline>
            </w:drawing>
          </w:r>
        </w:p>

        <w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr>
      </w:body>
    </w:document>"#;

    let bytes = build_zip(&[
        ("word/_rels/document.xml.rels", rels_xml.as_bytes()),
        ("word/document.xml", document_xml.as_bytes()),
        ("word/media/fallback.png", b"\x89PNG\r\n\x1a\nFAKE"),
        ("word/media/crisp.svg", b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
    ]);

    let bundle = convert_docx_bytes("rich_tables_and_vectors.docx", &bytes).unwrap();

    // 1. Academic three-line table checks
    assert!(bundle.draft_typ.contains("table.hline(stroke: 1.5pt)"));
    assert!(bundle.draft_typ.contains("table.hline(stroke: 0.8pt)"));
    assert!(bundle.draft_typ.contains("align: (left + horizon, right + horizon)"));

    // 2. 1x1 callout box emitted as idiomatic #block
    assert!(bundle.draft_typ.contains("// Word 1x1 container table (callout_box)"));
    assert!(bundle.draft_typ.contains("#block("));
    assert!(bundle.draft_typ.contains("fill: rgb(\"#EEF6FF\")"));
    assert!(bundle.draft_typ.contains("left: 3pt + rgb(\"#1565C0\")"));

    // 3. DrawingML vector shape converted to assets/draw-01.svg with label hint
    assert!(bundle.draft_typ.contains("#image(\"assets/draw-01.svg\""));
    assert!(bundle.draft_typ.contains("Flow Step"));
    let svg_asset = bundle
        .document
        .assets
        .iter()
        .find(|a| a.rel_path == "assets/draw-01.svg")
        .expect("generated SVG asset missing");
    assert!(svg_asset.is_generated_svg);
    assert!(String::from_utf8_lossy(&svg_asset.bytes).contains("#E8F5E9"));

    // 4. svgBlip preferred over fallback.png
    assert!(bundle.draft_typ.contains(".svg\""));
    assert!(!bundle.document.assets.iter().any(|a| a.ext == "png"));
}

#[test]
fn maps_blank_lines_and_outlier_spacing_to_typst_v() {
    let document_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:body>
        <w:p><w:r><w:t>Question 1: Explain B-Trees.</w:t></w:r></w:p>
        <w:p/>
        <w:p/>
        <w:p/>
        <w:p>
          <w:pPr><w:spacing w:before="480" w:after="360"/></w:pPr>
          <w:r><w:t>Signature Block</w:t></w:r>
        </w:p>
        <!-- Trailing empty paragraphs should be stripped -->
        <w:p/>
        <w:p/>
        <w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr>
      </w:body>
    </w:document>"#;

    let bytes = build_zip(&[("word/document.xml", document_xml.as_bytes())]);
    let bundle = convert_docx_bytes("spacing.docx", &bytes).unwrap();

    // 3 consecutive blank lines coalesced into a single `#v(...pt) // 3 blank lines`
    assert!(bundle.draft_typ.contains("// 3 blank lines"));
    assert!(bundle.draft_typ.contains("#v(37.8pt) // 3 blank lines"));
    // Outlier before/after spacing mapped to weak `#v(..., weak: true)`
    assert!(bundle.draft_typ.contains("#v(24pt, weak: true)"));
    assert!(bundle.draft_typ.contains("#v(18pt, weak: true)"));
    // Trailing empty paragraphs stripped (no `#v` after last paragraph's weak space)
    assert!(!bundle.draft_typ.contains("// 2 blank lines"));
}
