use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

/// Source location span for diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub offset: usize,
    pub line: usize,
    pub col: usize,
}

impl Span {
    pub fn new(offset: usize, line: usize, col: usize) -> Self {
        Self { offset, line, col }
    }

    pub fn from_offset(source: &str, offset: usize) -> Self {
        let clamped = offset.min(source.len());
        let prefix = &source[..clamped];
        let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
        let last_nl = prefix.rfind('\n').map(|i| i + 1).unwrap_or(0);
        let col = prefix[last_nl..].chars().count() + 1;
        Self {
            offset: clamped,
            line,
            col,
        }
    }
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}, col {}", self.line, self.col)
    }
}

/// Errors produced when parsing or converting DSL or OpenXML.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Error {
    #[error("DSL parse error at {span}: {message}{}", format_snippet(.snippet))]
    DslParse {
        message: String,
        span: Span,
        snippet: Option<String>,
    },
    #[error("XML parse error at {span}: {message}{}", format_snippet(.snippet))]
    XmlParse {
        message: String,
        span: Span,
        snippet: Option<String>,
    },
    #[error("Conversion error: {message}")]
    Convert { message: String },
}

impl Error {
    pub fn dsl(message: impl Into<String>, span: Span, source: &str) -> Self {
        Self::DslParse {
            message: message.into(),
            span,
            snippet: extract_snippet(source, span),
        }
    }

    pub fn xml(message: impl Into<String>, span: Span, source: &str) -> Self {
        Self::XmlParse {
            message: message.into(),
            span,
            snippet: extract_snippet(source, span),
        }
    }

    pub fn convert(message: impl Into<String>) -> Self {
        Self::Convert {
            message: message.into(),
        }
    }
}

fn format_snippet(snippet: &Option<String>) -> String {
    match snippet {
        Some(s) => format!("\n{}", s),
        None => String::new(),
    }
}

fn extract_snippet(source: &str, span: Span) -> Option<String> {
    if span.line == 0 {
        return None;
    }
    let line_str = source.lines().nth(span.line - 1)?;
    let caret_pos = span.col.saturating_sub(1);
    let prefix: String = line_str
        .chars()
        .take(caret_pos)
        .map(|c| if c == '\t' { '\t' } else { ' ' })
        .collect();
    Some(format!(
        "{:>4} | {}\n     | {}^",
        span.line, line_str, prefix
    ))
}

pub type Result<T> = std::result::Result<T, Error>;
