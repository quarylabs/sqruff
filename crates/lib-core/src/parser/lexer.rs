use std::borrow::Cow;
use std::fmt::Debug;
use std::ops::Range;
use std::str::Chars;
use std::sync::Arc;

use std::collections::HashMap;

use smol_str::SmolStr;

use super::markers::PositionMarker;
use super::segments::{BlockType, ErasedSegment, SegmentBuilder, Tables, TemplateInfo};
use crate::dialects::Dialect;
use crate::dialects::init::DialectKind;
use crate::dialects::syntax::SyntaxKind;
use crate::errors::SQLLexError;
use crate::slice_helpers::{is_zero_slice, offset_slice};
use crate::templaters::{TemplateSliceKind, TemplatedFile, TemplatedFileSlice};

type RegexCacheFactory = Box<dyn Fn() -> regex_automata::meta::Cache + Send + Sync>;
type RegexCachePool =
    regex_automata::util::pool::Pool<regex_automata::meta::Cache, RegexCacheFactory>;

/// An element matched during lexing.
#[derive(Debug, Clone)]
pub struct Element<'a> {
    name: &'static str,
    text: Cow<'a, str>,
    syntax_kind: SyntaxKind,
}

impl<'a> Element<'a> {
    fn new(name: &'static str, syntax_kind: SyntaxKind, text: impl Into<Cow<'a, str>>) -> Self {
        Self {
            name,
            syntax_kind,
            text: text.into(),
        }
    }
}

/// A LexedElement, bundled with it's position in the templated file.
#[derive(Debug)]
pub struct TemplateElement<'a> {
    raw: Cow<'a, str>,
    template_slice: Range<usize>,
    matcher: Info,
}

#[derive(Debug)]
struct Info {
    name: &'static str,
    syntax_kind: SyntaxKind,
}

impl<'a> TemplateElement<'a> {
    /// Make a TemplateElement from a LexedElement.
    pub fn from_element(element: Element<'a>, template_slice: Range<usize>) -> Self {
        TemplateElement {
            raw: element.text,
            template_slice,
            matcher: Info {
                name: element.name,
                syntax_kind: element.syntax_kind,
            },
        }
    }

    pub fn to_segment(
        &self,
        pos_marker: PositionMarker,
        subslice: Option<Range<usize>>,
    ) -> ErasedSegment {
        let slice = subslice.map_or_else(|| self.raw.as_ref(), |slice| &self.raw[slice]);
        SegmentBuilder::token(0, slice, self.matcher.syntax_kind)
            .with_position(pos_marker)
            .finish()
    }
}

/// A class to hold matches from the lexer.
#[derive(Debug)]
pub struct Match<'a> {
    pub forward_string: &'a str,
    pub elements: Vec<Element<'a>>,
}

#[derive(Debug, Clone)]
pub struct Matcher {
    pattern: Pattern,
    subdivider: Option<Pattern>,
    trim_post_subdivide: Option<Pattern>,
}

impl Matcher {
    pub const fn new(pattern: Pattern) -> Self {
        Self {
            pattern,
            subdivider: None,
            trim_post_subdivide: None,
        }
    }

    pub const fn string(
        name: &'static str,
        pattern: &'static str,
        syntax_kind: SyntaxKind,
    ) -> Self {
        Self::new(Pattern::string(name, pattern, syntax_kind))
    }

    #[track_caller]
    pub fn regex(name: &'static str, pattern: &'static str, syntax_kind: SyntaxKind) -> Self {
        Self::new(Pattern::regex(name, pattern, syntax_kind))
    }

    pub fn native(name: &'static str, f: fn(&mut Cursor) -> bool, syntax_kind: SyntaxKind) -> Self {
        Self::new(Pattern::native(name, f, syntax_kind))
    }

    #[track_caller]
    pub fn legacy(
        name: &'static str,
        starts_with: fn(&str) -> bool,
        pattern: &'static str,
        syntax_kind: SyntaxKind,
    ) -> Self {
        Self::new(Pattern::legacy(name, starts_with, pattern, syntax_kind))
    }

    pub fn subdivider(mut self, subdivider: Pattern) -> Self {
        assert!(matches!(
            self.pattern.kind,
            SearchPatternKind::Legacy(_, _) | SearchPatternKind::Native(_)
        ));
        self.subdivider = Some(subdivider);
        self
    }

    pub fn post_subdivide(mut self, trim_post_subdivide: Pattern) -> Self {
        assert!(matches!(
            self.pattern.kind,
            SearchPatternKind::Legacy(_, _) | SearchPatternKind::Native(_)
        ));
        self.trim_post_subdivide = Some(trim_post_subdivide);
        self
    }

