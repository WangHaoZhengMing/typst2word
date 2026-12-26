//! Pure OMML (`<m:oMath>` / `<m:oMathPara>`) XML -> `ir::math::MathNode` AST parser.
//!
//! Zero Typst syntax formatting happens here.

use roxmltree::Node;

use crate::ir::math::{BarPos, FractionKind, MathNode, MathRunStyle, MathScriptStyle};
use crate::ooxml::xml::{attr, child, parse_attr_bool};

pub fn parse_omml(node: Node<'_, '_>) -> MathNode {
    match node.tag_name().name() {
        "oMathParaPr" | "rPr" | "fPr" | "radPr" | "sSupPr" | "sSubPr" | "sSubSupPr"
        | "sPrePr" | "naryPr" | "dPr" | "mPr" | "accPr" | "barPr" | "groupChrPr"
        | "limLowPr" | "limUppPr" | "funcPr" | "eqArrPr" | "boxPr" | "borderBoxPr"
        | "phantPr" | "ctrlPr" | "argPr" => MathNode::Seq(Vec::new()),

        "oMathPara" => {
            let rows: Vec<MathNode> = node
                .children()
                .filter(|c| c.is_element() && c.tag_name().name() == "oMath")
                .map(parse_seq)
                .filter(|n| !n.is_empty())
                .collect();
            if rows.len() == 1 {
                rows.into_iter().next().unwrap_or_default()
            } else {
                MathNode::EqArray { rows }
            }
        }

        "oMath" | "e" | "num" | "den" | "sub" | "sup" | "deg" | "lim" | "fName" | "box"
        | "borderBox" | "phant" => parse_seq(node),

        "r" => parse_math_run(node),

        "f" => {
            let num = child_ast(node, "num");
            let den = child_ast(node, "den");
            let kind = match child(node, "fPr")
                .and_then(|p| child(p, "type"))
                .and_then(|t| attr(t, "val"))
                .unwrap_or("bar")
            {
                "noBar" => FractionKind::NoBar,
                "lin" | "skw" => FractionKind::Linear,
                _ => FractionKind::Bar,
            };
            MathNode::Fraction {
                num: Box::new(num),
                den: Box::new(den),
                kind,
            }
        }

        "rad" => {
            let deg = child_ast(node, "deg");
            let body = child_ast(node, "e");
            let deg_hide = child(node, "radPr")
                .and_then(|p| child(p, "degHide"))
                .map(|d| parse_attr_bool(d, "val"))
                .unwrap_or(false);
            let degree = if deg_hide || deg.is_empty() {
                None
            } else {
                Some(Box::new(deg))
            };
            MathNode::Radical {
                degree,
                body: Box::new(body),
            }
        }

        "sSup" => MathNode::Script {
            base: Box::new(child_ast(node, "e")),
            sub: None,
            sup: Some(Box::new(child_ast(node, "sup"))),
        },
        "sSub" => MathNode::Script {
            base: Box::new(child_ast(node, "e")),
            sub: Some(Box::new(child_ast(node, "sub"))),
            sup: None,
        },
        "sSubSup" => MathNode::Script {
            base: Box::new(child_ast(node, "e")),
            sub: Some(Box::new(child_ast(node, "sub"))),
            sup: Some(Box::new(child_ast(node, "sup"))),
        },
        "sPre" => {
            let sub_node = child_ast(node, "sub");
            let sup_node = child_ast(node, "sup");
            MathNode::PreScript {
                base: Box::new(child_ast(node, "e")),
                sub: (!sub_node.is_empty()).then(|| Box::new(sub_node)),
                sup: (!sup_node.is_empty()).then(|| Box::new(sup_node)),
            }
        }

        "nary" => {
            let op = child(node, "naryPr")
                .and_then(|p| child(p, "chr"))
                .and_then(|c| attr(c, "val"))
                .unwrap_or("∫")
                .to_string();
            let sub_node = child_ast(node, "sub");
            let sup_node = child_ast(node, "sup");
            MathNode::Nary {
                op,
                sub: (!sub_node.is_empty()).then(|| Box::new(sub_node)),
                sup: (!sup_node.is_empty()).then(|| Box::new(sup_node)),
                body: Box::new(child_ast(node, "e")),
            }
        }

        "d" => {
            let pr = child(node, "dPr");
            let open = pr
                .and_then(|p| child(p, "begChr"))
                .and_then(|c| attr(c, "val"))
                .unwrap_or("(")
                .to_string();
            let close = pr
                .and_then(|p| child(p, "endChr"))
                .and_then(|c| attr(c, "val"))
                .unwrap_or(")")
                .to_string();
            let sep = pr
                .and_then(|p| child(p, "sepChr"))
                .and_then(|c| attr(c, "val"))
                .unwrap_or("|")
                .to_string();
            let items: Vec<MathNode> = node
                .children()
                .filter(|c| c.is_element() && c.tag_name().name() == "e")
                .map(parse_seq)
                .collect();
            MathNode::Delimited {
                open,
                close,
                sep,
                items,
            }
        }

        "m" => {
            let rows: Vec<Vec<MathNode>> = node
                .children()
                .filter(|c| c.is_element() && c.tag_name().name() == "mr")
                .map(|mr| {
                    mr.children()
                        .filter(|e| e.is_element() && e.tag_name().name() == "e")
                        .map(parse_seq)
                        .collect()
                })
                .collect();
            MathNode::Matrix { rows }
        }

        "eqArr" => {
            let rows: Vec<MathNode> = node
                .children()
                .filter(|c| c.is_element() && c.tag_name().name() == "e")
                .map(parse_seq)
                .filter(|n| !n.is_empty())
                .collect();
            MathNode::EqArray { rows }
        }

        "acc" => {
            let mark = child(node, "accPr")
                .and_then(|p| child(p, "chr"))
                .and_then(|c| attr(c, "val"))
                .unwrap_or("\u{0302}")
                .to_string();
            MathNode::Accent {
                mark,
                body: Box::new(child_ast(node, "e")),
            }
        }

        "bar" => {
            let pos = match child(node, "barPr")
                .and_then(|p| child(p, "pos"))
                .and_then(|v| attr(v, "val"))
                .unwrap_or("top")
            {
                "bot" => BarPos::Bottom,
                _ => BarPos::Top,
            };
            MathNode::Bar {
                pos,
                body: Box::new(child_ast(node, "e")),
            }
        }

        "groupChr" => {
            let pos = match child(node, "groupChrPr")
                .and_then(|p| child(p, "pos"))
                .and_then(|v| attr(v, "val"))
                .unwrap_or("bot")
            {
                "top" => BarPos::Top,
                _ => BarPos::Bottom,
            };
            MathNode::GroupChr {
                pos,
                body: Box::new(child_ast(node, "e")),
            }
        }

        "limLow" => MathNode::Limit {
            pos: BarPos::Bottom,
            base: Box::new(child_ast(node, "e")),
            limit: Box::new(child_ast(node, "lim")),
        },
        "limUpp" => MathNode::Limit {
            pos: BarPos::Top,
            base: Box::new(child_ast(node, "e")),
            limit: Box::new(child_ast(node, "lim")),
        },

        "func" => MathNode::Func {
            name: Box::new(child_ast(node, "fName")),
            body: Box::new(child_ast(node, "e")),
        },

        _ => parse_seq(node),
    }
}

