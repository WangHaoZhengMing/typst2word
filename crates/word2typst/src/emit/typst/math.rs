//! `ir::math::MathNode` AST -> idiomatic, guaranteed-compilable Typst math emitter.

use crate::ir::math::{BarPos, FractionKind, MathNode, MathRunStyle, MathScriptStyle};

pub fn render_math(node: &MathNode) -> String {
    let raw = render_node(node);
    cleanup_math_spacing(&raw)
}

fn render_node(node: &MathNode) -> String {
    match node {
        MathNode::Seq(items) => items
            .iter()
            .map(render_node)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),

        MathNode::Run {
            text,
            normal,
            style,
            script,
        } => render_run(text, *normal, *style, *script),

        MathNode::Fraction { num, den, kind } => {
            let n = render_node(num);
            let d = render_node(den);
            match kind {
                FractionKind::NoBar => format!("binom({}, {})", empty_fallback(&n), empty_fallback(&d)),
                FractionKind::Linear => format!("({}) / ({})", empty_fallback(&n), empty_fallback(&d)),
                FractionKind::Bar => format!("frac({}, {})", empty_fallback(&n), empty_fallback(&d)),
            }
        }

        MathNode::Radical { degree, body } => {
            let b = render_node(body);
            match degree.as_deref() {
                None => format!("sqrt({})", empty_fallback(&b)),
                Some(deg) => {
                    let d = render_node(deg);
                    if d.trim().is_empty() {
                        format!("sqrt({})", empty_fallback(&b))
                    } else {
                        format!("root({}, {})", d.trim(), empty_fallback(&b))
                    }
                }
            }
        }

        MathNode::Script { base, sub, sup } => {
            let b = wrap_script_operand(&render_node(base));
            match (sub.as_deref(), sup.as_deref()) {
                (Some(s), Some(u)) => {
                    let s_r = wrap_script_operand(&render_node(s));
                    let u_r = wrap_script_operand(&render_node(u));
                    format!("{b}_{s_r}^{u_r}")
                }
                (Some(s), None) => {
                    let s_r = wrap_script_operand(&render_node(s));
                    format!("{b}_{s_r}")
                }
                (None, Some(u)) => {
                    let u_r = wrap_script_operand(&render_node(u));
                    format!("{b}^{u_r}")
                }
                (None, None) => b,
            }
        }

        MathNode::PreScript { base, sub, sup } => {
            let b = render_node(base);
            let sub_s = sub
                .as_deref()
                .map(render_node)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "none".to_string());
            let sup_s = sup
                .as_deref()
                .map(render_node)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "none".to_string());
            format!(
                "attach({}, tl: {}, bl: {})",
                empty_fallback(&b),
                sup_s,
                sub_s
            )
        }

        MathNode::Nary { op, sub, sup, body } => {
            let mut out = map_nary_operator(op).to_string();
            if let Some(s) = sub.as_deref() {
                let s_str = render_node(s);
                if !s_str.trim().is_empty() {
                    out.push('_');
                    out.push_str(&wrap_script_operand(&s_str));
                }
            }
            if let Some(u) = sup.as_deref() {
                let u_str = render_node(u);
                if !u_str.trim().is_empty() {
                    out.push('^');
                    out.push_str(&wrap_script_operand(&u_str));
                }
            }
            let b_str = render_node(body);
            if !b_str.trim().is_empty() {
                out.push(' ');
                out.push_str(b_str.trim());
            }
            out
        }

        MathNode::Delimited {
            open,
            close,
            sep,
            items,
        } => {
            if open == "{" && close.is_empty() {
                let branches: Vec<String> = match items.as_slice() {
                    [MathNode::EqArray { rows }] => rows
                        .iter()
                        .map(render_node)
                        .filter(|s| !s.trim().is_empty())
                        .collect(),
                    _ => items
                        .iter()
                        .map(render_node)
                        .filter(|s| !s.trim().is_empty())
                        .collect(),
                };
                return format!("cases({})", branches.join(", "));
            }

            let sep_tok = if sep == "|" { "bar.v" } else { sep.as_str() };
            let inner = items
                .iter()
                .map(render_node)
                .collect::<Vec<_>>()
                .join(&format!(" {sep_tok} "));

            let (open_t, close_t) = (map_delim(open, true), map_delim(close, false));
            if open_t.is_empty() && close_t.is_empty() {
                inner
            } else {
                format!("lr({open_t} {inner} {close_t})")
            }
        }

        MathNode::Matrix { rows } => {
            let rendered_rows: Vec<String> = rows
                .iter()
                .map(|r| r.iter().map(render_node).collect::<Vec<_>>().join(", "))
                .collect();
            format!("mat({})", rendered_rows.join("; "))
        }

        MathNode::EqArray { rows } => rows
            .iter()
            .map(render_node)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" \\ "),

        MathNode::Accent { mark, body } => {
            let func = match mark.as_str() {
                "\u{0302}" | "^" => "hat",
                "\u{0303}" | "~" => "tilde",
                "\u{0304}" | "\u{00AF}" => "macron",
                "\u{0307}" | "." => "dot",
                "\u{0308}" => "dot.double",
                "\u{20D7}" | "→" => "arrow",
                "\u{030C}" => "caron",
                "\u{0306}" => "breve",
                _ => "hat",
            };
            let b = render_node(body);
            format!("{func}({})", empty_fallback(&b))
        }

        MathNode::Bar { pos, body } => {
            let b = render_node(body);
            match pos {
                BarPos::Bottom => format!("underline({})", empty_fallback(&b)),
                BarPos::Top => format!("overline({})", empty_fallback(&b)),
            }
        }

        MathNode::GroupChr { pos, body } => {
            let b = render_node(body);
            match pos {
                BarPos::Top => format!("overbrace({})", empty_fallback(&b)),
                BarPos::Bottom => format!("underbrace({})", empty_fallback(&b)),
            }
        }

        MathNode::Limit { pos, base, limit } => {
            let b = render_node(base);
            let l = render_node(limit);
            let op = match pos {
                BarPos::Bottom => '_',
                BarPos::Top => '^',
            };
            format!("limits({}){op}({})", empty_fallback(&b), empty_fallback(&l))
        }

        MathNode::Func { name, body } => {
            let f = render_node(name);
            let b = render_node(body);
            format!("{f} {b}").trim().to_string()
        }
    }
}

