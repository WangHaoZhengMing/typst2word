//! OpenXML `.docx` Writer (`WordDocument` -> `.docx` ZIP package).
//!
//! Generates a complete, valid Microsoft Word `.docx` archive with:
//! - Native Word DrawingML shapes (`<wps:wsp>`) and CeTZ vector groups (`<wpg:wgp>`)
//! - Native Word Office Math (`<m:oMath>` & `<m:oMathPara>`)
//! - Semantic tables & grids (`<w:gridSpan>`, `<w:vMerge>`, `<w:tcBorders>`, `<w:shd>`, `<w:tblHeader>`)
//! - Headings, titles, outlines (TOC), bibliographies, blockquotes, figures, footnotes, links, refs
//! - Syntax-highlighted code blocks (`RawLine` token colors preserved)
//! - Page setup (dimensions, margins, columns, background fill, header & footer)
//! - Clear visual badges/boxes for unsupported Typst elements (`[不支持的元素: ...]`)
//!
//! Layout:
//! - `writer`: shared state (`DocxWriter`) and helpers
//! - `package`: zip / OPC package assembly
//! - `parts`: fixed XML parts (`styles.xml`, `numbering.xml`, ...)
//! - `blocks`: one file per block-level Word object
//! - `inlines`: one file per inline-level Word object
//! - `drawingml`: shapes and CeTZ canvases as native DrawingML

mod audit;
mod blocks;
mod drawingml;
mod inlines;
pub(crate) mod math;
mod package;
mod parts;
mod writer;
pub mod xml;
pub(crate) mod xml_helpers;

#[cfg(not(target_arch = "wasm32"))]
use std::{io::Write, path::Path};

use word_construct::{WordDocument, model::ConversionReport};

use crate::writer::DocxWriter;

/// Write a solved [`WordDocument`] to a `.docx` file on disk.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_docx_to_path(doc: &WordDocument, output_path: &Path) -> Result<(), String> {
    save_docx(output_path, &write_docx_to_bytes(doc)?)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save_docx(output_path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create output directory: {e}"))?;
        }
    }
    write_atomic(output_path, bytes).map_err(|e| format!("failed to write DOCX: {e}"))
}

/// Write in the destination directory so a failed conversion cannot truncate a previous export.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    if let Ok(metadata) = path.metadata() {
        if !metadata.is_file() || metadata.permissions().readonly() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "destination is not a writable regular file",
            ));
        }
        tmp.as_file().set_permissions(metadata.permissions())?;
    }
    tmp.write_all(bytes)?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// Serialize a solved [`WordDocument`] into an in-memory `.docx` byte vector.
pub fn write_docx_to_bytes(doc: &WordDocument) -> Result<Vec<u8>, String> {
    let mut builder = DocxWriter::new(doc);
    builder.build(None)
}

/// Export options for controlled comparison of page-margin calibration.
#[derive(Debug, Clone, Copy, Default)]
pub struct DocxWriteOptions {
    pub page_margin_calibration: word_construct::page_calibration::PageMarginCalibration,
}

pub fn write_docx_to_bytes_with_options(
    doc: &WordDocument,
    options: DocxWriteOptions,
) -> Result<Vec<u8>, String> {
    let mut builder = DocxWriter::new(doc);
    builder.options = options;
    builder.build(None)
}

