//! `DocxWriter`: shared rendering state (relationship ids, media, hyperlinks,
//! footnotes, bookmarks) plus small helpers used by every renderer.

use std::fmt::Write as _;

use word_construct::WordDocument;
use word_construct::model::{BlockNode, HAlignIr, ImageFormatIr, ImageIr, PageSetupIr};
use word_construct::units::pt_to_dxa;

pub(crate) struct MediaAsset {
    pub(crate) part: String,
    pub(crate) rel_id: String,
    pub(crate) filename: String,
    #[allow(dead_code)]
    pub(crate) format: ImageFormatIr,
    pub(crate) data: Vec<u8>,
}

pub(crate) struct HyperlinkRel {
    pub(crate) part: String,
    pub(crate) rel_id: String,
    pub(crate) url: String,
}

pub(crate) struct FootnoteRecord {
    pub(crate) id: usize,
    pub(crate) blocks: Vec<BlockNode>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SectionFurnitureRels {
    pub(crate) default_hdr: Option<String>,
    pub(crate) default_ftr: Option<String>,
    pub(crate) first_hdr: Option<String>,
    pub(crate) first_ftr: Option<String>,
    pub(crate) even_hdr: Option<String>,
    pub(crate) even_ftr: Option<String>,
}

pub(crate) struct DocxWriter<'a> {
    /// Heading styles with body outline level so TOC titles and unlisted
    /// Typst headings are not collected on manual field updates.
    pub(crate) unlisted_styles: std::collections::BTreeSet<usize>,
    pub(crate) deep_heading_styles: std::collections::BTreeSet<usize>,
    pub(crate) fallbacks: crate::audit::Fallbacks,
    pub(crate) options: crate::DocxWriteOptions,
    pub(crate) current_setup: PageSetupIr,
    pub(crate) current_blocks: Vec<BlockNode>,
    pub(crate) section_furniture: Vec<SectionFurnitureRels>,
    pub(crate) active_part: String,
    pub(crate) doc: &'a WordDocument,
    pub(crate) next_rel_id: usize,
    pub(crate) next_drawing_id: u32,
    pub(crate) next_bookmark_id: u32,
    pub(crate) media_assets: Vec<MediaAsset>,
    pub(crate) hyperlinks: Vec<HyperlinkRel>,
    pub(crate) footnotes: Vec<FootnoteRecord>,
    pub(crate) enum_instances: Vec<(usize, usize, u64)>,
    pub(crate) next_enum_num_id: usize,
    pub(crate) header_rel_id: Option<String>,
    pub(crate) footer_rel_id: Option<String>,
    pub(crate) first_header_rel_id: Option<String>,
    pub(crate) first_footer_rel_id: Option<String>,
    pub(crate) even_header_rel_id: Option<String>,
    pub(crate) even_footer_rel_id: Option<String>,
    pub(crate) active_columns: (usize, f64),
    pub(crate) has_scoped_columns: bool,
    pub(crate) in_right_tab_paragraph: bool,
    pub(crate) in_bold_style: bool,
    pub(crate) active_cell_width_pt: Option<f64>,
}

impl<'a> DocxWriter<'a> {
    pub(crate) fn new(doc: &'a WordDocument) -> Self {
        Self {
            unlisted_styles: Default::default(),
            deep_heading_styles: Default::default(),
            fallbacks: Default::default(),
            options: Default::default(),
            current_setup: doc.page_setup.clone(),
            current_blocks: doc.blocks.clone(),
            section_furniture: Vec::new(),
            doc,
            active_part: "document".into(),
            // Reserve rId1..rId5 for styles, numbering, settings, footnotes, fontTable
            next_rel_id: 6,
            next_drawing_id: 1,
            next_bookmark_id: 1,
            media_assets: Vec::new(),
            hyperlinks: Vec::new(),
            footnotes: Vec::new(),
            enum_instances: Vec::new(),
            next_enum_num_id: 2,
            header_rel_id: None,
            footer_rel_id: None,
            first_header_rel_id: None,
            first_footer_rel_id: None,
            even_header_rel_id: None,
            even_footer_rel_id: None,
            active_columns: (1, 0.0),
            has_scoped_columns: false,
            in_right_tab_paragraph: false,
            in_bold_style: false,
            active_cell_width_pt: None,
        }
    }

    pub(crate) fn alloc_enum_num_id(&mut self, ilvl: usize, start_val: u64) -> usize {
        let num_id = self.next_enum_num_id;
        self.next_enum_num_id += 1;
        self.enum_instances.push((num_id, ilvl, start_val));
        num_id
    }

    pub(crate) fn content_width_dxa(&self) -> i64 {
        let ps = &self.current_setup;
        let full_w_pt = (ps.width_pt - ps.margin_left_pt - ps.margin_right_pt).max(72.0);
        let (cols, gutter_pt) = if self.active_columns.0 > 1 {
            self.active_columns
        } else if ps.columns > 1 {
            (ps.columns, 18.0)
        } else {
            (1, 0.0)
        };
        let w_pt = if cols > 1 {
            ((full_w_pt - (cols - 1) as f64 * gutter_pt) / cols as f64).max(100.0)
        } else {
            full_w_pt
        };
        pt_to_dxa(w_pt)
    }

    pub(crate) fn alloc_rel_id(&mut self) -> String {
        let id = self.next_rel_id;
        self.next_rel_id += 1;
        format!("rId{id}")
    }

    pub(crate) fn register_hyperlink(&mut self, url: &str) -> String {
        if let Some(existing) = self
            .hyperlinks
            .iter()
            .find(|h| h.url == url && h.part == self.active_part)
        {
            return existing.rel_id.clone();
        }
        let rel_id = self.alloc_rel_id();
        self.hyperlinks.push(HyperlinkRel {
            part: self.active_part.clone(),
            rel_id: rel_id.clone(),
            url: url.to_string(),
        });
        rel_id
    }

    pub(crate) fn alloc_drawing_id(&mut self) -> u32 {
        let id = self.next_drawing_id;
        self.next_drawing_id += 1;
        id
    }

    pub(crate) fn register_image(&mut self, img: &ImageIr) -> (String, u32) {
        let rel_id = self.alloc_rel_id();
        let idx = self.media_assets.len() + 1;
        let filename = format!("image{}.{}", idx, img.format.extension());
        self.media_assets.push(MediaAsset {
            part: self.active_part.clone(),
            rel_id: rel_id.clone(),
            filename,
            format: img.format,
            data: img.data.clone(),
        });
        let drawing_id = self.alloc_drawing_id();
        (rel_id, drawing_id)
    }

    pub(crate) fn render_jc(align: HAlignIr, out: &mut String) {
        let val = match align {
            HAlignIr::Left => "left",
            HAlignIr::Center => "center",
            HAlignIr::Right => "right",
            HAlignIr::Justify => "both",
        };
        let _ = write!(out, r#"<w:jc w:val="{val}"/>"#);
    }

    pub(crate) fn render_table_jc(align: HAlignIr, out: &mut String) {
        let val = match align {
            HAlignIr::Left | HAlignIr::Justify => "left",
            HAlignIr::Center => "center",
            HAlignIr::Right => "right",
        };
        let _ = write!(out, r#"<w:jc w:val="{val}"/>"#);
    }
}
