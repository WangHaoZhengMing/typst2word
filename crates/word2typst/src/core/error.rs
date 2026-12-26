//! Structured error types for `word2typst`.

use std::fmt;
use std::path::PathBuf;

pub type W2tResult<T> = Result<T, W2tError>;

#[derive(Debug)]
pub enum W2tError {
    Io {
        path: Option<PathBuf>,
        source: std::io::Error,
    },
    Zip(String),
    MissingPart(String),
    InvalidDocument(String),
    XmlParse {
        part: String,
        message: String,
    },
    Serialize(String),
}

impl W2tError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: Some(path.into()),
            source,
        }
    }
}

impl fmt::Display for W2tError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io {
                path: Some(p),
                source,
            } => write!(f, "I/O error at '{}': {source}", p.display()),
            Self::Io { path: None, source } => write!(f, "I/O error: {source}"),
            Self::Zip(msg) => write!(f, "invalid .docx zip archive: {msg}"),
            Self::MissingPart(part) => write!(f, "missing or invalid OOXML part '{part}'"),
            Self::InvalidDocument(msg) => write!(f, "invalid Word document: {msg}"),
            Self::XmlParse { part, message } => {
                write!(f, "failed to parse XML in '{part}': {message}")
            }
            Self::Serialize(msg) => write!(f, "serialization error: {msg}"),
        }
    }
}

impl std::error::Error for W2tError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<std::io::Error> for W2tError {
    fn from(source: std::io::Error) -> Self {
        Self::Io { path: None, source }
    }
}
