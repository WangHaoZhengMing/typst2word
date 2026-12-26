//! Mutable parse context shared across document/part traversal.

use std::collections::HashMap;

use crate::ir::{AssetItem, CommentItem, DrawingScene, FallbackObject, FootnoteItem};
use crate::ooxml::{DocxPackage, StyleResolver};

pub struct ParseContext<'a> {
    pub pkg: &'a DocxPackage,
    pub resolver: &'a StyleResolver,
    pub footnotes: HashMap<String, FootnoteItem>,
    pub endnotes: HashMap<String, FootnoteItem>,
    pub comments: Vec<CommentItem>,
    pub assets: Vec<AssetItem>,
    pub asset_by_part: HashMap<String, usize>,
    pub generated_svg_count: usize,
    pub fallbacks: Vec<FallbackObject>,
    pub tracked_insertions: usize,
    pub tracked_deletions: usize,
}

impl<'a> ParseContext<'a> {
    pub fn new(pkg: &'a DocxPackage, resolver: &'a StyleResolver) -> Self {
        Self {
            pkg,
            resolver,
            footnotes: HashMap::new(),
            endnotes: HashMap::new(),
            comments: Vec::new(),
            assets: Vec::new(),
            asset_by_part: HashMap::new(),
            generated_svg_count: 0,
            fallbacks: Vec::new(),
            tracked_insertions: 0,
            tracked_deletions: 0,
        }
    }

    pub fn next_fallback_id(&self) -> String {
        format!("obj-{:02}", self.fallbacks.len() + 1)
    }

    pub fn register_fallback(&mut self, obj: FallbackObject) -> FallbackObject {
        self.fallbacks.push(obj.clone());
        obj
    }

    pub fn register_asset(&mut self, source_part: &str) -> Option<(String, bool)> {
        if let Some(&idx) = self.asset_by_part.get(source_part) {
            let item = &self.assets[idx];
            return Some((item.rel_path.clone(), item.typst_supported));
        }
        let bytes = self.pkg.read_bytes(source_part)?.to_vec();
        let ext = source_part
            .rsplit('.')
            .next()
            .unwrap_or("bin")
            .to_ascii_lowercase();
        let typst_supported =
            matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp");
        let idx = self.assets.len();
        let rel_path = format!("assets/fig-{:02}.{ext}", idx + 1);
        self.assets.push(AssetItem {
            rel_path: rel_path.clone(),
            source_part: source_part.to_string(),
            ext,
            typst_supported,
            is_generated_svg: false,
            extracted_labels: Vec::new(),
            bytes,
            drawing: None,
        });
        self.asset_by_part.insert(source_part.to_string(), idx);
        Some((rel_path, typst_supported))
    }

    pub fn register_drawing_scene(&mut self, scene: DrawingScene) -> String {
        self.generated_svg_count += 1;
        let rel_path = format!("assets/draw-{:02}.svg", self.generated_svg_count);
        let labels = scene.extracted_labels.clone();
        self.assets.push(AssetItem {
            rel_path: rel_path.clone(),
            source_part: format!("drawingml#{}", self.generated_svg_count),
            ext: "svg".to_string(),
            typst_supported: true,
            is_generated_svg: true,
            extracted_labels: labels,
            bytes: Vec::new(),
            drawing: Some(scene),
        });
        rel_path
    }
}