/// Populate the output side of the report using the exact parts sent to the ZIP writer.
pub fn write_docx_with_report(
    doc: &WordDocument,
    options: DocxWriteOptions,
    report: &mut ConversionReport,
) -> Result<Vec<u8>, String> {
    let mut builder = DocxWriter::new(doc);
    builder.options = options;
    report.output = None;
    builder.build(Some(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Read};
    use word_construct::model::{
        BlockNode, CetzCanvasIr, CetzLabelDrawableIr, EquationIr, HAlignIr, InlineNode, MathNodeIr,
        MathRunIr, NodeId, ShapeIr, ShapeKindIr,
    };

    fn read_zip_entry(bytes: &[u8], name: &str) -> String {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("valid docx zip");
        let mut entry = archive.by_name(name).expect("zip entry exists");
        let mut s = String::new();
        entry.read_to_string(&mut s).expect("valid utf8 xml");
        s
    }

    #[test]
    fn settings_xml_emits_do_not_expand_shift_return_only_inside_compat() {
        for has_cjk in [false, true] {
            let mut doc = WordDocument::default();
            doc.has_cjk = has_cjk;
            let bytes = write_docx_to_bytes(&doc).expect("build docx");
            let settings = read_zip_entry(&bytes, "word/settings.xml");
            assert_eq!(
                settings.matches("<w:doNotExpandShiftReturn/>").count(),
                1,
                "expected single <w:doNotExpandShiftReturn/> (has_cjk={has_cjk})"
            );
            let compat_start = settings.find("<w:compat>").expect("<w:compat> exists");
            let compat_end = settings.find("</w:compat>").expect("</w:compat> exists");
            let tag_pos = settings
                .find("<w:doNotExpandShiftReturn/>")
                .expect("tag exists");
            assert!(
                tag_pos > compat_start && tag_pos < compat_end,
                "<w:doNotExpandShiftReturn/> must live inside <w:compat>"
            );
        }
    }

    #[test]
    fn drawing_ids_are_deterministic_and_textbox_equations_inherit_math_font() {
        let eq = EquationIr {
            id: NodeId::UNSET,
            math_font_family: None,
            is_block: false,
            body: vec![MathNodeIr::Run(MathRunIr {
                text: "x".to_string(),
                ..Default::default()
            })],
            source_text: String::new(),
            numbering_text: None,
            numbering_runs: Vec::new(),
            bookmark: None,
            font_size_pt: Some(11.0),
            align: HAlignIr::Center,
            left_indent_pt: 0.0,
            layout_metrics: Default::default(),
        };
        let mut doc = WordDocument::default();
        doc.math_font_family = Some("CustomMathFont".to_string());
        doc.blocks = vec![
            BlockNode::ShapeBlock(ShapeIr {
                id: NodeId::UNSET,
                kind: ShapeKindIr::Rect,
                width_pt: 100.0,
                height_pt: 40.0,
                fill: None,
                fill_rule_even_odd: false,
                stroke: None,
                borders: Default::default(),
                corner_radius_pt: None,
                inset: Default::default(),
                rotation_deg: 0.0,
                scale_x: 1.0,
                scale_y: 1.0,
                body: vec![BlockNode::Paragraph {
                    id: NodeId::UNSET,
                    content: vec![InlineNode::EquationInline(eq.clone())],
                    style: Default::default(),
                    bookmark: None,
                }],
                align: HAlignIr::Left,
                placed_offset_pt: None,
                placed_page_relative: false,
                placed_behind_text: false,
                baseline_shift_pt: None,
            }),
            BlockNode::CetzCanvas(CetzCanvasIr {
                id: NodeId::UNSET,
                width_pt: 120.0,
                height_pt: 80.0,
                background: None,
                paths: Vec::new(),
                labels: vec![CetzLabelDrawableIr {
                    x_pt: 10.0,
                    y_pt: 20.0,
                    width_pt: 20.0,
                    height_pt: 12.0,
                    rotation_deg: 0.0,
                    halign: HAlignIr::Left,
                    valign: word_construct::model::VAlignIr::Top,
                    content: vec![InlineNode::EquationInline(eq)],
                }],
                align: HAlignIr::Left,
            }),
        ];

        let bytes1 = write_docx_to_bytes(&doc).expect("first export");
        let bytes2 = write_docx_to_bytes(&doc).expect("second export");
        let doc1 = read_zip_entry(&bytes1, "word/document.xml");
        let doc2 = read_zip_entry(&bytes2, "word/document.xml");

        assert_eq!(doc1, doc2, "repeated exports must produce identical drawing IDs");
        assert_eq!(
            doc1.matches(r#"w:ascii="CustomMathFont""#).count(),
            2,
            "both textbox and CeTZ inline equations should inherit doc.math_font_family"
        );
    }

    #[test]
    fn section_pages_field_serializes_with_charformat_complex_field() {
        use word_construct::model::{FieldKindIr, ParagraphStyleIr, TextRunIr};

        let mut doc = WordDocument::default();
        doc.page_setup.footer = vec![BlockNode::Paragraph {
            id: NodeId::UNSET,
            content: vec![InlineNode::Field {
                kind: FieldKindIr::SectionPages,
                format: Some("Arabic".into()),
                content: vec![InlineNode::Text(TextRunIr {
                    text: "41".to_string(),
                    font_family: Some("Times New Roman".to_string()),
                    font_size_pt: Some(9.0),
                    ..Default::default()
                })],
            }],
            style: ParagraphStyleIr::default(),
            bookmark: None,
        }];

        let bytes = write_docx_to_bytes(&doc).expect("build docx");
        let footer = read_zip_entry(&bytes, "word/footer1.xml");
        assert!(
            footer.contains("SECTIONPAGES \\* Arabic \\* CHARFORMAT"),
            "expected SECTIONPAGES complex field with CHARFORMAT, got: {footer}"
        );
    }

    #[test]
    fn placed_large_title_textbox_clamps_line_floor_and_uses_sp_autofit() {
        use word_construct::model::{
            BordersIr, HAlignIr, InlineNode, NodeId, ParagraphStyleIr, ShapeIr, ShapeKindIr,
            SidesPtIr, TextRunIr,
        };

        let mut doc = WordDocument::default();
        doc.blocks = vec![BlockNode::Paragraph {
            id: NodeId::UNSET,
            content: vec![InlineNode::ShapeInline(ShapeIr {
                id: NodeId::UNSET,
                kind: ShapeKindIr::Rect,
                width_pt: 500.0,
                height_pt: 55.0,
                fill: None,
                fill_rule_even_odd: false,
                stroke: None,
                borders: BordersIr::default(),
                corner_radius_pt: None,
                inset: SidesPtIr::zero(),
                rotation_deg: 0.0,
                scale_x: 1.0,
                scale_y: 1.0,
                body: vec![BlockNode::Paragraph {
                    id: NodeId::UNSET,
                    content: vec![InlineNode::Text(TextRunIr {
                        text: "硕士学位论文".to_string(),
                        font_family: Some("FZXiaoBiaoSong-B05S".to_string()),
                        font_size_pt: Some(45.0),
                        ..Default::default()
                    })],
                    style: ParagraphStyleIr {
                        align: HAlignIr::Center,
                        line_spacing_pt: Some(9.24),
                        resolved_font_size_pt: Some(45.0),
                        ..Default::default()
                    },
                    bookmark: None,
                }],
                align: HAlignIr::Left,
                placed_offset_pt: Some((12.0, 246.5)),
                placed_page_relative: true,
                placed_behind_text: false,
                baseline_shift_pt: None,
            })],
            style: ParagraphStyleIr::default(),
            bookmark: None,
        }];

        let bytes = write_docx_to_bytes(&doc).expect("build docx");
        let xml = read_zip_entry(&bytes, "word/document.xml");
        assert!(
            xml.contains(r#"w:line="240""#),
            "expected single-line placed title textbox to clamp w:line to 240, got: {xml}"
        );
        assert!(
            xml.contains("<a:spAutoFit/>"),
            "expected borderless placed textbox to use <a:spAutoFit/>, got: {xml}"
        );
    }

    #[test]
    fn textbox_with_kaiti_table_and_tight_bordered_box_avoid_clipping() {
        use word_construct::model::{
            BlockNode, BordersIr, DocumentIr, HAlignIr, InlineNode, NodeId, ParagraphStyleIr,
            ShapeIr, ShapeKindIr, SidesPtIr, StrokeIr, TableCellIr, TableColTrackIr, TableIr,
            TableKindIr, TableRowIr, TextRunIr, VAlignIr,
        };

        let mut doc = DocumentIr::default();
        let make_cell = |x: usize, w_sz: f64, fam: &str, txt: &str| TableCellIr {
            x,
            y: 0,
            colspan: 1,
            rowspan: 1,
            fill: None,
            borders: BordersIr::default(),
            inset: SidesPtIr::zero(),
            halign: HAlignIr::Center,
            valign: VAlignIr::Bottom,
            is_header_cell: false,
            blocks: vec![BlockNode::Paragraph {
                id: NodeId::UNSET,
                content: vec![InlineNode::Text(TextRunIr {
                    text: txt.to_string(),
                    font_family: Some(fam.to_string()),
                    font_size_pt: Some(w_sz),
                    ..Default::default()
                })],
                style: ParagraphStyleIr {
                    align: HAlignIr::Center,
                    line_spacing_pt: None,
                    resolved_font_size_pt: Some(w_sz),
                    ..Default::default()
                },
                bookmark: None,
            }],
        };

        doc.blocks = vec![
            BlockNode::Paragraph {
                id: NodeId::UNSET,
                content: vec![InlineNode::ShapeInline(ShapeIr {
                    id: NodeId::UNSET,
                    kind: ShapeKindIr::Rect,
                    width_pt: 436.8,
                    height_pt: 30.4,
                    fill: None,
                    fill_rule_even_odd: false,
                    stroke: None,
                    borders: BordersIr::default(),
                    corner_radius_pt: None,
                    inset: SidesPtIr::zero(),
                    rotation_deg: 0.0,
                    scale_x: 1.0,
                    scale_y: 1.0,
                    body: vec![BlockNode::Table(TableIr {
                        id: NodeId::UNSET,
                        kind: TableKindIr::SemanticTable,
                        cols: vec![
                            TableColTrackIr::Fixed { width_pt: 222.5 },
                            TableColTrackIr::Fixed { width_pt: 222.5 },
                        ],
                        row_heights_pt: vec![30.4],
                        header_rows: 0,
                        footer_rows: 0,
                        rows: vec![TableRowIr {
                            height_pt: Some(30.4),
                            is_header: false,
                            is_footer: false,
                            cells: vec![
                                make_cell(0, 14.0, "SimHei", "导师"),
                                make_cell(1, 15.0, "KaiTi", "李四"),
                            ],
                        }],
                        align: HAlignIr::Center,
                        left_indent_pt: 0.0,
                        summary: None,
                    })],
                    align: HAlignIr::Left,
                    placed_offset_pt: Some((83.6, 604.7)),
                    placed_page_relative: true,
                    placed_behind_text: false,
                    baseline_shift_pt: None,
                })],
                style: ParagraphStyleIr::default(),
                bookmark: None,
            },
            BlockNode::ShapeBlock(ShapeIr {
                id: NodeId::UNSET,
                kind: ShapeKindIr::Rect,
                width_pt: 200.0,
                height_pt: 18.0,
                fill: Some("EEF2FF".to_string()),
                fill_rule_even_odd: false,
                stroke: Some(StrokeIr {
                    color: "6366F1".to_string(),
                    thickness_pt: 1.0,
                    ..Default::default()
                }),
                borders: BordersIr::default(),
                corner_radius_pt: None,
                inset: SidesPtIr {
                    top: 6.0,
                    bottom: 6.0,
                    left: 6.0,
                    right: 6.0,
                },
                rotation_deg: 0.0,
                scale_x: 1.0,
                scale_y: 1.0,
                body: vec![BlockNode::Paragraph {
                    id: NodeId::UNSET,
                    content: vec![InlineNode::Text(TextRunIr {
                        text: "Tight Bordered Textbox Line".to_string(),
                        font_family: Some("Times New Roman".to_string()),
                        font_size_pt: Some(14.0),
                        ..Default::default()
                    })],
                    style: ParagraphStyleIr {
                        resolved_font_size_pt: Some(14.0),
                        ..Default::default()
                    },
                    bookmark: None,
                }],
                align: HAlignIr::Left,
                placed_offset_pt: None,
                placed_page_relative: false,
                placed_behind_text: false,
                baseline_shift_pt: None,
            }),
        ];

        let word_doc = WordDocument::from(&doc);
        let bytes = write_docx_to_bytes(&word_doc).expect("build docx");
        let xml = read_zip_entry(&bytes, "word/document.xml");
        assert!(
            !xml.contains(r#"w:line="185""#) && !xml.contains(r#"w:line="186""#),
            "15pt KaiTi / 14pt SimHei cell must not emit sub-single w:line < 240: {xml}"
        );
        // Placed table box width (445pt + 2pt = 447pt = 5676900 EMU) must exceed 436.8pt (5547360 EMU).
        assert!(
            xml.contains(r#"cx="5676900""#),
            "placed shape width must expand to enclose wider nested table: {xml}"
        );
        assert!(
            !xml.contains("<a:noAutofit/>"),
            "tight bordered textbox and nested-table textbox must both enable <a:spAutoFit/>: {xml}"
        );
    }
}