/// Keep script operands clean (`b^2`, `x_i`, `sum_(i = 1)^n x_i`), only adding parentheses
/// when the operand is compound or empty so Typst precedence never breaks.
fn wrap_script_operand(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return "(\"\")".to_string();
    }
    if t.chars().all(|c| c.is_ascii_alphanumeric()) {
        t.to_string()
    } else {
        format!("({t})")
    }
}

fn render_run(
    text: &str,
    normal: bool,
    style: Option<MathRunStyle>,
    script: Option<MathScriptStyle>,
) -> String {
    if text.is_empty() {
        return String::new();
    }

    let raw_expr = if normal || style == Some(MathRunStyle::Plain) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return String::new();
        } else if is_known_typst_op(trimmed)
            || (trimmed.chars().all(|c| c.is_ascii_digit() || c == '.')
                && trimmed.chars().any(|c| c.is_ascii_digit()))
        {
            trimmed.to_string()
        } else if trimmed == "." {
            ".".to_string()
        } else if trimmed.chars().count() == 1 {
            let ch = trimmed.chars().next().unwrap();
            if ch.is_ascii_alphabetic() {
                format!("upright({ch})")
            } else {
                map_math_char(ch)
            }
        } else {
            quote_math_text(trimmed)
        }
    } else {
        tokenize_math_text(text)
    };

    match (script, style) {
        (Some(MathScriptStyle::DoubleStruck), _) => format!("bb({raw_expr})"),
        (Some(MathScriptStyle::Script), _) => format!("cal({raw_expr})"),
        (Some(MathScriptStyle::Fraktur), _) => format!("frak({raw_expr})"),
        (Some(MathScriptStyle::Monospace), _) => format!("mono({raw_expr})"),
        (Some(MathScriptStyle::SansSerif), _) => format!("sans({raw_expr})"),
        (_, Some(MathRunStyle::Bold | MathRunStyle::BoldItalic)) => format!("bold({raw_expr})"),
        _ => raw_expr,
    }
}

fn tokenize_math_text(text: &str) -> String {
    let mut tokens: Vec<String> = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }

        if ch.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            tokens.push(chars[start..i].iter().collect());
            continue;
        }

        if ch.is_ascii_alphabetic() {
            let start = i;
            i += 1;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if word.len() == 1 || is_known_typst_op(&word) {
                tokens.push(word);
            } else if word.len() <= 2 && word.chars().all(|c| c.is_ascii_lowercase()) {
                for c in word.chars() {
                    tokens.push(c.to_string());
                }
            } else {
                tokens.push(quote_math_text(&word));
            }
            continue;
        }

        if is_cjk(ch) {
            let start = i;
            i += 1;
            while i < chars.len() && is_cjk(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            tokens.push(quote_math_text(&word));
            continue;
        }

        tokens.push(map_math_char(ch));
        i += 1;
    }

    tokens.join(" ")
}

