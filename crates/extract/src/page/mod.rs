//! Page-level extraction: document metadata, page setup, header/footer furniture,
//! and multi-page Word section consolidation.

mod counters;
mod furniture;
mod metadata;
mod running_headers;
mod sections;
mod setup;

pub(crate) use sections::consolidate_page_sections;
