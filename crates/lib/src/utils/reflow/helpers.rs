use hashbrown::HashMap;
use smol_str::SmolStr;
use sqruff_lib_core::dialects::syntax::SyntaxKind;
use sqruff_lib_core::lint_fix::LintFix;
use sqruff_lib_core::parser::segments::ErasedSegment;

use crate::core::rules::LintResult;

type PositionKey = (SyntaxKind, SmolStr, (usize, usize));

/// Match ErasedSegment equality by ID or by kind, text and working position.
#[derive(Default)]
pub(crate) struct RawIndices {
    ids: HashMap<u32, usize>,
    positions: HashMap<PositionKey, usize>,
}

impl RawIndices {
    fn key(raw: &ErasedSegment) -> Option<PositionKey> {
        Some((
            raw.get_type(),
            raw.raw().clone(),
            raw.get_position_marker()?.working_loc(),
        ))
    }

    pub(crate) fn new(raws: &[ErasedSegment]) -> Self {
        let mut index = Self::default();
        for (idx, raw) in raws.iter().enumerate() {
            index.ids.entry(raw.id()).or_insert(idx);
            if let Some(key) = Self::key(raw) {
                index.positions.entry(key).or_insert(idx);
            }
        }
        index
    }

    pub(crate) fn first(&self, raw: &ErasedSegment) -> Option<usize> {
        let by_position = Self::key(raw).and_then(|key| self.positions.get(&key));
        self.ids
            .get(&raw.id())
            .into_iter()
            .chain(by_position)
            .copied()
            .min()
    }
}

#[test]
fn raw_indices_match_first_equal_segment() {
    use crate::core::test_functions::parse_ansi_string;
    let mut raws = parse_ansi_string("SELECT a, b FROM t\n").get_raw_segments();
    raws.extend_from_within(..);
    let index = RawIndices::new(&raws);
    for raw in &raws {
        assert_eq!(index.first(raw), raws.iter().position(|other| other == raw));
    }
}

/// Return a list of fixes from an iterable of LintResult.
pub fn fixes_from_results(
    results: impl Iterator<Item = LintResult>,
) -> impl Iterator<Item = LintFix> {
    results.flat_map(|result| result.fixes)
}

pub fn pretty_segment_name(segment: &ErasedSegment) -> String {
    if segment.is_type(SyntaxKind::Symbol) {
        format!(
            "{} {:?}",
            segment.get_type().as_str().replace('_', " "),
            segment.raw()
        )
    } else if segment.is_type(SyntaxKind::Keyword) {
        format!("{:?} keyword", segment.raw())
    } else {
        segment.get_type().as_str().replace('_', " ")
    }
}

/// Given a raw segment, deduce the indent of its line.
pub fn deduce_line_indent(raw_segment: &ErasedSegment, root_segment: &ErasedSegment) -> SmolStr {
    let mut indent_seg = None;
    let raw_segments = root_segment.get_raw_segments();
    let seg_idx = raw_segments.iter().position(|seg| seg == raw_segment);
    if let Some(idx) = seg_idx {
        for seg in raw_segments[..=idx].iter().rev() {
            if seg.is_code() {
                indent_seg = None;
            } else if seg.is_type(SyntaxKind::Whitespace) {
                indent_seg = Some(seg);
            } else if seg.is_type(SyntaxKind::Newline) {
                break;
            }
        }
    }

    indent_seg.map(|seg| seg.raw().clone()).unwrap_or_default()
}
