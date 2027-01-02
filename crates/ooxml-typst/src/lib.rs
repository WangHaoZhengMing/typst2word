//! # `ooxml-typst`
//!
//! A Typst-inspired DSL for OpenXML (`WordprocessingML`) with bidirectional, lossless conversion:
//!
//! - **DSL -> OpenXML**: [`dsl_to_xml`] / [`dsl_to_xml_with_options`]
//! - **OpenXML -> DSL**: [`xml_to_dsl`] / [`xml_to_dsl_with_options`]
//! - **AST access**: [`parse_dsl`], [`parse_openxml`], [`write_dsl`], [`write_openxml`]

pub mod ast;
pub mod dsl;
pub mod error;
pub mod styles;
pub mod xml;

pub use ast::AstRoot;
pub use dsl::{DslWriteOptions, parse_dsl, write_dsl};
pub use error::{Error, Result, Span};
pub use xml::{XmlWriteOptions, parse_openxml, write_openxml};

/// Convert Typst-like DSL text to pretty-printed OpenXML.
pub fn dsl_to_xml(dsl: &str) -> Result<String> {
    dsl_to_xml_with_options(dsl, &XmlWriteOptions::default())
}

/// Convert Typst-like DSL text to OpenXML with custom formatting options.
pub fn dsl_to_xml_with_options(dsl: &str, opts: &XmlWriteOptions) -> Result<String> {
    let ast = parse_dsl(dsl)?;
    Ok(write_openxml(&ast, opts))
}

/// Convert OpenXML (`word/document.xml` or `<w:p>`/`<w:tbl>` fragments) to Typst-like DSL.
pub fn xml_to_dsl(xml: &str) -> Result<String> {
    xml_to_dsl_with_options(xml, &DslWriteOptions::default())
}

/// Convert OpenXML to Typst-like DSL with custom formatting options.
pub fn xml_to_dsl_with_options(xml: &str, opts: &DslWriteOptions) -> Result<String> {
    let ast = parse_openxml(xml)?;
    Ok(write_dsl(&ast, opts))
}

/// Parse and canonically re-format a DSL document or fragment.
pub fn format_dsl(dsl: &str, opts: &DslWriteOptions) -> Result<String> {
    let ast = parse_dsl(dsl)?;
    Ok(write_dsl(&ast, opts))
}