    pub fn name(&self) -> &'static str {
        self.pattern.name
    }

    pub(crate) fn segment_types(&self) -> impl Iterator<Item = SyntaxKind> + '_ {
        std::iter::once(&self.pattern)
            .chain(self.subdivider.iter())
            .chain(self.trim_post_subdivide.iter())
            .map(|pattern| pattern.syntax_kind)
    }

    #[track_caller]
    pub fn matches<'a>(&self, forward_string: &'a str) -> Match<'a> {
        match self.pattern.matches(forward_string) {
            Some(matched) => {
                let new_elements = self.subdivide(matched, self.pattern.syntax_kind);

                Match {
                    forward_string: &forward_string[matched.len()..],
                    elements: new_elements,
                }
            }
            None => Match {
                forward_string,
                elements: Vec::new(),
            },
        }
    }

    fn subdivide<'a>(&self, matched: &'a str, matched_kind: SyntaxKind) -> Vec<Element<'a>> {
        match &self.subdivider {
            Some(subdivider) => {
                let mut elem_buff = Vec::new();
                let mut str_buff = matched;

                while !str_buff.is_empty() {
                    let Some(div_pos) = subdivider.search(str_buff) else {
                        let mut trimmed_elems = self.trim_match(str_buff);
                        elem_buff.append(&mut trimmed_elems);
                        break;
                    };

                    let mut trimmed_elems = self.trim_match(&str_buff[..div_pos.start]);
                    let div_elem = Element::new(
                        subdivider.name,
                        subdivider.syntax_kind,
                        &str_buff[div_pos.start..div_pos.end],
                    );

                    elem_buff.append(&mut trimmed_elems);
                    elem_buff.push(div_elem);

                    str_buff = &str_buff[div_pos.end..];
                }

                elem_buff
            }
            None => {
                vec![Element::new(self.name(), matched_kind, matched)]
            }
        }
    }

    fn trim_match<'a>(&self, matched_str: &'a str) -> Vec<Element<'a>> {
        let Some(trim_post_subdivide) = &self.trim_post_subdivide else {
            return Vec::new();
        };

        let mk_element = |text| {
            Element::new(
                trim_post_subdivide.name,
                trim_post_subdivide.syntax_kind,
                text,
            )
        };

        let mut elem_buff = Vec::new();
        let mut content_buff = String::new();
        let mut str_buff = matched_str;

        while !str_buff.is_empty() {
            let Some(trim_pos) = trim_post_subdivide.search(str_buff) else {
                break;
            };

            let start = trim_pos.start;
            let end = trim_pos.end;

            if start == 0 {
                elem_buff.push(mk_element(&str_buff[..end]));
                str_buff = str_buff[end..].into();
            } else if end == str_buff.len() {
                let raw = format!("{}{}", content_buff, &str_buff[..start]);

                elem_buff.push(Element::new(
                    self.pattern.name,
                    self.pattern.syntax_kind,
                    raw,
                ));
                elem_buff.push(mk_element(&str_buff[start..end]));

                content_buff.clear();
                str_buff = "";
            } else {
                content_buff.push_str(&str_buff[..end]);
                str_buff = &str_buff[end..];
            }
        }

        if !content_buff.is_empty() || !str_buff.is_empty() {
            let raw = format!("{content_buff}{str_buff}");
            elem_buff.push(Element::new(
                self.pattern.name,
                self.pattern.syntax_kind,
                raw,
            ));
        }

        elem_buff
    }
}

#[derive(Debug, Clone)]
pub struct Pattern {
    name: &'static str,
    syntax_kind: SyntaxKind,
    kind: SearchPatternKind,
}

#[derive(Debug, Clone)]
pub enum SearchPatternKind {
    String(&'static str),
    Regex(&'static str),
    Native(fn(&mut Cursor) -> bool),
    Legacy(fn(&str) -> bool, fancy_regex::Regex),
}

impl Pattern {
    pub const fn string(
        name: &'static str,
        template: &'static str,
        syntax_kind: SyntaxKind,
    ) -> Self {
        Self {
            name,
            syntax_kind,
            kind: SearchPatternKind::String(template),
        }
    }

    #[track_caller]
    pub fn regex(name: &'static str, regex: &'static str, syntax_kind: SyntaxKind) -> Self {
        #[cfg(debug_assertions)]
        if regex_automata::dfa::regex::Regex::new(regex).is_err() {
            panic!("Invalid regex pattern: {}", std::panic::Location::caller());
        }

        Self {
            name,
            syntax_kind,
            kind: SearchPatternKind::Regex(regex),
        }
    }

    pub fn native(name: &'static str, f: fn(&mut Cursor) -> bool, syntax_kind: SyntaxKind) -> Self {
        Self {
            name,
            syntax_kind,
            kind: SearchPatternKind::Native(f),
        }
    }

    #[track_caller]
    pub fn legacy(
        name: &'static str,
        starts_with: fn(&str) -> bool,
        regex: &'static str,
        syntax_kind: SyntaxKind,
    ) -> Self {
        let regex = format!("^{regex}");
        Self {
            name,
            syntax_kind,
            kind: SearchPatternKind::Legacy(starts_with, fancy_regex::Regex::new(&regex).unwrap()),
        }
    }

    /// A regex used only for searching inside an already matched lexer span.
    /// Unlike `legacy`, it must not be anchored to the start of that span.
    pub fn search_regex(name: &'static str, regex: &'static str, syntax_kind: SyntaxKind) -> Self {
        Self {
            name,
            syntax_kind,
            kind: SearchPatternKind::Legacy(|_| true, fancy_regex::Regex::new(regex).unwrap()),
        }
    }

    fn matches<'a>(&self, forward_string: &'a str) -> Option<&'a str> {
        match self.kind {
            SearchPatternKind::String(template) => {
                if forward_string.starts_with(template) {
                    return Some(template);
                }
            }
            SearchPatternKind::Legacy(f, ref template) => {
                if !f(forward_string) {
                    return None;
                }

                if let Ok(Some(matched)) = template.find(forward_string)
                    && matched.start() == 0
                {
                    return Some(matched.as_str());
                }
            }
            SearchPatternKind::Native(f) => {
                let mut cursor = Cursor::new(forward_string);
                return f(&mut cursor).then(|| cursor.lexed());
            }
            _ => unreachable!(),
        };

        None
    }

