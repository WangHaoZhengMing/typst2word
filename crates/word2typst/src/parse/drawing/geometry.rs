//! DrawingML transforms (`xfrm`), custom paths (`custGeom`), and preset geometries (`prstGeom`).

use roxmltree::Node;

use crate::core::units::emu_to_pt;
use crate::ir::drawing::{CustomPath, GroupTransform, PathCmd, ShapeTransform};
use crate::ooxml::xml::{attr, child, parse_attr_bool};

pub fn parse_group_transform(xfrm: Node<'_, '_>, is_root: bool) -> GroupTransform {
    let off = child(xfrm, "off");
    let ext = child(xfrm, "ext");
    let ch_off = child(xfrm, "chOff");
    let ch_ext = child(xfrm, "chExt");

    let x = if is_root {
        0.0
    } else {
        off.and_then(|n| attr(n, "x")).and_then(emu_to_pt).unwrap_or(0.0)
    };
    let y = if is_root {
        0.0
    } else {
        off.and_then(|n| attr(n, "y")).and_then(emu_to_pt).unwrap_or(0.0)
    };
    let cx = ext.and_then(|n| attr(n, "cx")).and_then(emu_to_pt).unwrap_or(0.0);
    let cy = ext.and_then(|n| attr(n, "cy")).and_then(emu_to_pt).unwrap_or(0.0);
    let ch_x = ch_off.and_then(|n| attr(n, "x")).and_then(emu_to_pt).unwrap_or(0.0);
    let ch_y = ch_off.and_then(|n| attr(n, "y")).and_then(emu_to_pt).unwrap_or(0.0);
    let ch_cx = ch_ext.and_then(|n| attr(n, "cx")).and_then(emu_to_pt).unwrap_or(cx);
    let ch_cy = ch_ext.and_then(|n| attr(n, "cy")).and_then(emu_to_pt).unwrap_or(cy);

    GroupTransform {
        x,
        y,
        cx,
        cy,
        ch_x,
        ch_y,
        ch_cx,
        ch_cy,
        rot_deg: read_rot_deg(xfrm),
        flip_h: parse_attr_bool(xfrm, "flipH"),
        flip_v: parse_attr_bool(xfrm, "flipV"),
    }
}

pub fn parse_shape_transform(xfrm: Option<Node<'_, '_>>, is_root: bool) -> ShapeTransform {
    let Some(xf) = xfrm else {
        return ShapeTransform::default();
    };
    let x = if is_root {
        0.0
    } else {
        child(xf, "off")
            .and_then(|n| attr(n, "x"))
            .and_then(emu_to_pt)
            .unwrap_or(0.0)
    };
    let y = if is_root {
        0.0
    } else {
        child(xf, "off")
            .and_then(|n| attr(n, "y"))
            .and_then(emu_to_pt)
            .unwrap_or(0.0)
    };
    let w = child(xf, "ext")
        .and_then(|n| attr(n, "cx"))
        .and_then(emu_to_pt)
        .unwrap_or(0.0);
    let h = child(xf, "ext")
        .and_then(|n| attr(n, "cy"))
        .and_then(emu_to_pt)
        .unwrap_or(0.0);

    ShapeTransform {
        x,
        y,
        w,
        h,
        rot_deg: read_rot_deg(xf),
        flip_h: parse_attr_bool(xf, "flipH"),
        flip_v: parse_attr_bool(xf, "flipV"),
    }
}

fn read_rot_deg(xfrm: Node<'_, '_>) -> f32 {
    attr(xfrm, "rot")
        .and_then(|v| v.parse::<f32>().ok())
        .map(|r| r / 60000.0)
        .unwrap_or(0.0)
}

pub fn parse_prst_geom(prst: Node<'_, '_>) -> (String, Option<f32>) {
    let kind = attr(prst, "prst").unwrap_or("rect").to_string();
    let adj = child(prst, "avLst")
        .and_then(|av| child(av, "gd"))
        .and_then(|gd| attr(gd, "fmla"))
        .and_then(|f| f.strip_prefix("val "))
        .and_then(|v| v.trim().parse::<f32>().ok());
    (kind, adj)
}

