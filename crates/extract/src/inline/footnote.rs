//! Inline footnote reference (`#footnote[...]`) -> `InlineNode::Footnote`.

use typst::foundations::Packed;
use typst::introspection::Location;
use typst::model::{FootnoteBody, FootnoteElem};

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::InlineNode;

impl<'a> ExtractorContext<'a> {
    pub(crate) fn extract_inline_footnote(
        &mut self,
        note: &Packed<FootnoteElem>,
        loc: Location,
        children: &[TreeNode],
        out: &mut Vec<InlineNode>,
    ) {
        // Typst resolves reference chains to one declaration. Only that
        // declaration owns a Word footnote; subsequent marks are NOTEREF fields.
        let mut target = note;
        while let FootnoteBody::Reference(label) = target.body {
            let Some(next) = self
                .compiled
                .introspector()
                .query_label(label)
                .ok()
                .and_then(|elem| elem.to_packed::<FootnoteElem>())
            else {
                break;
            };
            target = next;
        }
        let declaration = target.location().unwrap_or(loc);
        let id = *self
            .anchors
            .footnote_ids
            .entry(declaration)
            .or_insert_with(|| {
                let id = self.anchors.next_footnote_id;
                self.anchors.next_footnote_id += 1;
                id
            });
        let number_text = Self::nodes_to_plain_text(children).trim().to_string();
        if note.is_ref() {
            out.push(InlineNode::Field {
                kind: ir::FieldKindIr::NoteRef { id },
                format: None,
                content: vec![InlineNode::Text(ir::TextRunIr {
                    text: number_text,
                    script: ir::ScriptKindIr::Super,
                    ..Default::default()
                })],
            });
            return;
        }
        let content = self.anchors.footnotes.get(&loc).cloned().unwrap_or_default();
        self.report.footnotes_count += 1;
        out.push(InlineNode::Footnote {
            id,
            referenced: false,
            number_text: if number_text.is_empty() {
                id.to_string()
            } else {
                number_text
            },
            content,
        });
    }
}