fn parse_seq(node: Node<'_, '_>) -> MathNode {
    let mut items = Vec::new();
    for c in node.children().filter(|n| n.is_element()) {
        let ast = parse_omml(c);
        if !ast.is_empty() {
            items.push(ast);
        }
    }
    if items.len() == 1 {
        items.into_iter().next().unwrap_or_default()
    } else {
        MathNode::Seq(items)
    }
}

fn child_ast(node: Node<'_, '_>, name: &str) -> MathNode {
    child(node, name).map(parse_seq).unwrap_or_default()
}

fn parse_math_run(node: Node<'_, '_>) -> MathNode {
    let text: String = node
        .children()
        .filter(|c| c.is_element() && c.tag_name().name() == "t")
        .filter_map(|t| t.text())
        .collect();

    if text.is_empty() {
        return MathNode::Seq(Vec::new());
    }

    let rpr = child(node, "rPr");
    let normal = rpr.and_then(|p| child(p, "nor")).is_some();
    let style = rpr
        .and_then(|p| child(p, "sty"))
        .and_then(|s| attr(s, "val"))
        .and_then(|v| match v {
            "p" => Some(MathRunStyle::Plain),
            "b" => Some(MathRunStyle::Bold),
            "i" => Some(MathRunStyle::Italic),
            "bi" => Some(MathRunStyle::BoldItalic),
            _ => None,
        });
    let script = rpr
        .and_then(|p| child(p, "scr"))
        .and_then(|s| attr(s, "val"))
        .and_then(|v| match v {
            "double-struck" => Some(MathScriptStyle::DoubleStruck),
            "script" => Some(MathScriptStyle::Script),
            "fraktur" => Some(MathScriptStyle::Fraktur),
            "monospace" => Some(MathScriptStyle::Monospace),
            "sans-serif" => Some(MathScriptStyle::SansSerif),
            _ => None,
        });

    MathNode::Run {
        text,
        normal,
        style,
        script,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fraction_radical_and_cases_to_pure_ast() {
        let xml = r#"
        <m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">
          <m:d>
            <m:dPr><m:begChr m:val="{"/><m:endChr m:val=""/></m:dPr>
            <m:e>
              <m:eqArr>
                <m:e><m:f><m:num><m:r><m:t>x</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f></m:e>
                <m:e><m:rad><m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e><m:r><m:t>y</m:t></m:r></m:e></m:rad></m:e>
              </m:eqArr>
            </m:e>
          </m:d>
        </m:oMath>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let ast = parse_omml(doc.root_element());
        match ast {
            MathNode::Delimited {
                open, close, items, ..
            } => {
                assert_eq!(open, "{");
                assert_eq!(close, "");
                assert!(matches!(items.as_slice(), [MathNode::EqArray { rows }] if rows.len() == 2));
            }
            other => panic!("expected Delimited AST, got {other:?}"),
        }
    }
}