fn map_math_char(ch: char) -> String {
    match ch {
        '+' | '-' | '=' | '<' | '>' | ':' | '!' | '?' | '.' => ch.to_string(),
        ',' => "comma".to_string(),
        ';' => "semi".to_string(),
        '−' => "-".to_string(),
        '×' => "times".to_string(),
        '÷' => "div".to_string(),
        '·' | '⋅' | '∙' => "dot.op".to_string(),
        '±' => "plus.minus".to_string(),
        '∓' => "minus.plus".to_string(),
        '≤' | '⩽' => "<=".to_string(),
        '≥' | '⩾' => ">=".to_string(),
        '≠' => "!=".to_string(),
        '≈' => "approx".to_string(),
        '≡' => "equiv".to_string(),
        '∼' | '˜' => "tilde.op".to_string(),
        '∝' => "prop".to_string(),
        '∞' => "infinity".to_string(),
        '∂' => "partial".to_string(),
        '∇' => "nabla".to_string(),
        '∈' => "in".to_string(),
        '∉' => "in.not".to_string(),
        '⊂' => "subset".to_string(),
        '⊆' => "subset.eq".to_string(),
        '⊃' => "supset".to_string(),
        '⊇' => "supset.eq".to_string(),
        '∪' => "union".to_string(),
        '∩' => "inter".to_string(),
        '∅' => "emptyset".to_string(),
        '∀' => "forall".to_string(),
        '∃' => "exists".to_string(),
        '¬' => "not".to_string(),
        '∧' => "and".to_string(),
        '∨' => "or".to_string(),
        '⇒' => "=>".to_string(),
        '⇐' => "arrow.l.double".to_string(),
        '⇔' => "<=>".to_string(),
        '→' => "->".to_string(),
        '←' => "<-".to_string(),
        '↔' => "<->".to_string(),
        '↦' => "|->".to_string(),
        '°' => "degree".to_string(),
        '′' | '\'' => "'".to_string(),
        '″' => "''".to_string(),
        '…' | '⋯' => "dots.c".to_string(),
        '⊥' => "perp".to_string(),
        '∥' => "parallel".to_string(),
        '∠' => "angle".to_string(),
        '△' => "triangle".to_string(),
        '∑' => "sum".to_string(),
        '∏' => "product".to_string(),
        '∫' => "integral".to_string(),
        '∬' => "integral.double".to_string(),
        '∭' => "integral.triple".to_string(),
        '∮' => "integral.cont".to_string(),
        'α' => "alpha".to_string(),
        'β' => "beta".to_string(),
        'γ' => "gamma".to_string(),
        'δ' => "delta".to_string(),
        'ε' | 'ϵ' => "epsilon".to_string(),
        'ζ' => "zeta".to_string(),
        'η' => "eta".to_string(),
        'θ' | 'ϑ' => "theta".to_string(),
        'ι' => "iota".to_string(),
        'κ' => "kappa".to_string(),
        'λ' => "lambda".to_string(),
        'μ' => "mu".to_string(),
        'ν' => "nu".to_string(),
        'ξ' => "xi".to_string(),
        'π' | 'ϖ' => "pi".to_string(),
        'ρ' | 'ϱ' => "rho".to_string(),
        'σ' | 'ς' => "sigma".to_string(),
        'τ' => "tau".to_string(),
        'υ' => "upsilon".to_string(),
        'φ' | 'ϕ' => "phi".to_string(),
        'χ' => "chi".to_string(),
        'ψ' => "psi".to_string(),
        'ω' => "omega".to_string(),
        'Γ' => "Gamma".to_string(),
        'Δ' => "Delta".to_string(),
        'Θ' => "Theta".to_string(),
        'Λ' => "Lambda".to_string(),
        'Ξ' => "Xi".to_string(),
        'Π' => "Pi".to_string(),
        'Σ' => "Sigma".to_string(),
        'Φ' => "Phi".to_string(),
        'Ψ' => "Psi".to_string(),
        'Ω' => "Omega".to_string(),
        '(' => "\\(".to_string(),
        ')' => "\\)".to_string(),
        '[' => "\\[".to_string(),
        ']' => "\\]".to_string(),
        '{' => "\\{".to_string(),
        '}' => "\\}".to_string(),
        '|' => "bar.v".to_string(),
        '/' => "\\/".to_string(),
        '\\' => "\\\\".to_string(),
        '$' => "\\$".to_string(),
        '#' => "\\#".to_string(),
        '^' => "\\^".to_string(),
        '_' => "\\_".to_string(),
        '~' => "\\~".to_string(),
        '&' => "\\&".to_string(),
        '"' => "\\\"".to_string(),
        '*' => "ast".to_string(),
        '%' => "\\%".to_string(),
        other => quote_math_text(&other.to_string()),
    }
}

