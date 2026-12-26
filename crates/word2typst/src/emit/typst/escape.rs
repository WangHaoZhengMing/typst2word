//! Typst markup, string literal, label, and number formatting helpers.

pub fn escape_typst_markup(text: &str, at_line_start: bool) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let chars: Vec<char> = text.chars().collect();
    let mut line_start = at_line_start;

    for i in 0..chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();

        if c == '\n' {
            out.push('\n');
            line_start = true;
            continue;
        }

        if line_start && !c.is_whitespace() {
            line_start = false;
            if matches!(c, '=' | '+' | '-' | '/') {
                out.push('\\');
                out.push(c);
                continue;
            }
        }

        match c {
            '\\' | '#' | '$' | '*' | '_' | '`' | '<' | '>' | '@' | '[' | ']' | '~' => {
                out.push('\\');
                out.push(c);
            }
            '/' if matches!(next, Some('/' | '*')) => {
                out.push('\\');
                out.push('/');
            }
            _ => out.push(c),
        }
    }
    out
}

pub fn escape_typst_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

pub fn sanitize_label(raw: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':') {
                c
            } else {
                '-'
            }
        })
        .collect();
    s.trim_matches('-').to_string()
}

pub fn single_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn format_num(v: f32) -> String {
    if (v - v.round()).abs() < 0.01 {
        format!("{}", v.round() as i64)
    } else {
        format!("{:.1}", v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_typst_special_characters_cleanly() {
        assert_eq!(
            escape_typst_markup("Price: $100 #tag", false),
            "Price: \\$100 \\#tag"
        );
        assert_eq!(escape_typst_markup("- not a list", true), "\\- not a list");
        assert_eq!(escape_typst_markup("2024-2026 A/B", false), "2024-2026 A/B");
        assert_eq!(escape_typst_markup("a // b", false), "a \\// b");
    }
}
