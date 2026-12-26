//! DrawingML (`<wps:wsp>`, `<wpg:wgp>`, `<wpc:wpc>`) -> `ir::drawing::DrawingScene` parser.

pub mod geometry;
pub mod paint;
pub mod text;

use std::collections::HashMap;

use roxmltree::Node;

use crate::core::units::emu_to_pt;
use crate::ir::drawing::{DrawingNode, DrawingScene, EmbeddedImageNode, ShapeGeometry, ShapeNode};
use crate::ooxml::xml::{attr, child};
use crate::ooxml::{DocxPackage, Relationship, StyleResolver};

use self::geometry::{
    parse_cust_geom, parse_group_transform, parse_prst_geom, parse_shape_transform,
};
use self::paint::{parse_fill, parse_stroke};
use self::text::parse_shape_text;

struct SceneParser<'a> {
    pkg: &'a DocxPackage,
    rels: &'a HashMap<String, Relationship>,
    resolver: &'a StyleResolver,
    labels: Vec<String>,
    has_geometry: bool,
}

/// Attempt to parse a `<w:drawing>` containing DrawingML vector shapes/groups into a `DrawingScene`.
/// Returns `None` if the drawing has no vector shapes (e.g., it's a pure raster `<pic:pic>`).
pub fn parse_drawing_scene(
    drawing_node: Node<'_, '_>,
    pkg: &DocxPackage,
    rels: &HashMap<String, Relationship>,
    resolver: &StyleResolver,
) -> Option<DrawingScene> {
    let graphic_data = drawing_node
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "graphicData")?;

    let root_vec = graphic_data
        .children()
        .find(|n| n.is_element() && matches!(n.tag_name().name(), "wsp" | "wgp" | "wpc"))?;

    let extent = drawing_node
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "extent");
    let mut width_pt = extent
        .and_then(|e| attr(e, "cx"))
        .and_then(emu_to_pt)
        .unwrap_or(0.0);
    let mut height_pt = extent
        .and_then(|e| attr(e, "cy"))
        .and_then(emu_to_pt)
        .unwrap_or(0.0);

    if (width_pt <= 0.0 || height_pt <= 0.0)
        && let Some(ext) = root_vec
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "ext")
    {
        if width_pt <= 0.0 {
            width_pt = attr(ext, "cx").and_then(emu_to_pt).unwrap_or(100.0);
        }
        if height_pt <= 0.0 {
            height_pt = attr(ext, "cy").and_then(emu_to_pt).unwrap_or(40.0);
        }
    }

    let width_pt = width_pt.max(1.0);
    let height_pt = height_pt.max(1.0);

    let eff = drawing_node
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "effectExtent");
    let pad_l = eff
        .and_then(|e| attr(e, "l"))
        .and_then(emu_to_pt)
        .unwrap_or(2.0)
        .clamp(1.5, 16.0);
    let pad_t = eff
        .and_then(|e| attr(e, "t"))
        .and_then(emu_to_pt)
        .unwrap_or(2.0)
        .clamp(1.5, 16.0);
    let pad_r = eff
        .and_then(|e| attr(e, "r"))
        .and_then(emu_to_pt)
        .unwrap_or(2.0)
        .clamp(1.5, 16.0);
    let pad_b = eff
        .and_then(|e| attr(e, "b"))
        .and_then(emu_to_pt)
        .unwrap_or(2.0)
        .clamp(1.5, 16.0);

    let mut parser = SceneParser {
        pkg,
        rels,
        resolver,
        labels: Vec::new(),
        has_geometry: false,
    };

    let mut nodes = Vec::new();
    match root_vec.tag_name().name() {
        "wsp" => {
            if let Some(shape) = parser.parse_shape(root_vec, true) {
                nodes.push(DrawingNode::Shape(shape));
            }
        }
        "wgp" => {
            nodes.push(parser.parse_group(root_vec, true));
        }
        "wpc" => {
            for c in root_vec.children().filter(|n| n.is_element()) {
                match c.tag_name().name() {
                    "wsp" => {
                        if let Some(shape) = parser.parse_shape(c, false) {
                            nodes.push(DrawingNode::Shape(shape));
                        }
                    }
                    "wgp" => nodes.push(parser.parse_group(c, false)),
                    "pic" => {
                        if let Some(img) = parser.parse_pic_in_group(c) {
                            nodes.push(DrawingNode::Image(img));
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => return None,
    }

    if !parser.has_geometry && parser.labels.is_empty() {
        return None;
    }

    Some(DrawingScene {
        width_pt,
        height_pt,
        pad_l,
        pad_t,
        pad_r,
        pad_b,
        nodes,
        extracted_labels: parser.labels,
        has_geometry: parser.has_geometry,
    })
}

impl<'a> SceneParser<'a> {
    fn parse_group(&mut self, grp: Node<'_, '_>, is_root: bool) -> DrawingNode {
        let transform = child(grp, "grpSpPr")
            .and_then(|p| child(p, "xfrm"))
            .map(|x| parse_group_transform(x, is_root))
            .unwrap_or_default();

        let mut children = Vec::new();
        for c in grp.children().filter(|n| n.is_element()) {
            match c.tag_name().name() {
                "wsp" | "sp" | "cxnSp" => {
                    if let Some(shape) = self.parse_shape(c, false) {
                        children.push(DrawingNode::Shape(shape));
                    }
                }
                "wgp" | "grpSp" => children.push(self.parse_group(c, false)),
                "pic" => {
                    if let Some(img) = self.parse_pic_in_group(c) {
                        children.push(DrawingNode::Image(img));
                    }
                }
                _ => {}
            }
        }

        DrawingNode::Group {
            transform,
            children,
        }
    }

    fn parse_shape(&mut self, wsp: Node<'_, '_>, is_root: bool) -> Option<ShapeNode> {
        let sp_pr = child(wsp, "spPr")?;
        let is_txbox = child(wsp, "cNvSpPr")
            .and_then(|n| attr(n, "txBox"))
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        let transform = parse_shape_transform(child(sp_pr, "xfrm"), is_root);
        let fill = parse_fill(sp_pr, wsp, self.resolver);
        let stroke = parse_stroke(sp_pr, wsp, self.resolver);

        let geometry = if let Some(cust) = child(sp_pr, "custGeom") {
            self.has_geometry = true;
            Some(ShapeGeometry::CustomPaths(parse_cust_geom(
                cust,
                transform.w,
                transform.h,
            )))
        } else if let Some(prst) = child(sp_pr, "prstGeom") {
            self.has_geometry = true;
            let (kind, adj) = parse_prst_geom(prst);
            Some(ShapeGeometry::Preset { kind, adj })
        } else {
            None
        };

        let text_box = parse_shape_text(
            wsp,
            is_txbox,
            self.resolver,
            &mut self.labels,
        );

        Some(ShapeNode {
            transform,
            fill,
            stroke,
            geometry,
            text_box,
        })
    }

    fn parse_pic_in_group(&mut self, pic: Node<'_, '_>) -> Option<EmbeddedImageNode> {
        let sp_pr = child(pic, "spPr");
        let xfrm = sp_pr.and_then(|p| child(p, "xfrm"));
        let x_pt = xfrm
            .and_then(|n| child(n, "off"))
            .and_then(|n| attr(n, "x"))
            .and_then(emu_to_pt)
            .unwrap_or(0.0);
        let y_pt = xfrm
            .and_then(|n| child(n, "off"))
            .and_then(|n| attr(n, "y"))
            .and_then(emu_to_pt)
            .unwrap_or(0.0);
        let w_pt = xfrm
            .and_then(|n| child(n, "ext"))
            .and_then(|n| attr(n, "cx"))
            .and_then(emu_to_pt)
            .unwrap_or(0.0);
        let h_pt = xfrm
            .and_then(|n| child(n, "ext"))
            .and_then(|n| attr(n, "cy"))
            .and_then(emu_to_pt)
            .unwrap_or(0.0);

        if w_pt <= 0.0 || h_pt <= 0.0 {
            return None;
        }

        let rid = pic
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "svgBlip")
            .and_then(|n| attr(n, "embed"))
            .or_else(|| {
                pic.descendants()
                    .find(|n| n.is_element() && n.tag_name().name() == "blip")
                    .and_then(|n| attr(n, "embed"))
            })?;

        let rel = self.rels.get(rid)?;
        let bytes = self.pkg.read_bytes(&rel.target)?.to_vec();
        let ext = rel
            .target
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let mime = match ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "svg" => "image/svg+xml",
            "webp" => "image/webp",
            _ => return None,
        }
        .to_string();

        self.has_geometry = true;
        Some(EmbeddedImageNode {
            x_pt,
            y_pt,
            w_pt,
            h_pt,
            mime,
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;
    use crate::ir::drawing::{FillStyle, PathCmd, ShapeGeometry};

    fn dummy_pkg() -> DocxPackage {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut z = ZipWriter::new(&mut cursor);
            z.start_file("word/document.xml", SimpleFileOptions::default())
                .unwrap();
            z.write_all(b"<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body/></w:document>")
                .unwrap();
            z.finish().unwrap();
        }
        DocxPackage::open_bytes(&cursor.into_inner()).unwrap()
    }

    #[test]
    fn parses_round_rect_shape_into_scene_ir() {
        let xml = r#"
        <w:drawing xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
                   xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
                   xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
                   xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">
          <wp:inline>
            <wp:extent cx="2540000" cy="635000"/>
            <a:graphic>
              <a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">
                <wps:wsp>
                  <wps:spPr>
                    <a:xfrm><a:off x="0" y="0"/><a:ext cx="2540000" cy="635000"/></a:xfrm>
                    <a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 15000"/></a:avLst></a:prstGeom>
                    <a:solidFill><a:srgbClr val="E3F2FD"/></a:solidFill>
                    <a:ln w="19050"><a:solidFill><a:srgbClr val="1E88E5"/></a:solidFill></a:ln>
                  </wps:spPr>
                  <wps:txbx>
                    <w:txbxContent><w:p><w:r><w:t>Scene IR</w:t></w:r></w:p></w:txbxContent>
                  </wps:txbx>
                </wps:wsp>
              </a:graphicData>
            </a:graphic>
          </wp:inline>
        </w:drawing>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let pkg = dummy_pkg();
        let rels = HashMap::new();
        let resolver = StyleResolver::default();
        let scene = parse_drawing_scene(doc.root_element(), &pkg, &rels, &resolver).unwrap();
        assert_eq!(scene.extracted_labels, vec!["Scene IR"]);
        assert!(matches!(
            scene.nodes.as_slice(),
            [DrawingNode::Shape(ShapeNode {
                fill: FillStyle::Solid { color, .. },
                geometry: Some(ShapeGeometry::Preset { kind, adj: Some(a) }),
                ..
            })] if color == "#E3F2FD" && kind == "roundRect" && (*a - 15000.0).abs() < 0.1
        ));
    }

    #[test]
    fn parses_custom_path_group_with_arrow() {
        let xml = r#"
        <w:drawing xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
                   xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
                   xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
                   xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"
                   xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">
          <wp:inline>
            <wp:extent cx="1270000" cy="635000"/>
            <a:graphic>
              <a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup">
                <wpg:wgp>
                  <wps:wsp>
                    <wps:spPr>
                      <a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="254000"/></a:xfrm>
                      <a:custGeom>
                        <a:pathLst>
                          <a:path w="100" h="20">
                            <a:moveTo><a:pt x="0" y="10"/></a:moveTo>
                            <a:lnTo><a:pt x="100" y="10"/></a:lnTo>
                          </a:path>
                        </a:pathLst>
                      </a:custGeom>
                      <a:ln w="12700">
                        <a:solidFill><a:srgbClr val="333333"/></a:solidFill>
                        <a:tailEnd type="triangle" w="med" len="med"/>
                      </a:ln>
                    </wps:spPr>
                  </wps:wsp>
                </wpg:wgp>
              </a:graphicData>
            </a:graphic>
          </wp:inline>
        </w:drawing>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let pkg = dummy_pkg();
        let rels = HashMap::new();
        let resolver = StyleResolver::default();
        let scene = parse_drawing_scene(doc.root_element(), &pkg, &rels, &resolver).unwrap();
        if let [DrawingNode::Group { children, .. }] = scene.nodes.as_slice()
            && let [DrawingNode::Shape(shape)] = children.as_slice()
        {
            assert!(shape.stroke.as_ref().and_then(|s| s.tail.as_ref()).is_some());
            if let Some(ShapeGeometry::CustomPaths(paths)) = &shape.geometry {
                assert!(matches!(
                    paths[0].commands.as_slice(),
                    [PathCmd::MoveTo(..), PathCmd::LineTo(..)]
                ));
            } else {
                panic!("expected CustomPaths");
            }
        } else {
            panic!("expected Group containing Shape");
        }
    }
}