    fn search(&self, forward_string: &str) -> Option<Range<usize>> {
        match &self.kind {
            SearchPatternKind::String(template) => forward_string
                .find(template)
                .map(|start| start..start + template.len()),
            SearchPatternKind::Legacy(_, template) => {
                if let Ok(Some(matched)) = template.find(forward_string) {
                    return Some(matched.range());
                }
                None
            }
            _ => unreachable!("{:?}", self.kind),
        }
    }
}

pub struct Cursor<'text> {
    text: &'text str,
    chars: Chars<'text>,
}

impl<'text> Cursor<'text> {
    const EOF: char = '\0';

    fn new(text: &'text str) -> Self {
        Self {
            text,
            chars: text.chars(),
        }
    }

    pub fn peek(&self) -> char {
        self.chars.clone().next().unwrap_or(Self::EOF)
    }

    pub fn peek_next(&self) -> char {
        self.chars.clone().nth(1).unwrap_or(Self::EOF)
    }

    pub fn shift(&mut self) -> char {
        self.chars.next().unwrap_or(Self::EOF)
    }

    pub fn shift_while(&mut self, f: impl Fn(char) -> bool + Copy) {
        while self.peek() != Self::EOF && f(self.peek()) {
            self.shift();
        }
    }

    fn lexed(&self) -> &'text str {
        let len = self.text.len() - self.chars.as_str().len();
        &self.text[..len]
    }
}

pub fn nested_block_comment(cursor: &mut Cursor) -> bool {
    if cursor.peek() != '/' || cursor.peek_next() != '*' {
        return false;
    }
    cursor.shift();
    cursor.shift();
    let mut depth = 1;
    loop {
        let ch = cursor.peek();
        if ch == Cursor::EOF {
            return false;
        }
        if ch == '/' && cursor.peek_next() == '*' {
            cursor.shift();
            cursor.shift();
            depth += 1;
            continue;
        }
        if ch == '*' && cursor.peek_next() == '/' {
            cursor.shift();
            cursor.shift();
            depth -= 1;
            if depth == 0 {
                return true;
            }
            continue;
        }
        cursor.shift();
    }
}

mod mysql;

/// The Lexer class actually does the lexing step.
#[derive(Debug, Clone)]
pub struct Lexer {
    syntax_map: Vec<(&'static str, SyntaxKind)>,
    regex: regex_automata::meta::Regex,
    regex_caches: Arc<RegexCachePool>,
    matchers: Vec<Matcher>,
    mysql_client: Option<DialectKind>,
    last_resort_lexer: Matcher,
}

impl<'a> From<&'a Dialect> for Lexer {
    fn from(dialect: &'a Dialect) -> Self {
        let mut lexer = Lexer::new(dialect.lexer_matchers());
        if matches!(dialect.name, DialectKind::Mysql | DialectKind::Mariadb) {
            lexer.mysql_client = Some(dialect.name);
        }
        lexer
    }
}

impl Lexer {
    /// Create a new lexer.
    pub(crate) fn new(lexer_matchers: &[Matcher]) -> Self {
        let mut patterns = Vec::new();
        let mut syntax_map = Vec::new();
        let mut matchers = Vec::new();

        for matcher in lexer_matchers {
            match matcher.pattern.kind {
                SearchPatternKind::String(pattern) | SearchPatternKind::Regex(pattern) => {
                    let pattern = if matches!(matcher.pattern.kind, SearchPatternKind::String(_)) {
                        fancy_regex::escape(pattern)
                    } else {
                        pattern.into()
                    };

                    patterns.push(pattern);
                    syntax_map.push((matcher.pattern.name, matcher.pattern.syntax_kind));
                }
                SearchPatternKind::Legacy(_, _) | SearchPatternKind::Native(_) => {
                    matchers.push(matcher.clone());
                }
            }
        }

        let regex = regex_automata::meta::Regex::new_many(&patterns).unwrap();
        let cache_regex = regex.clone();
        let cache_factory: RegexCacheFactory = Box::new(move || cache_regex.create_cache());

        Lexer {
            syntax_map,
            matchers,
            regex,
            regex_caches: Arc::new(RegexCachePool::new(cache_factory)),
            mysql_client: None,
            last_resort_lexer: Matcher::legacy(
                "<unlexable>",
                |_| true,
                r"[^\t\n.]*",
                SyntaxKind::Unlexable,
            ),
        }
    }