fn map_nary_operator(chr: &str) -> &'static str {
    match chr {
        "∑" => "sum",
        "∏" => "product",
        "∐" => "product.co",
        "∫" => "integral",
        "∬" => "integral.double",
        "∭" => "integral.triple",
        "∮" => "integral.cont",
        "⋃" => "union.big",
        "⋂" => "inter.big",
        "⋁" => "or.big",
        "⋀" => "and.big",
        "⨁" => "plus.circle.big",
        "⨂" => "times.circle.big",
        _ => "integral",
    }
}

fn map_delim(raw: &str, is_open: bool) -> &'static str {
    match raw {
        "" => "",
        "(" => "(",
        ")" => ")",
        "[" => "[",
        "]" => "]",
        "{" => "{",
        "}" => "}",
        "|" => "|",
        "‖" | "||" => "||",
        "⟨" | "<" => "angle.l",
        "⟩" | ">" => "angle.r",
        "⌊" => "floor.l",
        "⌋" => "floor.r",
        "⌈" => "ceil.l",
        "⌉" => "ceil.r",
        _ => {
            if is_open {
                "("
            } else {
                ")"
            }
        }
    }
}

fn quote_math_text(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn empty_fallback(s: &str) -> &str {
    let t = s.trim();
    if t.is_empty() { "\"\"" } else { t }
}

fn is_known_typst_op(w: &str) -> bool {
    matches!(
        w,
        "sin"
            | "cos"
            | "tan"
            | "cot"
            | "sec"
            | "csc"
            | "arcsin"
            | "arccos"
            | "arctan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "log"
            | "ln"
            | "lg"
            | "exp"
            | "lim"
            | "limsup"
            | "liminf"
            | "max"
            | "min"
            | "sup"
            | "inf"
            | "det"
            | "dim"
            | "ker"
            | "deg"
            | "gcd"
            | "hom"
            | "arg"
            | "mod"
            | "Pr"
            | "dif"
    )
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0x3000..=0x303F
            | 0xFF00..=0xFFEF
            | 0x3040..=0x30FF
            | 0xAC00..=0xD7AF
    )
}

fn cleanup_math_spacing(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> MathNode {
        MathNode::Run {
            text: text.to_string(),
            normal: false,
            style: None,
            script: None,
        }
    }

    #[test]
    fn renders_smart_parens_and_cases_from_ast() {
        let simple_sub_sup = MathNode::Nary {
            op: "∑".to_string(),
            sub: Some(Box::new(run("i=1"))),
            sup: Some(Box::new(run("n"))),
            body: Box::new(MathNode::Script {
                base: Box::new(run("x")),
                sub: Some(Box::new(run("i"))),
                sup: None,
            }),
        };
        assert_eq!(render_math(&simple_sub_sup), "sum_(i = 1)^n x_i");

        let compound_script = MathNode::Script {
            base: Box::new(run("a+b")),
            sub: None,
            sup: Some(Box::new(run("n+1"))),
        };
        assert_eq!(render_math(&compound_script), "(a + b)^(n + 1)");

        let neg_sup = MathNode::Script {
            base: Box::new(run("x")),
            sub: None,
            sup: Some(Box::new(run("-1"))),
        };
        assert_eq!(render_math(&neg_sup), "x^(- 1)");

        let cases = MathNode::Delimited {
            open: "{".to_string(),
            close: String::new(),
            sep: "|".to_string(),
            items: vec![MathNode::EqArray {
                rows: vec![run("x+1"), run("-x")],
            }],
        };
        assert_eq!(render_math(&cases), "cases(x + 1, - x)");
    }
}
