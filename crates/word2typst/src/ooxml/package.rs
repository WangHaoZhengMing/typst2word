//! Read-only OOXML (`.docx`) ZIP archive container.

use std::collections::HashMap;
use std::io::{Cursor, Read, Seek};
use std::path::Path;

use zip::ZipArchive;

use crate::core::{W2tError, W2tResult};

use super::rels::{Relationship, normalize_part_path, parse_rels_xml, rels_path_for};

pub struct DocxPackage {
    files: HashMap<String, Vec<u8>>,
}

impl DocxPackage {
    pub fn open_path(path: &Path) -> W2tResult<Self> {
        let bytes = std::fs::read(path).map_err(|e| W2tError::io(path, e))?;
        Self::open_bytes(&bytes)
    }

    pub fn open_bytes(bytes: &[u8]) -> W2tResult<Self> {
        Self::open_reader(Cursor::new(bytes))
    }

    pub fn open_reader<R: Read + Seek>(reader: R) -> W2tResult<Self> {
        let mut archive = ZipArchive::new(reader).map_err(|e| W2tError::Zip(e.to_string()))?;
        let mut files = HashMap::with_capacity(archive.len());
        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| W2tError::Zip(format!("failed to read zip entry #{i}: {e}")))?;
            if entry.is_file() {
                let raw_name = entry
                    .name()
                    .map_err(|e| W2tError::Zip(format!("invalid zip entry name #{i}: {e}")))?
                    .into_owned();
                let mut buf = Vec::with_capacity(entry.size() as usize);
                entry
                    .read_to_end(&mut buf)
                    .map_err(|e| W2tError::Zip(format!("failed to decompress '{raw_name}': {e}")))?;
                let name = raw_name
                    .replace('\\', "/")
                    .trim_start_matches('/')
                    .to_string();
                files.insert(name, buf);
            }
        }
        if !files.contains_key("word/document.xml") {
            return Err(W2tError::MissingPart("word/document.xml".to_string()));
        }
        Ok(Self { files })
    }

    pub fn read_text(&self, path: &str) -> Option<&str> {
        let norm = normalize_part_path(path);
        self.files
            .get(&norm)
            .and_then(|b| std::str::from_utf8(b).ok())
    }

    pub fn read_bytes(&self, path: &str) -> Option<&[u8]> {
        let norm = normalize_part_path(path);
        self.files.get(&norm).map(|b| b.as_slice())
    }

    pub fn list_paths(&self) -> Vec<&str> {
        let mut keys: Vec<&str> = self.files.keys().map(String::as_str).collect();
        keys.sort_unstable();
        keys
    }

    /// Read relationships associated with an OOXML part (e.g., `"word/document.xml"`
    /// reads `"word/_rels/document.xml.rels"`).
    pub fn read_rels_for_part(&self, part_path: &str) -> HashMap<String, Relationship> {
        let rels_path = rels_path_for(part_path);
        let Some(xml) = self.read_text(&rels_path) else {
            return HashMap::new();
        };
        parse_rels_xml(part_path, xml)
    }
}

#[cfg(test)]
mod tests {
    use super::super::rels::{rels_path_for, resolve_relative_target};

    #[test]
    fn resolves_relative_ooxml_paths() {
        assert_eq!(
            resolve_relative_target("word/document.xml", "media/image1.png"),
            "word/media/image1.png"
        );
        assert_eq!(
            resolve_relative_target("word/header1.xml", "../word/media/logo.png"),
            "word/media/logo.png"
        );
        assert_eq!(
            resolve_relative_target("word/document.xml", "/word/styles.xml"),
            "word/styles.xml"
        );
        assert_eq!(
            rels_path_for("word/document.xml"),
            "word/_rels/document.xml.rels"
        );
    }
}
