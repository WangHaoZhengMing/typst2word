//! Per-element extractors: one file per Typst object family
//! (mirrors `crate::docx::blocks`).

mod bibliography;
mod cetz;
mod code;
mod container;
mod equation;
mod figure;
mod footnote;
mod group;
mod heading;
mod image;
mod layout;
mod list;
mod outline;
mod paragraph;
mod place;
mod quote;
mod shape;
pub(crate) mod table;
mod unsupported;
