use std::path::Path;

use compiler::{TypstWorld, compile_world};
#[cfg(not(target_arch = "wasm32"))]
use docx_writer::save_docx;
use docx_writer::{DocxWriteOptions, write_docx_with_report};
use extract::{extract_document_ir, extract_document_ir_with_embed_mode};
use ir::{DocumentIr, FontEmbedMode};
use word_construct::build_word_document;

/// Compile a Typst `.typ` file and extract its pure `DocumentIr` (never mutated by Word passes).
#[cfg(not(target_arch = "wasm32"))]
pub fn compile_file_to_ir(input_path: &Path) -> Result<DocumentIr, String> {
    compile_file_to_ir_with_inputs(input_path, std::iter::empty::<(&str, &str)>())
}

/// Compile a Typst `.typ` file with `sys.inputs` key-value pairs and extract its pure `DocumentIr`.
#[cfg(not(target_arch = "wasm32"))]
pub fn compile_file_to_ir_with_inputs<K: AsRef<str>, V: AsRef<str>>(
    input_path: &Path,
    inputs: impl IntoIterator<Item = (K, V)>,
) -> Result<DocumentIr, String> {
    compile_file_to_ir_with_options(input_path, inputs, FontEmbedMode::default())
}

/// Compile a Typst `.typ` file with `sys.inputs` and explicit [`FontEmbedMode`].
#[cfg(not(target_arch = "wasm32"))]
pub fn compile_file_to_ir_with_options<K: AsRef<str>, V: AsRef<str>>(
    input_path: &Path,
    inputs: impl IntoIterator<Item = (K, V)>,
    embed_mode: FontEmbedMode,
) -> Result<DocumentIr, String> {
    let world = TypstWorld::from_file(input_path)?.with_string_inputs(inputs);
    let compiled = compile_world(&world)?;
    Ok(extract_document_ir_with_embed_mode(&compiled, &world, embed_mode))
}

/// Compile an in-memory Typst source string and extract its pure `DocumentIr` (never mutated by Word passes).
pub fn compile_str_to_ir(source: &str, root_dir: Option<&Path>) -> Result<DocumentIr, String> {
    compile_str_to_ir_with_inputs(source, root_dir, std::iter::empty::<(&str, &str)>())
}

/// Compile an in-memory Typst source string with `sys.inputs` key-value pairs and extract its pure `DocumentIr`.
pub fn compile_str_to_ir_with_inputs<K: AsRef<str>, V: AsRef<str>>(
    source: &str,
    root_dir: Option<&Path>,
    inputs: impl IntoIterator<Item = (K, V)>,
) -> Result<DocumentIr, String> {
    let world =
        TypstWorld::from_str(source, root_dir.map(|p| p.to_path_buf())).with_string_inputs(inputs);
    let compiled = compile_world(&world)?;
    Ok(extract_document_ir(&compiled, &world))
}

/// Convert a Typst `.typ` file directly to a `.docx` file on disk, returning the `DocumentIr`.
#[cfg(not(target_arch = "wasm32"))]
pub fn convert_typst_file_to_docx(
    input_path: &Path,
    output_path: &Path,
) -> Result<DocumentIr, String> {
    convert_typst_file_to_docx_with_inputs(
        input_path,
        output_path,
        std::iter::empty::<(&str, &str)>(),
    )
}

/// Convert a Typst `.typ` file with `sys.inputs` directly to a `.docx` file on disk.
#[cfg(not(target_arch = "wasm32"))]
pub fn convert_typst_file_to_docx_with_inputs<K: AsRef<str>, V: AsRef<str>>(
    input_path: &Path,
    output_path: &Path,
    inputs: impl IntoIterator<Item = (K, V)>,
) -> Result<DocumentIr, String> {
    convert_typst_file_to_docx_with_options(
        input_path,
        output_path,
        inputs,
        FontEmbedMode::default(),
    )
}

/// Reject aliases, including hard links, before opening any output file.
#[cfg(not(target_arch = "wasm32"))]
pub fn check_distinct_paths(a: &Path, b: &Path) -> Result<(), String> {
    fn resolved(path: &Path) -> std::io::Result<std::path::PathBuf> {
        let abs = std::path::absolute(path)?;
        let mut full = std::path::PathBuf::new();
        for part in abs.components() {
            if part == std::path::Component::ParentDir {
                full.pop();
            } else {
                full.push(part);
                match full.canonicalize() {
                    Ok(real) => full = real,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(full)
    }
    let same = if a.exists() && b.exists() {
        same_file::is_same_file(a, b)
    } else {
        resolved(a).and_then(|x| resolved(b).map(|y| x == y))
    };
    if same.map_err(|e| format!("cannot compare paths: {e}"))? {
        return Err(format!(
            "paths refer to the same file: {} and {}",
            a.display(),
            b.display()
        ));
    }
    Ok(())
}

/// Convert a Typst `.typ` file with `sys.inputs` and explicit [`FontEmbedMode`] to a `.docx` file.
#[cfg(not(target_arch = "wasm32"))]
pub fn convert_typst_file_to_docx_with_options<K: AsRef<str>, V: AsRef<str>>(
    input_path: &Path,
    output_path: &Path,
    inputs: impl IntoIterator<Item = (K, V)>,
    embed_mode: FontEmbedMode,
) -> Result<DocumentIr, String> {
    check_distinct_paths(input_path, output_path)?;
    let mut ir = compile_file_to_ir_with_options(input_path, inputs, embed_mode)?;
    let word_doc = build_word_document(&ir);
    let bytes = write_docx_with_report(&word_doc, DocxWriteOptions::default(), &mut ir.report)?;
    save_docx(output_path, &bytes)?;
    Ok(ir)
}

/// Convert an in-memory Typst source string to `.docx` bytes, returning `(docx_bytes, DocumentIr)`.
pub fn convert_typst_str_to_docx_bytes(
    source: &str,
    root_dir: Option<&Path>,
) -> Result<(Vec<u8>, DocumentIr), String> {
    convert_typst_str_to_docx_bytes_with_options(source, root_dir, DocxWriteOptions::default())
}

/// Convert an in-memory Typst source string to `.docx` bytes with explicit [`DocxWriteOptions`].
pub fn convert_typst_str_to_docx_bytes_with_options(
    source: &str,
    root_dir: Option<&Path>,
    options: DocxWriteOptions,
) -> Result<(Vec<u8>, DocumentIr), String> {
    let mut ir = compile_str_to_ir(source, root_dir)?;
    let word_doc = build_word_document(&ir);
    let bytes = write_docx_with_report(&word_doc, options, &mut ir.report)?;
    Ok((bytes, ir))
}
