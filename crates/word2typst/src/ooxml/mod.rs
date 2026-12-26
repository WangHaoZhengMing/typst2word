//! Layer 1B: OOXML `.docx` ZIP package reader, relationship resolver, XML helpers,
//! theme/style inheritance resolver, and numbering resolver.

pub mod numbering;
pub mod package;
pub mod rels;
pub mod styles;
pub mod theme;
pub mod xml;

pub use numbering::{NumberingLevel, load_numbering};
pub use package::DocxPackage;
pub use rels::{Relationship, normalize_part_path, rels_path_for, resolve_relative_target};
pub use styles::{RawStyleDef, StyleResolver};
pub use theme::{ThemeInfo, load_theme, resolve_drawing_color};
