use fancy_regex::Regex;
use hashbrown::HashSet;
use smol_str::SmolStr;

use super::context::ParseContext;
use super::match_result::{MatchResult, Matched, Span};
use super::matchable::{Matchable, MatchableCacheKey, MatchableTrait, next_matchable_cache_key};
use super::segments::ErasedSegment;
use crate::dialects::syntax::{SyntaxKind, SyntaxSet};
use crate::errors::SQLParseError;

#[derive(Debug, Clone, PartialEq)]
pub struct TypedParser {
    template: SyntaxKind,
    target_types: SyntaxSet,
    kind: SyntaxKind,
    optional: bool,
    cache_key: MatchableCacheKey,
}

impl TypedParser {
    pub fn new(template: SyntaxKind, kind: SyntaxKind) -> Self {
        // Match both the lexer token kind and the kind emitted by this parser.
        // This allows fixed segments to be rematched during fix validation.
        let target_types = SyntaxSet::new(&[template, kind]);

        Self {
            template,
            kind,
            target_types,
            optional: false,
            cache_key: next_matchable_cache_key(),
        }
    }

    pub fn is_first_match(&self, segment: &ErasedSegment) -> bool {
        self.target_types.contains(segment.get_type())
    }
}

impl MatchableTrait for TypedParser {
    fn get_type(&self) -> SyntaxKind {
        self.kind
    }

    fn elements(&self) -> &[Matchable] {
        &[]
    }

    fn simple(
        &self,
        parse_context: &ParseContext,
        crumbs: Option<Vec<&str>>,
    ) -> Option<(HashSet<String>, SyntaxSet)> {
        let _ = (parse_context, crumbs);
        (HashSet::new(), self.target_types.clone()).into()
    }

    fn match_segments(
        &self,
        segments: &[ErasedSegment],
        idx: u32,
        _parse_context: &mut ParseContext,
    ) -> Result<MatchResult, SQLParseError> {
        let segment = &segments[idx as usize];
        if self.is_first_match(segment) {
            return Ok(MatchResult {
                span: Span {
                    start: idx,
                    end: idx + 1,
                },
                matched: Matched::Newtype(self.kind).into(),
                insert_segments: Vec::new(),
                child_matches: Vec::new(),
            });
        }

        Ok(MatchResult::empty_at(idx))
    }

    fn cache_key(&self) -> MatchableCacheKey {
        self.cache_key
    }
}

#[cfg(test)]
mod tests {
    use super::TypedParser;
    use crate::dialects::syntax::SyntaxKind;
    use crate::parser::segments::{SegmentBuilder, Tables};

