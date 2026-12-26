//! Conversion bundle configuration and disk persistence.

use std::path::Path;

use crate::core::{W2tError, W2tResult};
use crate::ir::ExtractedDocument;

#[derive(Debug, Clone)]
pub struct ConvertOptions {
    pub write_assets: bool,
    pub write_context: bool,
    pub write_json: bool,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        Self {
            write_assets: true,
            write_context: true,
            write_json: true,
        }
    }
}

pub struct ConversionBundle {
    pub document: ExtractedDocument,
    pub draft_typ: String,
    pub context_md: String,
    pub style_spec_json: String,
}

impl ConversionBundle {
    /// Persist `draft.typ`, `context.md`, `style_spec.json`, and `assets/*` into `out_dir`.
    pub fn write_to_dir(&self, out_dir: &Path, opts: &ConvertOptions) -> W2tResult<()> {
        std::fs::create_dir_all(out_dir).map_err(|e| W2tError::io(out_dir, e))?;

        let draft_path = out_dir.join("draft.typ");
        std::fs::write(&draft_path, &self.draft_typ).map_err(|e| W2tError::io(&draft_path, e))?;

        if opts.write_context {
            let ctx_path = out_dir.join("context.md");
            std::fs::write(&ctx_path, &self.context_md)
                .map_err(|e| W2tError::io(&ctx_path, e))?;
        }

        if opts.write_json {
            let json_path = out_dir.join("style_spec.json");
            std::fs::write(&json_path, &self.style_spec_json)
                .map_err(|e| W2tError::io(&json_path, e))?;
        }

        if opts.write_assets && !self.document.assets.is_empty() {
            for asset in &self.document.assets {
                let target = out_dir.join(&asset.rel_path);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| W2tError::io(parent, e))?;
                }
                std::fs::write(&target, &asset.bytes).map_err(|e| W2tError::io(&target, e))?;
            }
        }

        Ok(())
    }
}
