//! Embedded `<w:drawing>` / `<w:pict>` router: SmartArt, Charts, DrawingML vectors, TextBoxes, Images.

use std::collections::HashMap;

use roxmltree::Node;

use crate::core::units::{emu_to_pt, round2};
use crate::ir::{Block, FallbackKind, FallbackObject, Inline};
use crate::ooxml::xml::{attr, child, extract_paragraphs_as_lines};
use crate::ooxml::{DocxPackage, Relationship};

use super::context::ParseContext;
use super::drawing::parse_drawing_scene;

pub fn parse_drawing_or_pict(
    node: Node<'_, '_>,
    rels: &HashMap<String, Relationship>,
    ctx: &mut ParseContext<'_>,
    inlines: &mut Vec<Inline>,
    extra_blocks: &mut Vec<Block>,
) {
    // 1. SmartArt diagram (`<dgm:relIds r:dm="rId..."/>`)
    if let Some(rel_ids) = node
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "relIds")
        && let Some(dm_rid) = attr(rel_ids, "dm")
        && let Some(rel) = rels.get(dm_rid)
    {
        let items = extract_smartart_texts(ctx.pkg, &rel.target);
        let obj = FallbackObject {
            id: ctx.next_fallback_id(),
            object_type: FallbackKind::SmartArt,
            title: items.first().cloned(),
            extracted_text: items,
            data_preview: None,
            suggestion: "SmartArt diagram: reconstruct with CeTZ / grid / block cards in Typst."
                .to_string(),
        };
        let registered = ctx.register_fallback(obj);
        extra_blocks.push(Block::Fallback(registered));
        return;
    }

    // 2. Embedded Chart (`<c:chart r:id="rId..."/>`)
    if let Some(chart_node) = node
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "chart")
        && let Some(rid) = attr(chart_node, "id")
        && let Some(rel) = rels.get(rid)
    {
        let (title, lines, preview) = extract_chart_summary(ctx.pkg, &rel.target);
        let obj = FallbackObject {
            id: ctx.next_fallback_id(),
            object_type: FallbackKind::Chart,
            title,
            extracted_text: lines,
            data_preview: preview,
            suggestion:
                "Embedded Office Chart: redraw using Lilaq / CeTZ-plot with extracted series data."
                    .to_string(),
        };
        let registered = ctx.register_fallback(obj);
        extra_blocks.push(Block::Fallback(registered));
        return;
    }

    // 3. DrawingML Vector Shapes / Groups (`<wps:wsp>`, `<wpg:wgp>`, `<wpc:wpc>`) -> DrawingScene IR
    if let Some(scene) = parse_drawing_scene(node, ctx.pkg, rels, ctx.resolver) {
        let width_pt = round2(scene.viewbox_width());
        let height_pt = round2(scene.viewbox_height());
        let alt = if scene.extracted_labels.is_empty() {
            read_doc_pr_alt(node)
        } else {
            Some(truncate_str(&scene.extracted_labels.join(" / "), 80))
        };
        let asset_path = ctx.register_drawing_scene(scene);
        inlines.push(Inline::Image {
            asset_path,
            typst_supported: true,
            width_pt: Some(width_pt),
            height_pt: Some(height_pt),
            alt,
        });
        return;
    }

    // 4. Bare TextBox without DrawingML shape geometry (`<w:txbxContent>`)
    if let Some(txbx) = node
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "txbxContent")
    {
        let lines = extract_paragraphs_as_lines(txbx);
        if !lines.is_empty() {
            let obj = FallbackObject {
                id: ctx.next_fallback_id(),
                object_type: FallbackKind::Textbox,
                title: lines.first().map(|s| truncate_str(s, 48)),
                extracted_text: lines,
                data_preview: None,
                suggestion:
                    "Floating/anchored TextBox: convert to #block / #rect / #place in Typst."
                        .to_string(),
            };
            let registered = ctx.register_fallback(obj);
            extra_blocks.push(Block::Fallback(registered));
            return;
        }
    }

    // 5. Embedded Image: prefer native `<asvg:svgBlip r:embed="..."/>` over raster `<a:blip>`,
    //    unless the embedded SVG contains `<foreignObject`.
    let svg_blip_rid = node
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "svgBlip")
        .and_then(|n| attr(n, "embed").or_else(|| attr(n, "link")))
        .filter(|rid| {
            rels.get(*rid)
                .and_then(|rel| ctx.pkg.read_text(&rel.target))
                .map(|svg| !svg.contains("<foreignObject"))
                .unwrap_or(false)
        });

    let img_rid = svg_blip_rid
        .or_else(|| {
            node.descendants()
                .find(|n| n.is_element() && n.tag_name().name() == "blip")
                .and_then(|n| attr(n, "embed").or_else(|| attr(n, "link")))
        })
        .or_else(|| {
            node.descendants()
                .find(|n| n.is_element() && n.tag_name().name() == "imagedata")
                .and_then(|n| attr(n, "id"))
        });

    if let Some(rid) = img_rid
        && let Some(rel) = rels.get(rid)
        && !rel.external
        && let Some((asset_path, typst_supported)) = ctx.register_asset(&rel.target)
    {
        let extent = node
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "extent");
        let width_pt = extent
            .and_then(|e| attr(e, "cx"))
            .and_then(emu_to_pt)
            .map(round2);
        let height_pt = extent
            .and_then(|e| attr(e, "cy"))
            .and_then(emu_to_pt)
            .map(round2);
        let alt = read_doc_pr_alt(node);

        inlines.push(Inline::Image {
            asset_path,
            typst_supported,
            width_pt,
            height_pt,
            alt,
        });
        return;
    }

    // 6. Generic DrawingML Shape with text
    let shape_texts: Vec<String> = node
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "t")
        .filter_map(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if !shape_texts.is_empty() {
        let obj = FallbackObject {
            id: ctx.next_fallback_id(),
            object_type: FallbackKind::Shape,
            title: shape_texts.first().map(|s| truncate_str(s, 48)),
            extracted_text: shape_texts,
            data_preview: None,
            suggestion:
                "DrawingML shape/group: inspect original layout and redraw with #rect / CeTZ."
                    .to_string(),
        };
        let registered = ctx.register_fallback(obj);
        extra_blocks.push(Block::Fallback(registered));
    }
}

