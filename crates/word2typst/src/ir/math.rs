//! Pure AST for Office Math Markup Language (OMML).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FractionKind {
    Bar,
    NoBar,
    Linear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarPos {
    Top,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathRunStyle {
    Plain,
    Bold,
    Italic,
    BoldItalic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathScriptStyle {
    DoubleStruck,
    Script,
    Fraktur,
    Monospace,
    SansSerif,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MathNode {
    Seq(Vec<MathNode>),
    Run {
        text: String,
        normal: bool,
        style: Option<MathRunStyle>,
        script: Option<MathScriptStyle>,
    },
    Fraction {
        num: Box<MathNode>,
        den: Box<MathNode>,
        kind: FractionKind,
    },
    Radical {
        degree: Option<Box<MathNode>>,
        body: Box<MathNode>,
    },
    Script {
        base: Box<MathNode>,
        sub: Option<Box<MathNode>>,
        sup: Option<Box<MathNode>>,
    },
    PreScript {
        base: Box<MathNode>,
        sub: Option<Box<MathNode>>,
        sup: Option<Box<MathNode>>,
    },
    Nary {
        op: String,
        sub: Option<Box<MathNode>>,
        sup: Option<Box<MathNode>>,
        body: Box<MathNode>,
    },
    Delimited {
        open: String,
        close: String,
        sep: String,
        items: Vec<MathNode>,
    },
    Matrix {
        rows: Vec<Vec<MathNode>>,
    },
    EqArray {
        rows: Vec<MathNode>,
    },
    Accent {
        mark: String,
        body: Box<MathNode>,
    },
    Bar {
        pos: BarPos,
        body: Box<MathNode>,
    },
    GroupChr {
        pos: BarPos,
        body: Box<MathNode>,
    },
    Limit {
        pos: BarPos,
        base: Box<MathNode>,
        limit: Box<MathNode>,
    },
    Func {
        name: Box<MathNode>,
        body: Box<MathNode>,
    },
}

impl Default for MathNode {
    fn default() -> Self {
        Self::Seq(Vec::new())
    }
}

impl MathNode {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Seq(items) => items.iter().all(Self::is_empty),
            Self::Run { text, .. } => text.trim().is_empty(),
            Self::Matrix { rows } => {
                rows.is_empty() || rows.iter().all(|r| r.iter().all(Self::is_empty))
            }
            Self::EqArray { rows } => rows.iter().all(Self::is_empty),
            Self::Delimited {
                open, close, items, ..
            } => open.is_empty() && close.is_empty() && items.iter().all(Self::is_empty),
            _ => false,
        }
    }

    /// Extract a format-neutral plain text summary before emitter materialization.
    pub fn plain_summary(&self) -> String {
        match self {
            Self::Seq(items) => items
                .iter()
                .map(Self::plain_summary)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
            Self::Run { text, .. } => text.trim().to_string(),
            Self::Fraction { num, den, .. } => {
                format!("{}/{}", num.plain_summary(), den.plain_summary())
            }
            Self::Radical { body, .. } => format!("√({})", body.plain_summary()),
            Self::Script { base, sub, sup } | Self::PreScript { base, sub, sup } => {
                let mut out = base.plain_summary();
                if let Some(s) = sub {
                    out.push('_');
                    out.push_str(&s.plain_summary());
                }
                if let Some(s) = sup {
                    out.push('^');
                    out.push_str(&s.plain_summary());
                }
                out
            }
            Self::Nary { op, body, .. } => format!("{op} {}", body.plain_summary()),
            Self::Delimited {
                open,
                close,
                sep,
                items,
            } => {
                let inner = items
                    .iter()
                    .map(Self::plain_summary)
                    .collect::<Vec<_>>()
                    .join(sep);
                format!("{open}{inner}{close}")
            }
            Self::Matrix { rows } => rows
                .iter()
                .map(|r| r.iter().map(Self::plain_summary).collect::<Vec<_>>().join(", "))
                .collect::<Vec<_>>()
                .join("; "),
            Self::EqArray { rows } => rows
                .iter()
                .map(Self::plain_summary)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
            Self::Accent { body, .. }
            | Self::Bar { body, .. }
            | Self::GroupChr { body, .. } => body.plain_summary(),
            Self::Limit { base, limit, .. } => {
                format!("{}({})", base.plain_summary(), limit.plain_summary())
            }
            Self::Func { name, body } => {
                format!("{} {}", name.plain_summary(), body.plain_summary())
                    .trim()
                    .to_string()
            }
        }
    }
}