    #[test]
    fn typed_parser_matches_input_and_emitted_kinds() {
        let tables = Tables::default();
        let parser = TypedParser::new(SyntaxKind::Word, SyntaxKind::NakedIdentifier);
        let input = SegmentBuilder::token(tables.next_id(), "foo", SyntaxKind::Word).finish();
        let emitted =
            SegmentBuilder::token(tables.next_id(), "foo", SyntaxKind::NakedIdentifier).finish();

        assert!(parser.is_first_match(&input));
        assert!(parser.is_first_match(&emitted));
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodeParser {
    cache_key: MatchableCacheKey,
}

impl CodeParser {
    pub fn new() -> Self {
        Self {
            cache_key: next_matchable_cache_key(),
        }
    }
}

impl Default for CodeParser {
    fn default() -> Self {
        Self::new()
    }
}

impl MatchableTrait for CodeParser {
    fn elements(&self) -> &[Matchable] {
        &[]
    }

    fn simple(
        &self,
        _parse_context: &ParseContext,
        _crumbs: Option<Vec<&str>>,
    ) -> Option<(HashSet<String>, SyntaxSet)> {
        None
    }

    fn match_segments(
        &self,
        segments: &[ErasedSegment],
        idx: u32,
        _parse_context: &mut ParseContext,
    ) -> Result<MatchResult, SQLParseError> {
        if idx as usize >= segments.len() {
            return Ok(MatchResult::empty_at(idx));
        }

        if segments[idx as usize].is_code() {
            return Ok(MatchResult::from_span(idx, idx + 1));
        }

        Ok(MatchResult::empty_at(idx))
    }

    fn cache_key(&self) -> MatchableCacheKey {
        self.cache_key
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StringParser {
    template: String,
    simple: HashSet<String>,
    kind: SyntaxKind,
    optional: bool,
    cache_key: MatchableCacheKey,
}

impl StringParser {
    pub fn new(template: &str, kind: SyntaxKind) -> StringParser {
        let template_upper = template.to_uppercase();
        let simple_set = [template_upper.clone()].into();

        StringParser {
            template: template_upper,
            simple: simple_set,
            kind,
            optional: false,
            cache_key: next_matchable_cache_key(),
        }
    }
}

impl MatchableTrait for StringParser {
    fn get_type(&self) -> SyntaxKind {
        self.kind
    }

    fn elements(&self) -> &[Matchable] {
        &[]
    }

    fn is_optional(&self) -> bool {
        self.optional
    }

    fn simple(
        &self,
        _parse_context: &ParseContext,
        _crumbs: Option<Vec<&str>>,
    ) -> Option<(HashSet<String>, SyntaxSet)> {
        (self.simple.clone(), SyntaxSet::EMPTY).into()
    }

    fn match_segments(
        &self,
        segments: &[ErasedSegment],
        idx: u32,
        _parse_context: &mut ParseContext,
    ) -> Result<MatchResult, SQLParseError> {
        let segment = &segments[idx as usize];

        if segment.is_code()
            && !segment.get_type().is_client_text()
            && self.template.eq_ignore_ascii_case(segment.raw())
        {
            return Ok(MatchResult {
                span: Span {
                    start: idx,
                    end: idx + 1,
                },
                matched: Matched::Newtype(self.kind).into(),
                insert_segments: Vec::new(),
                child_matches: Vec::new(),
            });
        }

        Ok(MatchResult::empty_at(idx))
    }

    fn cache_key(&self) -> MatchableCacheKey {
        self.cache_key
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseFold {
    Upper,
    Lower,
}

impl CaseFold {
    pub fn apply(self, value: &str) -> String {
        match self {
            Self::Upper => value.to_uppercase(),
            Self::Lower => value.to_lowercase(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RegexParser {
    pub template: Regex,
    pub anti_template: Option<Regex>,
    pub casefold: Option<CaseFold>,
    pub ignore_case: bool,
    kind: SyntaxKind,
    cache_key: MatchableCacheKey,
}

impl PartialEq for RegexParser {
    fn eq(&self, other: &Self) -> bool {
        self.template.as_str() == other.template.as_str()
            && self
                .anti_template
                .as_ref()
                .zip(other.anti_template.as_ref())
                .is_some_and(|(lhs, rhs)| lhs.as_str() == rhs.as_str())
            && self.casefold == other.casefold
            && self.ignore_case == other.ignore_case
            && self.kind == other.kind
    }
}

impl RegexParser {
    pub fn new(template: &str, kind: SyntaxKind) -> Self {
        let template_pattern = Regex::new(&format!("(?i){template}")).unwrap();

        Self {
            template: template_pattern,
            anti_template: None,
            casefold: None,
            ignore_case: true,
            kind,
            cache_key: next_matchable_cache_key(),
        }
    }

    pub fn anti_template(mut self, anti_template: &str) -> Self {
        let anti_template = if self.ignore_case {
            format!("(?i){anti_template}")
        } else {
            anti_template.to_owned()
        };
        self.anti_template = Regex::new(&anti_template).unwrap().into();
        self
    }

    pub fn ignore_case(mut self, ignore_case: bool) -> Self {
        if self.ignore_case == ignore_case {
            return self;
        }

        let template = self
            .template
            .as_str()
            .strip_prefix("(?i)")
            .unwrap_or(self.template.as_str());
        let template = if ignore_case {
            format!("(?i){template}")
        } else {
            template.to_owned()
        };
        self.template = Regex::new(&template).unwrap();

        if let Some(anti_template) = &self.anti_template {
            let anti_template = anti_template
                .as_str()
                .strip_prefix("(?i)")
                .unwrap_or(anti_template.as_str());
            let anti_template = if ignore_case {
                format!("(?i){anti_template}")
            } else {
                anti_template.to_owned()
            };
            self.anti_template = Regex::new(&anti_template).unwrap().into();
        }

        self.ignore_case = ignore_case;
        self
    }

    pub fn casefold(mut self, casefold: CaseFold) -> Self {
        self.casefold = Some(casefold);
        self
    }
}

impl MatchableTrait for RegexParser {
    fn get_type(&self) -> SyntaxKind {
        self.kind
    }

    fn elements(&self) -> &[Matchable] {
        &[]
    }

    fn simple(
        &self,
        _parse_context: &ParseContext,
        _crumbs: Option<Vec<&str>>,
    ) -> Option<(HashSet<String>, SyntaxSet)> {
        // Does this matcher support a uppercase hash matching route?
        // Regex segment does NOT for now. We might need to later for efficiency.
        None
    }

    fn match_segments(
        &self,
        segments: &[ErasedSegment],
        idx: u32,
        _parse_context: &mut ParseContext,
    ) -> Result<MatchResult, SQLParseError> {
        let segment = &segments[idx as usize];
        if segment.get_type().is_client_text() {
            return Ok(MatchResult::empty_at(idx));
        }
        let segment_raw = if self.ignore_case {
            SmolStr::from_iter(segment.raw().chars().map(|ch| ch.to_ascii_uppercase()))
        } else {
            SmolStr::new(segment.raw())
        };
        if let Some(result) = self.template.find(segment_raw.as_str()).ok().flatten()
            && result.as_str() == segment_raw.as_str()
            && !self.anti_template.as_ref().is_some_and(|anti_template| {
                anti_template
                    .is_match(segment_raw.as_str())
                    .unwrap_or_default()
            })
        {
            return Ok(MatchResult {
                span: Span {
                    start: idx,
                    end: idx + 1,
                },
                matched: Matched::Newtype(self.kind).into(),
                insert_segments: Vec::new(),
                child_matches: Vec::new(),
            });
        }

        Ok(MatchResult::empty_at(idx))
    }

    fn cache_key(&self) -> MatchableCacheKey {
        self.cache_key
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MultiStringParser {
    templates: HashSet<String>,
    simple: HashSet<String>,
    kind: SyntaxKind,
    cache: MatchableCacheKey,
}

impl MultiStringParser {
    pub fn new(templates: Vec<String>, kind: SyntaxKind) -> Self {
        let templates = templates
            .iter()
            .map(|template| template.to_ascii_uppercase())
            .collect::<HashSet<String>>();

        let _simple = templates.clone();

        Self {
            templates: templates.into_iter().collect(),
            simple: _simple.into_iter().collect(),
            kind,
            cache: next_matchable_cache_key(),
        }
    }
}

impl MatchableTrait for MultiStringParser {
    fn get_type(&self) -> SyntaxKind {
        self.kind
    }

    fn elements(&self) -> &[Matchable] {
        &[]
    }

    fn is_optional(&self) -> bool {
        todo!()
    }

    fn simple(
        &self,
        _parse_context: &ParseContext,
        _crumbs: Option<Vec<&str>>,
    ) -> Option<(HashSet<String>, SyntaxSet)> {
        (self.simple.clone(), SyntaxSet::EMPTY).into()
    }

    fn match_segments(
        &self,
        segments: &[ErasedSegment],
        idx: u32,
        _parse_context: &mut ParseContext,
    ) -> Result<MatchResult, SQLParseError> {
        let segment = &segments[idx as usize];

        if segment.is_code()
            && !segment.get_type().is_client_text()
            && self.templates.contains(&segment.raw().to_ascii_uppercase())
        {
            return Ok(MatchResult {
                span: Span {
                    start: idx,
                    end: idx + 1,
                },
                matched: Matched::Newtype(self.kind).into(),
                ..<_>::default()
            });
        }

        Ok(MatchResult::empty_at(idx))
    }

    fn cache_key(&self) -> MatchableCacheKey {
        self.cache
    }
}