fn read_doc_pr_alt(node: Node<'_, '_>) -> Option<String> {
    node.descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "docPr")
        .and_then(|d| {
            attr(d, "descr")
                .or_else(|| attr(d, "title"))
                .or_else(|| attr(d, "name"))
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn extract_smartart_texts(pkg: &DocxPackage, part_path: &str) -> Vec<String> {
    let Some(xml) = pkg.read_text(part_path) else {
        return Vec::new();
    };
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for pt in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "pt")
    {
        let text: String = pt
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "t")
            .filter_map(|n| n.text())
            .collect();
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn extract_chart_summary(
    pkg: &DocxPackage,
    part_path: &str,
) -> (Option<String>, Vec<String>, Option<String>) {
    let Some(xml) = pkg.read_text(part_path) else {
        return (None, Vec::new(), None);
    };
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return (None, Vec::new(), None);
    };

    let title = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "title")
        .map(|t| {
            t.descendants()
                .filter(|n| n.is_element() && n.tag_name().name() == "t")
                .filter_map(|n| n.text())
                .collect::<String>()
        })
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut lines = Vec::new();
    let mut preview_rows = Vec::new();

    for (idx, ser) in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "ser")
        .enumerate()
    {
        let ser_name = child(ser, "tx")
            .and_then(|tx| {
                tx.descendants()
                    .find(|n| n.is_element() && n.tag_name().name() == "v")
                    .and_then(|v| v.text())
            })
            .unwrap_or("")
            .trim()
            .to_string();
        let label = if ser_name.is_empty() {
            format!("Series {}", idx + 1)
        } else {
            ser_name
        };

        let cats: Vec<String> = child(ser, "cat")
            .map(|c| {
                c.descendants()
                    .filter(|n| n.is_element() && n.tag_name().name() == "v")
                    .filter_map(|v| v.text())
                    .map(|s| s.trim().to_string())
                    .collect()
            })
            .unwrap_or_default();

        let vals: Vec<String> = child(ser, "val")
            .or_else(|| child(ser, "yVal"))
            .map(|c| {
                c.descendants()
                    .filter(|n| n.is_element() && n.tag_name().name() == "v")
                    .filter_map(|v| v.text())
                    .map(|s| s.trim().to_string())
                    .collect()
            })
            .unwrap_or_default();

        if idx == 0 && !cats.is_empty() {
            preview_rows.push(format!("Categories: [{}]", cats.join(", ")));
        }
        lines.push(format!("{label}: {} points", vals.len()));
        if !vals.is_empty() {
            preview_rows.push(format!("{label}: [{}]", vals.join(", ")));
        }
    }

    let preview = if preview_rows.is_empty() {
        None
    } else {
        Some(preview_rows.join("\n"))
    };
    (title, lines, preview)
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let prefix: String = s.chars().take(max_chars).collect();
        format!("{prefix}…")
    }
}
