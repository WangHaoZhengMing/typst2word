//! Conversion from an editor-owned world, without system resource discovery.
use compiler::{ExportWorld, compile_world};
use docx_writer::{DocxWriteOptions, write_docx_with_report};
use extract::extract_document_ir_with_embed_mode;
use ir::{ConversionReport, FontEmbedMode};
use word_construct::build_word_document;

#[derive(Debug, Clone, Copy)]
pub struct DocxOptions {
    pub fonts: FontEmbedMode,
    pub writer: DocxWriteOptions,
}

impl Default for DocxOptions {
    fn default() -> Self {
        Self {
            fonts: FontEmbedMode::None,
            writer: DocxWriteOptions::default(),
        }
    }
}

pub struct DocxOutput {
    pub bytes: Vec<u8>,
    pub report: ConversionReport,
}

#[derive(Debug)]
pub enum ExportError {
    Compile(String),
    Serialize(String),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Compile(msg) => write!(f, "Typst: {msg}"),
            Self::Serialize(msg) => write!(f, "DOCX: {msg}"),
        }
    }
}

impl std::error::Error for ExportError {}

/// Call with a snapshot whose library was created with [crate::export_library].
/// The snapshot is only borrowed and no output paths are accessed.
pub fn export_docx(
    world: &dyn ExportWorld,
    options: &DocxOptions,
) -> Result<DocxOutput, ExportError> {
    let compiled = compile_world(world).map_err(ExportError::Compile)?;
    let ir = extract_document_ir_with_embed_mode(&compiled, world, options.fonts);
    drop(compiled);
    let document = build_word_document(&ir);
    let mut report = ir.report;
    let bytes = write_docx_with_report(&document, options.writer, &mut report)
        .map_err(ExportError::Serialize)?;
    Ok(DocxOutput { bytes, report })
}

#[cfg(all(test, feature = "standalone"))]
mod tests {
    use super::*;
    use compiler::TypstWorld;
    use std::io::{Cursor, Read};

    #[test]
    fn exports_a_virtual_project_without_embedding_fonts_by_default() {
        let world =
            TypstWorld::from_virtual_main("src/paper.typ", "#include \"../part.typ\"", None)
                .unwrap()
                .with_virtual_only(true);
        world
            .add_virtual_file("part.typ", "= Title\n$ x^2 $\n#table([A])")
            .unwrap();
        let output = export_docx(&world, &DocxOptions::default()).unwrap();
        assert_eq!(output.report.equations_count, 1);
        assert_eq!(output.report.tables_count, 1);
        assert_eq!(output.report.output.as_ref().unwrap().tables_count, 1);
        let mut zip = zip::ZipArchive::new(Cursor::new(output.bytes)).unwrap();
        assert!(
            !zip.file_names()
                .any(|p| p.unwrap().starts_with("word/fonts/"))
        );
        let mut xml = String::new();
        zip.by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(xml.contains("<m:oMath") && xml.contains("<w:tbl>"));
    }
}