pub fn parse_cust_geom(cust: Node<'_, '_>, shape_w: f32, shape_h: f32) -> Vec<CustomPath> {
    let Some(path_lst) = child(cust, "pathLst") else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for path in path_lst
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "path")
    {
        let pw = attr(path, "w").and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
        let ph = attr(path, "h").and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
        let sx = axis_scale(pw, shape_w);
        let sy = axis_scale(ph, shape_h);

        let mut commands = Vec::new();
        let mut cur_x = 0.0f32;
        let mut cur_y = 0.0f32;

        for cmd in path.children().filter(|n| n.is_element()) {
            match cmd.tag_name().name() {
                "moveTo" => {
                    if let Some((px, py)) = read_pt(cmd, sx, sy) {
                        commands.push(PathCmd::MoveTo(px, py));
                        cur_x = px;
                        cur_y = py;
                    }
                }
                "lnTo" => {
                    if let Some((px, py)) = read_pt(cmd, sx, sy) {
                        commands.push(PathCmd::LineTo(px, py));
                        cur_x = px;
                        cur_y = py;
                    }
                }
                "cubicBezTo" => {
                    let pts: Vec<(f32, f32)> = cmd
                        .children()
                        .filter(|n| n.is_element() && n.tag_name().name() == "pt")
                        .filter_map(|p| parse_pt_node(p, sx, sy))
                        .collect();
                    if pts.len() == 3 {
                        commands.push(PathCmd::CubicTo(pts[0], pts[1], pts[2]));
                        cur_x = pts[2].0;
                        cur_y = pts[2].1;
                    }
                }
                "quadBezTo" => {
                    let pts: Vec<(f32, f32)> = cmd
                        .children()
                        .filter(|n| n.is_element() && n.tag_name().name() == "pt")
                        .filter_map(|p| parse_pt_node(p, sx, sy))
                        .collect();
                    if pts.len() == 2 {
                        commands.push(PathCmd::QuadTo(pts[0], pts[1]));
                        cur_x = pts[1].0;
                        cur_y = pts[1].1;
                    }
                }
                "arcTo" => {
                    let wr = attr(cmd, "wR")
                        .and_then(|v| v.parse::<f32>().ok())
                        .unwrap_or(0.0)
                        * sx;
                    let hr = attr(cmd, "hR")
                        .and_then(|v| v.parse::<f32>().ok())
                        .unwrap_or(0.0)
                        * sy;
                    let st_deg = attr(cmd, "stAng")
                        .and_then(|v| v.parse::<f32>().ok())
                        .unwrap_or(0.0)
                        / 60000.0;
                    let sw_deg = attr(cmd, "swAng")
                        .and_then(|v| v.parse::<f32>().ok())
                        .unwrap_or(0.0)
                        / 60000.0;
                    if wr > 0.0 && hr > 0.0 {
                        let st = st_deg.to_radians();
                        let en = (st_deg + sw_deg).to_radians();
                        let cx = cur_x - wr * st.cos();
                        let cy = cur_y - hr * st.sin();
                        let end_x = cx + wr * en.cos();
                        let end_y = cy + hr * en.sin();
                        commands.push(PathCmd::ArcTo {
                            rx: wr,
                            ry: hr,
                            large_arc: sw_deg.abs() > 180.0,
                            sweep: sw_deg >= 0.0,
                            end_x,
                            end_y,
                        });
                        cur_x = end_x;
                        cur_y = end_y;
                    }
                }
                "close" => commands.push(PathCmd::Close),
                _ => {}
            }
        }

        if commands.is_empty() {
            continue;
        }

        let fill_none = attr(path, "fill") == Some("none");
        let stroke_disabled =
            attr(path, "stroke") == Some("0") || attr(path, "stroke") == Some("false");

        out.push(CustomPath {
            commands,
            fill_none,
            stroke_disabled,
        });
    }

    out
}

fn axis_scale(path_dim: f32, shape_dim: f32) -> f32 {
    if path_dim > 0.0 && shape_dim > 0.0 {
        shape_dim / path_dim
    } else if path_dim > 0.0 {
        1.0
    } else {
        1.0 / 12700.0
    }
}

fn read_pt(cmd: Node<'_, '_>, sx: f32, sy: f32) -> Option<(f32, f32)> {
    let pt = child(cmd, "pt")?;
    parse_pt_node(pt, sx, sy)
}

fn parse_pt_node(pt: Node<'_, '_>, sx: f32, sy: f32) -> Option<(f32, f32)> {
    let x = attr(pt, "x")?.parse::<f32>().ok()? * sx;
    let y = attr(pt, "y")?.parse::<f32>().ok()? * sy;
    Some((x, y))
}
