//! `word2typst`: LLM-assisted Word (`.docx`) to Typst converter.
//!
//! Architecture (strict one-way layered DAG):
//! - `core`: error types, measurement conversions, color blending, typographic tables
//! - `ir`: strongly-typed intermediate representation (`ExtractedDocument`, `MathNode`, `DrawingScene`)
//! - `ooxml`: `.docx` ZIP package reader, relationships, XML helpers, theme/style/numbering resolution
//! - `parse`: OOXML XML -> raw IR extractors (paragraphs, tables, OMML, DrawingML, embedded media)
//! - `analyze`: pure IR -> IR normalization, table role classification, design system & diagnostics
//! - `emit`: read-only IR -> SVG, Typst (`draft.typ`), Markdown (`context.md`), and JSON (`style_spec.json`)
//! - `bundle`: `ConvertOptions` & `ConversionBundle` persistence

pub mod analyze;
pub mod bundle;
pub mod core;
pub mod emit;
pub mod ir;
pub mod ooxml;
pub mod parse;

use std::path::Path;

pub use bundle::{ConversionBundle, ConvertOptions};
pub use core::{W2tError, W2tResult};

use crate::analyze::analyze_document;
use crate::emit::context::{emit_context_markdown, emit_style_spec_json};
use crate::emit::materialize_document;
use crate::emit::typst::emit_typst_draft;
use crate::ooxml::{DocxPackage, StyleResolver};
use crate::parse::parse_document;

/// Parse a `.docx` file from disk and generate the Typst + LLM context bundle.
pub fn convert_docx_path(path: &Path) -> W2tResult<ConversionBundle> {
    let source_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("input.docx")
        .to_string();
    let pkg = DocxPackage::open_path(path)?;
    convert_package(source_name, &pkg)
}

/// Parse a `.docx` archive from raw bytes and generate the Typst + LLM context bundle.
pub fn convert_docx_bytes(
    source_name: impl Into<String>,
    bytes: &[u8],
) -> W2tResult<ConversionBundle> {
    let pkg = DocxPackage::open_bytes(bytes)?;
    convert_package(source_name.into(), &pkg)
}

fn convert_package(source_name: String, pkg: &DocxPackage) -> W2tResult<ConversionBundle> {
    let resolver = StyleResolver::from_package(pkg);
    let catalog = resolver.to_catalog();

    let mut document = parse_document(source_name, pkg, &resolver)?;
    analyze_document(&mut document, &catalog);
    materialize_document(&mut document);

    let draft_typ = emit_typst_draft(&document);
    let context_md = emit_context_markdown(&document);
    let style_spec_json = emit_style_spec_json(&document)?;

    Ok(ConversionBundle {
        document,
        draft_typ,
        context_md,
        style_spec_json,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::{Cursor, Write};

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use crate::emit::svg::render_scene_to_svg;
    use crate::emit::typst::math::render_math;
    use crate::ooxml::{DocxPackage, StyleResolver};
    use crate::parse::drawing::parse_drawing_scene;
    use crate::parse::omml::parse_omml;

    fn dummy_pkg() -> DocxPackage {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut z = ZipWriter::new(&mut cursor);
            z.start_file("word/document.xml", SimpleFileOptions::default())
                .unwrap();
            z.write_all(b"<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body/></w:document>")
                .unwrap();
            z.finish().unwrap();
        }
        DocxPackage::open_bytes(&cursor.into_inner()).unwrap()
    }

    #[test]
    fn pipeline_converts_fraction_radical_and_smart_scripts() {
        let xml = r#"
        <m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">
          <m:r><m:t>x=</m:t></m:r>
          <m:f>
            <m:num>
              <m:r><m:t>-b±</m:t></m:r>
              <m:rad>
                <m:radPr><m:degHide m:val="1"/></m:radPr>
                <m:deg/>
                <m:e>
                  <m:sSup><m:e><m:r><m:t>b</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup>
                  <m:r><m:t>-4ac</m:t></m:r>
                </m:e>
              </m:rad>
            </m:num>
            <m:den><m:r><m:t>2a</m:t></m:r></m:den>
          </m:f>
        </m:oMath>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let typ = render_math(&parse_omml(doc.root_element()));
        assert!(typ.contains("frac("));
        assert!(typ.contains("sqrt("));
        assert!(typ.contains("b^2"));
        assert!(typ.contains("plus.minus"));
    }

    #[test]
    fn pipeline_handles_partial_comma_in_frac_and_plain_numbers() {
        let xml = r#"
        <m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">
          <m:f>
            <m:num><m:r><m:t>∂(X,Y)</m:t></m:r></m:num>
            <m:den><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>2026</m:t></m:r></m:den>
          </m:f>
        </m:oMath>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let typ = render_math(&parse_omml(doc.root_element()));
        assert!(typ.contains("partial"));
        assert!(typ.contains("comma"));
        assert!(typ.contains(", 2026)"));
    }

    #[test]
    fn pipeline_renders_round_rect_and_group_drawing_to_svg() {
        let xml = r#"
        <w:drawing xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
                   xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
                   xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
                   xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">
          <wp:inline>
            <wp:extent cx="2540000" cy="635000"/>
            <a:graphic>
              <a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">
                <wps:wsp>
                  <wps:spPr>
                    <a:xfrm><a:off x="0" y="0"/><a:ext cx="2540000" cy="635000"/></a:xfrm>
                    <a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 15000"/></a:avLst></a:prstGeom>
                    <a:solidFill><a:srgbClr val="E3F2FD"/></a:solidFill>
                    <a:ln w="19050"><a:solidFill><a:srgbClr val="1E88E5"/></a:solidFill></a:ln>
                  </wps:spPr>
                  <wps:txbx>
                    <w:txbxContent><w:p><w:r><w:t>Hello Vector</w:t></w:r></w:p></w:txbxContent>
                  </wps:txbx>
                </wps:wsp>
              </a:graphicData>
            </a:graphic>
          </wp:inline>
        </w:drawing>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let pkg = dummy_pkg();
        let rels = HashMap::new();
        let resolver = StyleResolver::default();
        let scene = parse_drawing_scene(doc.root_element(), &pkg, &rels, &resolver).unwrap();
        let svg = render_scene_to_svg(&scene);
        assert!(svg.contains("<rect"));
        assert!(svg.contains("fill=\"#E3F2FD\""));
        assert!(svg.contains("stroke=\"#1E88E5\""));
        assert!(svg.contains("Hello Vector"));
    }
}
