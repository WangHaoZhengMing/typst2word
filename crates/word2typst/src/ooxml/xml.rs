//! Low-level `roxmltree` XML traversal and OOXML text extraction helpers.

use roxmltree::Node;

/// Read an attribute by its local name regardless of XML namespace prefix
/// (e.g., matches both `val="..."` and `w:val="..."`).
pub fn attr<'a>(node: Node<'a, 'a>, local_name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == local_name)
        .map(|a| a.value())
}

/// Find the first direct child element with the given local tag name.
pub fn child<'a, 'input>(node: Node<'a, 'input>, local_name: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == local_name)
}

/// Parse an OOXML boolean element such as `<w:b/>`, `<w:b w:val="1"/>`, `<w:b w:val="false"/>`.
/// Presence without `val` means `true`.
pub fn parse_ooxml_bool(node: Node<'_, '_>) -> bool {
    match attr(node, "val") {
        None => true,
        Some(v) => {
            let low = v.to_ascii_lowercase();
            !matches!(low.as_str(), "0" | "false" | "off" | "none")
        }
    }
}

/// Parse an attribute boolean (`"1"` or `"true"`).
pub fn parse_attr_bool(node: Node<'_, '_>, name: &str) -> bool {
    attr(node, name)
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// Collect plain text from any WordprocessingML subtree (`<w:t>`, `<w:tab>`, `<w:br>`, `<w:cr>`).
pub fn collect_plain_text_from_subtree(node: Node<'_, '_>) -> String {
    let mut out = String::new();
    for d in node.descendants().filter(|n| n.is_element()) {
        match d.tag_name().name() {
            "t" => {
                if let Some(t) = d.text() {
                    out.push_str(t);
                }
            }
            "tab" => out.push('\t'),
            "br" | "cr" => out.push('\n'),
            _ => {}
        }
    }
    out
}

/// Extract non-empty paragraph lines from a container (`<w:txbxContent>`, etc.).
pub fn extract_paragraphs_as_lines(container: Node<'_, '_>) -> Vec<String> {
    let mut lines = Vec::new();
    for p in container
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "p")
    {
        let t = collect_plain_text_from_subtree(p);
        let trimmed = t.trim();
        if !trimmed.is_empty() {
            lines.push(trimmed.to_string());
        }
    }
    lines
}
