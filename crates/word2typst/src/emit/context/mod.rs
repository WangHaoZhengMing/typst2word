//! LLM context bundle formatters (`context.md` and `style_spec.json`).

pub mod json;
pub mod markdown;

pub use json::emit_style_spec_json;
pub use markdown::emit_context_markdown;