    pub fn lex(
        &self,
        tables: &Tables,
        template: impl Into<TemplatedFile>,
    ) -> (Vec<ErasedSegment>, Vec<SQLLexError>) {
        let template = template.into();
        let mut str_buff = template.templated_str.as_deref().unwrap();

        // Lex the string to get a tuple of LexedElement
        let mut element_buffer: Vec<Element> = Vec::new();
        // The convenience search API checks out a regex cache for every token.
        // Hold one cache for this lexing pass instead, while the pool still
        // permits separate files to be lexed concurrently.
        let mut regex_cache = self.regex_caches.get();

        if let Some(client) = self.mysql_client {
            element_buffer = mysql::Script::new(str_buff, client).lex(self, &mut regex_cache);
        } else {
            loop {
                let mut res = self.lex_match(str_buff, &mut regex_cache);
                element_buffer.append(&mut res.elements);

                if res.forward_string.is_empty() {
                    break;
                }

                // Preserve an otherwise unlexable span so it can produce a violation.
                str_buff = res.forward_string;
                let mut resort_res = self.last_resort_lexer.matches(str_buff);
                if resort_res.elements.is_empty() {
                    break;
                }

                str_buff = resort_res.forward_string;
                element_buffer.append(&mut resort_res.elements);
            }
        }

        // Return the cache before the template-to-segment mapping work.
        drop(regex_cache);

        // Map tuple LexedElement to list of TemplateElement.
        // This adds the template_slice to the object.
        let templated_buffer = Lexer::map_template_slices(element_buffer, &template);
        // Turn lexed elements into segments.
        let mut segments = self.elements_to_segments(templated_buffer, &template);

        for seg in &mut segments {
            seg.get_mut().set_id(tables.next_id())
        }

        let violations = Self::violations_from_segments(&segments);
        (segments, violations)
    }

    /// Generate any lexing errors for any un-lex-ables.
    ///
    fn violations_from_segments(segments: &[ErasedSegment]) -> Vec<SQLLexError> {
        segments
            .iter()
            .filter(|s| s.is_type(SyntaxKind::Unlexable))
            .map(|s| {
                SQLLexError::new(
                    format!(
                        "Unable to lex characters: {}",
                        python_repr_str(&truncate_like_python(s.raw().as_str()))
                    ),
                    s.get_position_marker().unwrap().clone(),
                )
            })
            .collect()
    }

    /// Iteratively match strings using the selection of sub-matchers.
    fn lex_match<'b>(
        &self,
        mut forward_string: &'b str,
        regex_cache: &mut regex_automata::meta::Cache,
    ) -> Match<'b> {
        let mut elem_buff = Vec::new();

        'main: loop {
            // A client command can change how the very next token is read.
            if forward_string.is_empty() || (self.mysql_client.is_some() && !elem_buff.is_empty()) {
                return Match {
                    forward_string,
                    elements: elem_buff,
                };
            }

            for matcher in &self.matchers {
                let mut match_result = matcher.matches(forward_string);

                if !match_result.elements.is_empty() {
                    elem_buff.append(&mut match_result.elements);
                    forward_string = match_result.forward_string;
                    continue 'main;
                }
            }

            let input =
                regex_automata::Input::new(forward_string).anchored(regex_automata::Anchored::Yes);

            if let Some(match_) = self.regex.search_half_with(regex_cache, &input) {
                let (name, kind) = self.syntax_map[match_.pattern().as_usize()];
                let end = match_.offset();

                elem_buff.push(Element::new(name, kind, &forward_string[..end]));
                forward_string = &forward_string[end..];

                continue 'main;
            }

            return Match {
                forward_string,
                elements: elem_buff,
            };
        }
    }

    /// Create a tuple of TemplateElement from a tuple of LexedElement.
    ///
    /// This adds slices in the templated file to the original lexed
    /// elements. We'll need this to work out the position in the source
    /// file.
    /// TODO Can this vec be turned into an iterator and return iterator to make
    /// lazy?
    fn map_template_slices<'b>(
        elements: Vec<Element<'b>>,
        template: &TemplatedFile,
    ) -> Vec<TemplateElement<'b>> {
        let mut idx = 0;
        let mut templated_buff: Vec<TemplateElement> = Vec::with_capacity(elements.len());

        for element in elements {
            let template_slice = offset_slice(idx, element.text.len());
            idx += element.text.len();

            let templated_string = template.templated();
            if templated_string[template_slice.clone()] != element.text {
                panic!(
                    "Template and lexed elements do not match. This should never happen {:?} != \
                     {:?}",
                    element.text, &templated_string[template_slice]
                );
            }

            templated_buff.push(TemplateElement::from_element(element, template_slice));
        }

        templated_buff
    }

    /// Convert a tuple of lexed elements into a tuple of segments.
    fn elements_to_segments(
        &self,
        elements: Vec<TemplateElement>,
        templated_file: &TemplatedFile,
    ) -> Vec<ErasedSegment> {
        let mut segments = iter_segments(elements, templated_file);

        // Add an end of file marker
        let position_maker = match segments.last() {
            Some(segment) => segment.get_position_marker().unwrap().end_point_marker(),
            None => PositionMarker::from_point(0, 0, templated_file.clone(), None, None),
        };

        segments.push(
            SegmentBuilder::token(0, "", SyntaxKind::EndOfFile)
                .with_position(position_maker)
                .finish(),
        );

        segments
    }
}

