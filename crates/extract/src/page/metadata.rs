//! Document-level metadata extraction (`title`, `authors`, `description`, `keywords`, `locale`, `dir`).

use typst::layout::Dir;
use typst::model::Document;
use typst::text::TextElem;

use crate::ExtractorContext;
use ir::{LocaleIr, MetadataIr, TextDirIr};

impl<'a> ExtractorContext<'a> {
    pub(crate) fn extract_metadata(&self) -> MetadataIr {
        let info = self.compiled.document.info();
        let root_snap = self.compiled.semantics.style_of(None);
        let locale = info
            .locale
            .custom()
            .map(|loc| LocaleIr::new(loc.lang.as_str(), loc.region.map(|r| r.as_str().to_string())))
            .or_else(|| {
                (root_snap.lang != "en" || root_snap.region.is_some())
                    .then(|| LocaleIr::new(root_snap.lang.clone(), root_snap.region.clone()))
            });
        let dir = Some(
            if root_snap.dir_rtl || self.style_chain().resolve(TextElem::dir) == Dir::RTL {
                TextDirIr::Rtl
            } else {
                TextDirIr::Ltr
            },
        );

        MetadataIr {
            title: info.title.as_ref().map(|s| s.to_string()),
            authors: info.author.iter().map(|s| s.to_string()).collect(),
            description: info.description.as_ref().map(|s| s.to_string()),
            keywords: info.keywords.iter().map(|s| s.to_string()).collect(),
            locale,
            dir,
        }
    }
}
