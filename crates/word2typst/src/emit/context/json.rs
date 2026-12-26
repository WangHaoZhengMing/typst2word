//! Machine-readable JSON IR serializer (`style_spec.json`).

use crate::core::{W2tError, W2tResult};
use crate::ir::ExtractedDocument;

pub fn emit_style_spec_json(doc: &ExtractedDocument) -> W2tResult<String> {
    serde_json::to_string_pretty(doc).map_err(|e| W2tError::Serialize(e.to_string()))
}