/// Match Python's `raw[:10] + "..." if len(raw) > 9 else raw` by Unicode codepoint.
fn truncate_like_python(raw: &str) -> String {
    if raw.chars().count() > 9 {
        let mut truncated: String = raw.chars().take(10).collect();
        truncated.push_str("...");
        truncated
    } else {
        raw.to_string()
    }
}

/// Quote and escape unlexable text like Python's `repr()`.
fn python_repr_str(s: &str) -> String {
    let quote_char = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };

    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote_char);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote_char => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() || (c.is_whitespace() && c != ' ') => {
                let cp = c as u32;
                if cp <= 0xff {
                    out.push_str(&format!("\\x{cp:02x}"));
                } else if cp <= 0xffff {
                    out.push_str(&format!("\\u{cp:04x}"));
                } else {
                    out.push_str(&format!("\\U{cp:08x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push(quote_char);
    out
}

/// Tracks template block nesting, pairing block tags with a shared uuid so the
/// linter can treat matching `{% .. %}` / `{% end.. %}` tags consistently.
#[derive(Default)]
struct BlockTracker {
    stack: Vec<u32>,
    map: HashMap<(usize, usize), u32>,
    next: u32,
}

impl BlockTracker {
    fn enter(&mut self, src: Range<usize>) {
        let key = (src.start, src.end);
        let uuid = match self.map.get(&key) {
            Some(&u) => u,
            None => {
                let id = self.next;
                self.next += 1;
                self.map.insert(key, id);
                id
            }
        };
        self.stack.push(uuid);
    }

    fn exit(&mut self) {
        self.stack.pop();
    }

    fn top(&self) -> Option<u32> {
        self.stack.last().copied()
    }
}

fn block_type_from(kind: TemplateSliceKind) -> BlockType {
    match kind {
        TemplateSliceKind::Literal => BlockType::Literal,
        TemplateSliceKind::Templated => BlockType::Templated,
        TemplateSliceKind::Escaped => BlockType::Templated,
        TemplateSliceKind::Comment => BlockType::Comment,
        TemplateSliceKind::BlockStart => BlockType::BlockStart,
        TemplateSliceKind::BlockMid => BlockType::BlockMid,
        TemplateSliceKind::BlockEnd => BlockType::BlockEnd,
    }
}

fn make_template_segment(
    kind: SyntaxKind,
    block_type: BlockType,
    block_uuid: Option<u32>,
    source_str: SmolStr,
    is_template: bool,
    position: PositionMarker,
) -> ErasedSegment {
    SegmentBuilder::token(0, "", kind)
        .with_template_info(TemplateInfo {
            block_type,
            block_uuid,
            source_str,
            is_template,
        })
        .with_position(position)
        .finish()
}

fn make_placeholder(
    block_type: BlockType,
    block_uuid: Option<u32>,
    source_str: SmolStr,
    source_slice: Range<usize>,
    templated_slice: Range<usize>,
    templated_file: &TemplatedFile,
) -> ErasedSegment {
    let position = PositionMarker::new(
        source_slice,
        templated_slice,
        templated_file.clone(),
        None,
        None,
    );
    make_template_segment(
        SyntaxKind::Placeholder,
        block_type,
        block_uuid,
        source_str,
        false,
        position,
    )
}

/// A template-introduced indent/dedent meta.
fn make_template_meta(
    kind: SyntaxKind,
    block_uuid: Option<u32>,
    source_point: usize,
    templated_point: usize,
    templated_file: &TemplatedFile,
) -> ErasedSegment {
    let position = PositionMarker::from_point(
        source_point,
        templated_point,
        templated_file.clone(),
        None,
        None,
    );
    make_template_segment(
        kind,
        BlockType::Templated,
        block_uuid,
        "".into(),
        true,
        position,
    )
}

/// Generate placeholder and loop segments for a zero-length template slice:
/// backward jumps (`TemplateLoop`), blocks, forward jumps and other unrendered
/// template elements. Mirrors SQLFluff's `_handle_zero_length_slice`.
fn handle_zero_length_slice(
    tfs: &TemplatedFileSlice,
    next_tfs: Option<&TemplatedFileSlice>,
    block_stack: &mut BlockTracker,
    templated_file: &TemplatedFile,
) -> Vec<ErasedSegment> {
    let mut out = Vec::new();
    let is_block = matches!(
        tfs.slice_type,
        TemplateSliceKind::BlockStart | TemplateSliceKind::BlockMid | TemplateSliceKind::BlockEnd
    );

    if is_block {
        // Backward jump -> loop marker, wrapped in template dedent/indent.
        if let Some(next) = next_tfs
            && next.source_slice.start < tfs.source_slice.start
        {
            let (sp, tp) = (tfs.source_slice.start, tfs.templated_slice.start);
            out.push(make_template_meta(
                SyntaxKind::Dedent,
                None,
                sp,
                tp,
                templated_file,
            ));
            out.push(make_template_segment(
                SyntaxKind::TemplateLoop,
                BlockType::Templated,
                block_stack.top(),
                "".into(),
                false,
                PositionMarker::from_point(sp, tp, templated_file.clone(), None, None),
            ));
            out.push(make_template_meta(
                SyntaxKind::Indent,
                None,
                sp,
                tp,
                templated_file,
            ));
            return out;
        }

        if tfs.slice_type == TemplateSliceKind::BlockStart {
            block_stack.enter(tfs.source_slice.clone());
        } else {
            // block_mid / block_end: template dedent before the tag.
            out.push(make_template_meta(
                SyntaxKind::Dedent,
                block_stack.top(),
                tfs.source_slice.start,
                tfs.templated_slice.start,
                templated_file,
            ));
        }

        out.push(make_placeholder(
            block_type_from(tfs.slice_type),
            block_stack.top(),
            templated_file.source_str[tfs.source_slice.clone()].into(),
            tfs.source_slice.clone(),
            tfs.templated_slice.clone(),
            templated_file,
        ));

        if tfs.slice_type == TemplateSliceKind::BlockEnd {
            block_stack.exit();
        } else {
            // block_start / block_mid: template indent after the tag.
            out.push(make_template_meta(
                SyntaxKind::Indent,
                block_stack.top(),
                tfs.source_slice.end,
                tfs.templated_slice.end,
                templated_file,
            ));
        }

        // Forward jump -> skipped source placeholder.
        if let Some(next) = next_tfs
            && next.source_slice.start > tfs.source_slice.end
        {
            let gap = tfs.source_slice.end..next.source_slice.start;
            let mut src = templated_file.source_str[gap.clone()].to_string();
            if src.len() >= 20 {
                src = format!("... [{} unused template characters] ...", src.len());
            }
            out.push(make_placeholder(
                BlockType::SkippedSource,
                None,
                src.into(),
                gap,
                tfs.templated_slice.clone(),
                templated_file,
            ));
        }

        return out;
    }

    out.push(make_placeholder(
        block_type_from(tfs.slice_type),
        None,
        templated_file.source_str[tfs.source_slice.clone()].into(),
        tfs.source_slice.clone(),
        tfs.templated_slice.clone(),
        templated_file,
    ));
    out
}

fn iter_segments(
    lexed_elements: Vec<TemplateElement>,
    templated_file: &TemplatedFile,
) -> Vec<ErasedSegment> {
    let mut result: Vec<ErasedSegment> = Vec::with_capacity(lexed_elements.len());
    // An index to track where we've got to in the templated file.
    let mut tfs_idx = 0;
    let mut block_stack = BlockTracker::default();
    // Highest zero-slice index already emitted, to avoid duplicates on re-scan.
    let mut handled_zero_until = 0;
    let templated_file_slices = &templated_file.sliced_file;

    // Now work out source slices, and add in template placeholders.
    for element in lexed_elements {
        let mut consumed_element_length = 0;
        let mut stashed_source_idx = None;

        for (idx, tfs) in templated_file_slices
            .iter()
            .skip(tfs_idx)
            .enumerate()
            .map(|(i, tfs)| (i + tfs_idx, tfs))
        {
            // Is it a zero slice?
            if is_zero_slice(&tfs.templated_slice) {
                if idx >= handled_zero_until {
                    let next_tfs = templated_file_slices.get(idx + 1);
                    result.extend(handle_zero_length_slice(
                        tfs,
                        next_tfs,
                        &mut block_stack,
                        templated_file,
                    ));
                    handled_zero_until = idx + 1;
                }
                continue;
            }

            if tfs.has_slice_kind(TemplateSliceKind::Literal) {
                let tfs_offset =
                    (tfs.source_slice.start as isize) - (tfs.templated_slice.start as isize);

                // NOTE: Greater than OR EQUAL, to include the case of it matching
                // length exactly.
                if element.template_slice.end <= tfs.templated_slice.end {
                    let slice_start = stashed_source_idx.unwrap_or_else(|| {
                        let sum = element.template_slice.start as isize
                            + consumed_element_length as isize
                            + tfs_offset;
                        if sum < 0 {
                            panic!("Slice start is negative: {sum}");
                        }
                        sum.try_into()
                            .unwrap_or_else(|_| panic!("Cannot convert {sum} to usize"))
                    });

                    let source_slice_end =
                        (element.template_slice.end as isize + tfs_offset) as usize;
                    result.push(element.to_segment(
                        PositionMarker::new(
                            slice_start..source_slice_end,
                            element.template_slice.clone(),
                            templated_file.clone(),
                            None,
                            None,
                        ),
                        Some(consumed_element_length..element.raw.len()),
                    ));

                    // If it was an exact match, consume the templated element too.
                    tfs_idx = if element.template_slice.end == tfs.templated_slice.end {
                        idx + 1
                    } else {
                        idx
                    };
                    // In any case, we're done with this element. Move on
                    break;
                } else if element.template_slice.start >= tfs.templated_slice.end {
                    // Element starts at or after this slice ends - skip to next slice.
                    // This can happen when zero-length slices exist (e.g., stripped
                    // whitespace from Jinja comments like {#- ... #}).
                    log::debug!("Element starts at or after slice end, skipping");
                    continue;
                } else {
                    // This means that the current lexed element spans across
                    // multiple templated file slices.

                    log::debug!("Consuming whole spanning literal",);

                    // This almost certainly means there's a templated element
                    // in the middle of a whole lexed element.

                    // What we do here depends on whether we're allowed to split
                    // lexed elements. This is basically only true if it's whitespace.
                    // NOTE: We should probably make this configurable on the
                    // matcher object, but for now we're going to look for the
                    // name of the lexer.
                    if element.matcher.name == "whitespace" {
                        if stashed_source_idx.is_some() {
                            panic!("Found literal whitespace with stashed idx!")
                        }

                        let incremental_length =
                            tfs.templated_slice.end - element.template_slice.start;

                        let source_slice_start = element.template_slice.start as isize
                            + consumed_element_length as isize
                            + tfs_offset;
                        let source_slice_start =
                            source_slice_start.try_into().unwrap_or_else(|_| {
                                panic!("Cannot convert {source_slice_start} to usize")
                            });
                        let source_slice_end =
                            source_slice_start as isize + incremental_length as isize;
                        let source_slice_end = source_slice_end.try_into().unwrap_or_else(|_| {
                            panic!("Cannot convert {source_slice_end} to usize")
                        });

                        result.push(element.to_segment(
                            PositionMarker::new(
                                source_slice_start..source_slice_end,
                                element.template_slice.clone(),
                                templated_file.clone(),
                                None,
                                None,
                            ),
                            offset_slice(consumed_element_length, incremental_length).into(),
                        ));
                        consumed_element_length += incremental_length;
                        // Continue to the next slice to process remaining whitespace
                        continue;
                    } else {
                        // We can't split it. We're going to end up yielding a segment
                        // which spans multiple slices. Stash the type, and if we haven't
                        // set the start yet, stash it too.
                        log::debug!("Spilling over literal slice.");
                        if stashed_source_idx.is_none() {
                            let source_start = element.template_slice.start as isize + tfs_offset;
                            stashed_source_idx =
                                Some(source_start.try_into().unwrap_or_else(|_| {
                                    panic!("Cannot convert {source_start} to usize")
                                }));
                            log::debug!("Stashing a source start. {stashed_source_idx:?}");
                        }
                        // Continue to next slice regardless of whether we stashed
                        continue;
                    }
                }
            } else if matches!(
                tfs.slice_kind(),
                TemplateSliceKind::Templated
                    | TemplateSliceKind::BlockStart
                    | TemplateSliceKind::Escaped
            ) {
                // Found a templated slice. Does it have length in the templated file?
                // If it doesn't, then we'll pick it up next.
                if !is_zero_slice(&tfs.templated_slice) {
                    // If it's a block_start. Append to the block stack.
                    // NOTE: This is rare, but call blocks do occasionally
                    // have length (and so don't get picked up by
                    // _handle_zero_length_slice)
                    if tfs.has_slice_kind(TemplateSliceKind::BlockStart) {
                        block_stack.enter(tfs.source_slice.clone());
                    }

                    // Is our current element totally contained in this slice?
                    if element.template_slice.end <= tfs.templated_slice.end {
                        log::debug!("Contained templated slice.");
                        // Yes it is. Add lexed element with source slices as the whole
                        // span of the source slice for the file slice.
                        // If we've got an existing stashed source start, use that
                        // as the start of the source slice.
                        let slice_start = if let Some(stashed_source_idx) = stashed_source_idx {
                            stashed_source_idx
                        } else {
                            tfs.source_slice.start + consumed_element_length
                        };

                        result.push(element.to_segment(
                            PositionMarker::new(
                                slice_start..tfs.source_slice.end,
                                element.template_slice.clone(),
                                templated_file.clone(),
                                None,
                                None,
                            ),
                            Some(consumed_element_length..element.raw.len()),
                        ));

                        // If it was an exact match, consume the templated element too.
                        tfs_idx = if element.template_slice.end == tfs.templated_slice.end {
                            idx + 1
                        } else {
                            idx
                        };
                        // Carry on to the next lexed element
                        break;
                    } else {
                        // We've got an element which extends beyond this templated slice.
                        // This means that a _single_ lexed element claims both some
                        // templated elements and some non-templated elements. That could
                        // include all kinds of things (and from here we don't know what
                        // else is yet to come, comments, blocks, literals etc...).

                        // In the `literal` version of this code we would consider
                        // splitting the literal element here, but in the templated
                        // side we don't. That's because the way that templated tokens
                        // are lexed, means that they should arrive "pre-split".

                        // Stash the source idx for later when we do make a segment.
                        if stashed_source_idx.is_none() {
                            stashed_source_idx = Some(tfs.source_slice.start);
                            continue;
                        }
                        // Move on to the next template slice
                        continue;
                    }
                }
            }
            panic!("Unable to process slice: {tfs:?}");
        }
    }

    // Drain any trailing zero-length slices (e.g. a file ending on a block
    // tag), which the element loop never reaches.
    for idx in handled_zero_until..templated_file_slices.len() {
        let tfs = &templated_file_slices[idx];
        if is_zero_slice(&tfs.templated_slice) {
            let next_tfs = templated_file_slices.get(idx + 1);
            result.extend(handle_zero_length_slice(
                tfs,
                next_tfs,
                &mut block_stack,
                templated_file,
            ));
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Assert that a matcher does or doesn't work on a string.
    ///
    /// The optional `matchstring` argument, which can optionally
    /// be None, allows to either test positive matching of a
    /// particular string or negative matching (that it explicitly)
    /// doesn't match.
    fn assert_matches(in_string: &str, matcher: &Matcher, match_string: Option<&str>) {
        let res = matcher.matches(in_string);
        if let Some(match_string) = match_string {
            assert_eq!(res.forward_string, &in_string[match_string.len()..]);
            assert_eq!(res.elements.len(), 1);
            assert_eq!(res.elements[0].text, match_string);
        } else {
            assert_eq!(res.forward_string, in_string);
            assert_eq!(res.elements.len(), 0);
        }
    }

    #[test]
    fn test_parser_lexer_trim_post_subdivide() {
        let matcher: Vec<Matcher> = vec![
            Matcher::legacy(
                "function_script_terminator",
                |_| true,
                r";\s+(?!\*)\/(?!\*)|\s+(?!\*)\/(?!\*)",
                SyntaxKind::StatementTerminator,
            )
            .subdivider(Pattern::string("semicolon", ";", SyntaxKind::Semicolon))
            .post_subdivide(Pattern::legacy(
                "newline",
                |_| true,
                r"(\n|\r\n)+",
                SyntaxKind::Newline,
            )),
        ];

        let lexer = Lexer::new(&matcher);
        let mut regex_cache = lexer.regex.create_cache();
        let res = lexer.lex_match(";\n/\n", &mut regex_cache);
        assert_eq!(res.elements[0].text, ";");
        assert_eq!(res.elements[1].text, "\n");
        assert_eq!(res.elements[2].text, "/");
        assert_eq!(res.elements.len(), 3);
    }

    /// Test the RegexLexer.
    #[test]
    fn test_parser_lexer_regex() {
        let tests = &[
            ("fsaljk", "f", "f"),
            ("fsaljk", r"f", "f"),
            ("fsaljk", r"[fas]*", "fsa"),
            // Matching whitespace segments
            ("   \t   fsaljk", r"[^\S\r\n]*", "   \t   "),
            // Matching whitespace segments (with a newline)
            ("   \t \n  fsaljk", r"[^\S\r\n]*", "   \t "),
            // Matching quotes containing stuff
            (
                "'something boring'   \t \n  fsaljk",
                r"'[^']*'",
                "'something boring'",
            ),
            (
                "' something exciting \t\n '   \t \n  fsaljk",
                r"'[^']*'",
                "' something exciting \t\n '",
            ),
        ];

        for (raw, reg, res) in tests {
            let matcher = Matcher::legacy("test", |_| true, reg, SyntaxKind::Word);

            assert_matches(raw, &matcher, Some(res));
        }
    }

    /// Test the lexer string
    #[test]
    fn test_parser_lexer_string() {
        let matcher = Matcher::string("dot", ".", SyntaxKind::Dot);

        assert_matches(".fsaljk", &matcher, Some("."));
        assert_matches("fsaljk", &matcher, None);
    }

    /// Test the RepeatedMultiMatcher
    #[test]
    fn test_parser_lexer_lex_match() {
        let matchers: Vec<Matcher> = vec![
            Matcher::string("dot", ".", SyntaxKind::Dot),
            Matcher::regex("test", "#[^#]*#", SyntaxKind::Dash),
        ];

        let lexer = Lexer::new(&matchers);
        let mut regex_cache = lexer.regex.create_cache();
        let res = lexer.lex_match("..#..#..#", &mut regex_cache);

        assert_eq!(res.forward_string, "#");
        assert_eq!(res.elements.len(), 5);
        assert_eq!(res.elements[2].text, "#..#");
    }

    #[test]
    fn test_parser_lexer_unlexable_error_message() {
        let lexer = Lexer::new(&[Matcher::string("word", "SELECT", SyntaxKind::Word)]);
        let (segments, errors) = lexer.lex(&Tables::default(), "SELECT¡");

        assert_eq!(
            segments
                .iter()
                .filter(|s| s.is_type(SyntaxKind::Unlexable))
                .count(),
            1
        );
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].to_string(), "Unable to lex characters: '¡'");
    }

    #[test]
    fn test_parser_lexer_python_repr_and_truncation() {
        assert_eq!(truncate_like_python("ééééééééé"), "ééééééééé");
        assert_eq!(truncate_like_python("ééééééééééé"), "éééééééééé...");
        assert_eq!(python_repr_str("can't"), "\"can't\"");
        assert_eq!(python_repr_str("can't \"stop\""), "'can\\'t \"stop\"'");
        assert_eq!(
            python_repr_str("\\\n\r\t\x01\u{a0}"),
            "'\\\\\\n\\r\\t\\x01\\xa0'"
        );
    }
}
