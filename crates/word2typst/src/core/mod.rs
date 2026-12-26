//! Layer 0: Core primitives (errors, unit conversions, color math, typography helpers).
//!
//! Zero dependencies on XML parsers, ZIP archives, or output formats.

pub mod color;
pub mod error;
pub mod typography;
pub mod units;

pub use error::{W2tError, W2tResult};
