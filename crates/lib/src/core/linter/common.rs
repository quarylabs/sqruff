use std::borrow::Cow;
use std::ops::Range;

use sqruff_lib_core::errors::{SQLBaseError, SQLTemplaterError};
use sqruff_lib_core::parser::segments::ErasedSegment;
use sqruff_lib_core::templaters::TemplatedFile;

use crate::core::config::FluffConfig;

/// An object to store the result of a templated file/string.
///
/// This is notable as it's the intermediate state between what happens
/// in the main process and the child processes when running in parallel mode.
#[derive(Debug, Clone)]
pub struct RenderedFile {
    pub templated_file: TemplatedFile,
    pub alternate_templated_files: Vec<TemplatedFile>,
    pub templater_violations: Vec<SQLTemplaterError>,
    pub(crate) filename: String,
    /// The newline-normalised source that was templated and parsed.
    pub source_str: String,
    /// Maps offsets in `source_str` back to the input before normalisation.
    pub newline_map: NewlineMap,
}

#[derive(Debug, Clone)]
pub struct ParsedVariant {
    pub tree: Option<ErasedSegment>,
    pub violations: Vec<SQLBaseError>,
    pub templated_file: TemplatedFile,
}

/// Result of batch rendering: either a rendered file or a skipped file.
pub enum BatchRenderedResult {
    Rendered(RenderedFile),
    Skipped { filename: String, reason: String },
}

/// An object to store the result of parsing a string.
#[derive(Debug, Clone)]
pub struct ParsedString {
    pub tree: Option<ErasedSegment>,
    pub violations: Vec<SQLBaseError>,
    pub templated_file: TemplatedFile,
    pub filename: String,
    /// The newline-normalised source that was templated and parsed.
    pub source_str: String,
    /// Maps offsets in `source_str` back to the input before normalisation.
    pub newline_map: NewlineMap,
    pub config: FluffConfig,
    pub alternate_variants: Vec<ParsedVariant>,
}

/// Maps byte offsets in the newline-normalised source back to the original input.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct NewlineMap {
    /// Whether the input started with a UTF-8 byte order mark, which was removed.
    bom: bool,
    /// Offsets, in the normalised text, of each `\n` that replaced a `\r\n`.
    collapsed_crlf: Vec<usize>,
}

impl NewlineMap {
    /// Normalise newlines to unix-style line endings, recording where `\r\n`
    /// sequences were collapsed so offsets can later be mapped back. A leading
    /// UTF-8 byte order mark is not SQL, so it is removed and remembered.
    pub fn normalise(source: &str) -> (Cow<'_, str>, Self) {
        let (bom, source) = match source.strip_prefix(Self::BOM) {
            Some(rest) => (true, rest),
            None => (false, source),
        };
        if !source.contains('\r') {
            return (
                Cow::Borrowed(source),
                Self {
                    bom,
                    ..Self::default()
                },
            );
        }

        let mut normalised = String::with_capacity(source.len());
        let mut collapsed_crlf = Vec::new();
        let mut rest = source;
        while let Some(idx) = rest.find('\r') {
            normalised.push_str(&rest[..idx]);
            if rest.as_bytes().get(idx + 1) == Some(&b'\n') {
                collapsed_crlf.push(normalised.len());
                rest = &rest[idx + 2..];
            } else {
                rest = &rest[idx + 1..];
            }
            normalised.push('\n');
        }
        normalised.push_str(rest);

        (
            Cow::Owned(normalised),
            Self {
                bom,
                collapsed_crlf,
            },
        )
    }

    pub(crate) const BOM: char = '\u{feff}';

    /// Whether the original input started with a UTF-8 byte order mark.
    pub fn has_bom(&self) -> bool {
        self.bom
    }

    /// Translate a byte offset in the normalised text to the original input.
    pub fn to_original_offset(&self, offset: usize) -> usize {
        offset
            + if self.bom { Self::BOM.len_utf8() } else { 0 }
            + self
                .collapsed_crlf
                .partition_point(|&collapsed| collapsed < offset)
    }

    /// Translate a byte range in the normalised text to the original input.
    pub fn to_original_range(&self, range: Range<usize>) -> Range<usize> {
        self.to_original_offset(range.start)..self.to_original_offset(range.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newline_map_normalises_and_maps_offsets_back() {
        let source = "SELECT\r\n foo\n FROM \r \n\r bar;\r\n";
        let (normalised, map) = NewlineMap::normalise(source);
        assert_eq!(normalised, "SELECT\n foo\n FROM \n \n\n bar;\n");

        // Every byte before the first `\r\n` is unchanged.
        assert_eq!(map.to_original_offset(0), 0);
        assert_eq!(map.to_original_offset(6), 6);
        // Just past the collapsed newline skips both original bytes.
        assert_eq!(map.to_original_offset(7), 8);
        // Lone `\r` keeps its width, so the shift stays at one byte until the
        // trailing `\r\n`.
        assert_eq!(&source[map.to_original_range(18..22)], "\r \n\r");
        assert_eq!(&source[map.to_original_range(23..27)], "bar;");
        assert_eq!(map.to_original_offset(normalised.len()), source.len());

        // Ranges covering a collapsed newline cover the whole `\r\n`.
        assert_eq!(&source[map.to_original_range(6..7)], "\r\n");
        assert_eq!(&source[map.to_original_range(27..28)], "\r\n");
    }

    #[test]
    fn newline_map_strips_and_maps_back_a_byte_order_mark() {
        let source = "\u{feff}SELECT\r\n 1";
        let (normalised, map) = NewlineMap::normalise(source);
        assert_eq!(normalised, "SELECT\n 1");
        assert!(map.has_bom());
        assert_eq!(&source[map.to_original_range(0..6)], "SELECT");
        assert_eq!(&source[map.to_original_range(6..7)], "\r\n");
        assert_eq!(map.to_original_offset(normalised.len()), source.len());

        let (normalised, map) = NewlineMap::normalise("\u{feff}SELECT 1");
        assert!(matches!(normalised, Cow::Borrowed("SELECT 1")));
        assert!(map.has_bom());
    }

    #[test]
    fn newline_map_borrows_when_nothing_to_normalise() {
        let (normalised, map) = NewlineMap::normalise("SELECT 1\n");
        assert!(matches!(normalised, Cow::Borrowed(_)));
        assert_eq!(map, NewlineMap::default());
        assert_eq!(map.to_original_range(3..9), 3..9);
    }
}
