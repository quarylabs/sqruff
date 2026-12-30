use std::cell::OnceCell;
use std::cmp::PartialEq;
use std::mem::take;
use std::rc::Rc;

use hashbrown::HashMap;
use itertools::Itertools;
use sqruff_lib_core::dialects::syntax::{SyntaxKind, SyntaxSet};
use sqruff_lib_core::lint_fix::LintFix;
use sqruff_lib_core::parser::segments::{ErasedSegment, Tables};

use super::config::{ReflowConfig, Spacing};
use super::depth_map::DepthMap;
use super::elements::{ReflowBlock, ReflowElement, ReflowPoint, ReflowSequenceType};
use super::helpers::RawIndices;
use super::rebreak::{LinePosition, rebreak_keywords_sequence, rebreak_sequence};
use super::reindent::{
    IndentationExclusions, construct_single_indent, lint_indent_points, lint_line_length,
};
use crate::core::config::FluffConfig;
use crate::core::rules::LintResult;
use crate::core::rules::context::RuleContext;

/// Scoped to a single tree and layout configuration in the linter.
pub(crate) type RootReflowCache = OnceCell<(ReflowSequenceType, Rc<DepthMap>)>;

pub struct ReflowSequence<'a, 'b> {
    root_segment: &'b ErasedSegment,
    elements: ReflowSequenceType,
    lint_results: Vec<LintResult>,
    reflow_config: &'a ReflowConfig,
    depth_map: Rc<DepthMap>,
}

/// Immutable indexes shared by target-local sequences within a rule pass.
/// Keep these outside the segment tree to avoid reference cycles.
pub(crate) struct ReflowSequenceIndex {
    raws: Vec<ErasedSegment>,
    raw_indices: RawIndices,
    depth_map: DepthMap,
}

impl ReflowSequenceIndex {
    pub(crate) fn from_root(root: &ErasedSegment) -> Self {
        let (depth_map, raws) = DepthMap::from_parent_with_raws(root);
        let raw_indices = RawIndices::new(&raws);
        Self {
            raws,
            raw_indices,
            depth_map,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TargetSide {
    Both,
    Before,
    After,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReflowInsertPosition {
    Before,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RebreakType {
    Lines,
    Keywords,
}

impl<'a, 'b> ReflowSequence<'a, 'b> {
    pub fn raw(&self) -> String {
        self.elements.iter().map(|it| it.raw()).join("")
    }

    pub fn results(self) -> Vec<LintResult> {
        self.lint_results
    }

    pub fn fixes(self) -> Vec<LintFix> {
        self.results()
            .into_iter()
            .flat_map(|result| result.fixes)
            .collect()
    }

    pub fn from_root(root_segment: &'b ErasedSegment, config: &'a FluffConfig) -> Self {
        let (depth_map, raws) = DepthMap::from_parent_with_raws(root_segment);
        Self::from_raw_segments(raws, root_segment, config, Some(depth_map))
    }

    pub(crate) fn from_root_context(context: &'b RuleContext<'a>) -> Self {
        let Some(cache) = context
            .root_reflow
            .filter(|_| context.parent_stack.is_empty())
        else {
            return Self::from_root(&context.segment, context.config);
        };
        let (elements, depth_map) = cache.get_or_init(|| {
            let sequence = Self::from_root(&context.segment, context.config);
            (sequence.elements, sequence.depth_map)
        });
        Self {
            root_segment: &context.segment,
            elements: elements.clone(),
            lint_results: Vec::new(),
            reflow_config: context.config.reflow(),
            depth_map: Rc::clone(depth_map),
        }
    }

    pub fn from_raw_segments(
        segments: Vec<ErasedSegment>,
        root_segment: &'b ErasedSegment,
        config: &'a FluffConfig,
        depth_map: Option<DepthMap>,
    ) -> ReflowSequence<'a, 'b> {
        let reflow_config = config.reflow();
        let depth_map = depth_map.unwrap_or_else(|| {
            DepthMap::from_raws_and_root(segments.clone().into_iter(), root_segment)
        });
        let elements = Self::elements_from_raw_segments(segments, &depth_map, reflow_config);

        Self {
            root_segment,
            elements,
            lint_results: Vec::new(),
            reflow_config,
            depth_map: Rc::new(depth_map),
        }
    }

    fn elements_from_raw_segments(
        segments: Vec<ErasedSegment>,
        depth_map: &DepthMap,
        reflow_config: &ReflowConfig,
    ) -> Vec<ReflowElement> {
        let mut elem_buff = Vec::new();
        let mut seg_buff = Vec::new();
        let mut parent_configs = HashMap::new();

        for seg in segments {
            // NOTE: end_of_file is block-like rather than point-like.
            // This is to facilitate better evaluation of the ends of files.
            // NOTE: This also allows us to include literal placeholders for
            // whitespace only strings.
            if matches!(
                seg.get_type(),
                SyntaxKind::Whitespace
                    | SyntaxKind::Newline
                    | SyntaxKind::Indent
                    | SyntaxKind::Implicit
                    | SyntaxKind::Dedent
            ) || (seg.is_type(SyntaxKind::Placeholder)
                && seg.block_type() == Some(sqruff_lib_core::parser::segments::BlockType::Literal)
                && {
                    let source = seg.source_str();
                    !source.is_empty() && source.chars().all(char::is_whitespace)
                })
            {
                // Add to the buffer and move on.
                seg_buff.push(seg);
                continue;
            } else if !elem_buff.is_empty() || !seg_buff.is_empty() {
                // There are elements. The last will have been a block.
                // Add a point before we add the block. NOTE: It may be empty.
                let seg_buff = take(&mut seg_buff);
                elem_buff.push(ReflowElement::Point(ReflowPoint::new(seg_buff)));
            }

            // Add the block, with config info.
            let depth_info = depth_map.get_depth_info(&seg);
            elem_buff.push(ReflowElement::Block(ReflowBlock::from_cached_config(
                seg,
                reflow_config,
                depth_info,
                &mut parent_configs,
            )));
        }

        if !seg_buff.is_empty() {
            elem_buff.push(ReflowPoint::new(seg_buff).into());
        }

        elem_buff
    }

    pub fn from_around_target(
        target_segment: &ErasedSegment,
        root_segment: &'b ErasedSegment,
        sides: TargetSide,
        config: &'a FluffConfig,
    ) -> ReflowSequence<'a, 'b> {
        let all_raws = root_segment.get_raw_segments();
        let target_raws = target_segment.get_raw_segments();

        assert!(!target_raws.is_empty());

        let pre_idx = all_raws.iter().position(|x| x == &target_raws[0]).unwrap();
        let post_idx = all_raws
            .iter()
            .position(|x| x == &target_raws[target_raws.len() - 1])
            .unwrap()
            + 1;

        Self::around_target_slice(
            &all_raws,
            pre_idx,
            post_idx,
            root_segment,
            sides,
            config,
            None,
        )
    }

    pub(crate) fn around_context(context: &'b RuleContext<'a>, sides: TargetSide) -> Self {
        let root = context.parent_stack.first().unwrap();
        let index = context
            .try_get::<Rc<ReflowSequenceIndex>>()
            .unwrap_or_else(|| {
                let index = Rc::new(ReflowSequenceIndex::from_root(root));
                context.set(index.clone());
                index
            });
        Self::from_around_target_with_index(&context.segment, root, sides, context.config, &index)
    }

    pub(crate) fn from_around_target_with_index(
        target_segment: &ErasedSegment,
        root_segment: &'b ErasedSegment,
        sides: TargetSide,
        config: &'a FluffConfig,
        index: &ReflowSequenceIndex,
    ) -> ReflowSequence<'a, 'b> {
        let target_raws = target_segment.get_raw_segments();
        let pre_idx = index
            .raw_indices
            .first(target_raws.first().unwrap())
            .unwrap();
        let post_idx = index
            .raw_indices
            .first(target_raws.last().unwrap())
            .unwrap()
            + 1;
        Self::around_target_slice(
            &index.raws,
            pre_idx,
            post_idx,
            root_segment,
            sides,
            config,
            Some(&index.depth_map),
        )
    }

    fn around_target_slice(
        all_raws: &[ErasedSegment],
        mut pre_idx: usize,
        mut post_idx: usize,
        root_segment: &'b ErasedSegment,
        sides: TargetSide,
        config: &'a FluffConfig,
        depth_map: Option<&DepthMap>,
    ) -> ReflowSequence<'a, 'b> {
        if sides == TargetSide::Both || sides == TargetSide::Before {
            pre_idx -= 1;
            for i in (0..=pre_idx).rev() {
                if all_raws[i].is_code() {
                    pre_idx = i;
                    break;
                }
            }
        }

        if sides == TargetSide::Both || sides == TargetSide::After {
            for (i, it) in all_raws.iter().enumerate().skip(post_idx) {
                if it.is_code() {
                    post_idx = i;
                    break;
                }
            }
            post_idx += 1;
        }

        let segments = &all_raws[pre_idx..post_idx];
        ReflowSequence::from_raw_segments(
            segments.to_vec(),
            root_segment,
            config,
            depth_map.map(|map| map.subset(segments)),
        )
    }

    pub fn insert(
        self,
        insertion: ErasedSegment,
        target: ErasedSegment,
        pos: ReflowInsertPosition,
    ) -> Self {
        let target_idx = self.find_element_idx_with(&target);

        let new_block = ReflowBlock::from_config(
            insertion.clone(),
            self.reflow_config,
            self.depth_map.get_depth_info(&target),
        );

        if pos == ReflowInsertPosition::Before {
            let mut new_elements = self.elements[..target_idx].to_vec();
            new_elements.push(new_block.into());
            new_elements.push(ReflowPoint::default().into());
            new_elements.extend_from_slice(&self.elements[target_idx..]);

            let new_lint_result = LintResult::new(
                target.clone().into(),
                vec![LintFix::create_before(target, vec![insertion])],
                None,
                None,
            );

            return ReflowSequence {
                root_segment: self.root_segment,
                elements: new_elements,
                lint_results: vec![new_lint_result],
                reflow_config: self.reflow_config,
                depth_map: self.depth_map,
            };
        }

        self
    }

    fn find_element_idx_with(&self, target: &ErasedSegment) -> usize {
        self.elements
            .iter()
            .position(|elem| elem.segments().contains(target))
            .unwrap_or_else(|| panic!("Target [{target:?}] not found in ReflowSequence."))
    }

    pub fn without(self, target: &ErasedSegment) -> ReflowSequence<'a, 'b> {
        let removal_idx = self.find_element_idx_with(target);
        if removal_idx == 0 || removal_idx == self.elements.len() - 1 {
            panic!("Unexpected removal at one end of a ReflowSequence.");
        }
        if let ReflowElement::Point(_) = &self.elements[removal_idx] {
            panic!("Not expected removal of whitespace in ReflowSequence.");
        }
        let merged_point = ReflowPoint::new(
            [
                self.elements[removal_idx - 1].segments(),
                self.elements[removal_idx + 1].segments(),
            ]
            .concat(),
        );
        let mut new_elements = self.elements[..removal_idx - 1].to_vec();
        new_elements.push(ReflowElement::Point(merged_point));
        new_elements.extend_from_slice(&self.elements[removal_idx + 2..]);

        ReflowSequence {
            elements: new_elements,
            root_segment: self.root_segment,
            lint_results: vec![LintResult::new(
                target.clone().into(),
                vec![LintFix::delete(target.clone())],
                None,
                None,
            )],
            reflow_config: self.reflow_config,
            depth_map: self.depth_map,
        }
    }

    pub fn respace(mut self, tables: &Tables, strip_newlines: bool, filter: Filter) -> Self {
        let mut lint_results = take(&mut self.lint_results);
        let mut new_elements = Vec::new();

        for (point, pre, post) in self.iter_points_with_constraints() {
            let lint_results_len = lint_results.len();
            let (mut new_lint_results, mut new_point) = point.respace_point(
                tables,
                pre,
                post,
                self.root_segment,
                lint_results,
                strip_newlines,
                "before",
                self.reflow_config.indent_unit,
                self.reflow_config.tab_space_size,
            );

            let ignore = if new_point
                .segments()
                .iter()
                .any(|seg| seg.is_type(SyntaxKind::Newline))
                || post
                    .as_ref()
                    .is_some_and(|p| p.class_types().contains(SyntaxKind::EndOfFile))
            {
                filter == Filter::Inline
            } else {
                filter == Filter::Newline
            };

            if ignore {
                new_point = point.clone();
                new_lint_results.truncate(lint_results_len);
            }

            lint_results = new_lint_results;

            if let Some(pre_value) = pre
                && (new_elements.is_empty() || new_elements.last().unwrap() != pre_value)
            {
                new_elements.push(pre_value.clone().into());
            }

            new_elements.push(new_point.into());

            if let Some(post) = post {
                new_elements.push(post.clone().into());
            }
        }

        self.elements = new_elements;
        self.lint_results = lint_results;

        self
    }

    pub fn rebreak(self, tables: &Tables, rebreak_type: RebreakType) -> Self {
        if !self.lint_results.is_empty() {
            panic!("rebreak cannot currently handle pre-existing embodied fixes");
        }

        let (elem_buff, lint_results) = if rebreak_type == RebreakType::Lines {
            rebreak_sequence(
                tables,
                self.elements,
                self.root_segment,
                self.reflow_config.indent_unit,
                self.reflow_config.tab_space_size,
            )
        } else {
            rebreak_keywords_sequence(
                tables,
                self.elements,
                self.root_segment,
                self.reflow_config.indent_unit,
                self.reflow_config.tab_space_size,
            )
        };

        ReflowSequence {
            root_segment: self.root_segment,
            elements: elem_buff,
            lint_results,
            reflow_config: self.reflow_config,
            depth_map: self.depth_map,
        }
    }

    // https://github.com/sqlfluff/sqlfluff/blob/baceed9907908e055b79ca50ce6203bcd7949f39/src/sqlfluff/utils/reflow/sequence.py#L397
    pub fn replace(mut self, target: ErasedSegment, edit: &[ErasedSegment]) -> Self {
        let target_raws = target.get_raw_segments();

        let mut edit_raws: Vec<ErasedSegment> = Vec::new();

        for seg in edit {
            edit_raws.extend_from_slice(&seg.get_raw_segments());
        }

        let trim_amount = target.path_to(&target_raws[0]).len();

        for edit_raw in &edit_raws {
            Rc::make_mut(&mut self.depth_map).copy_depth_info(
                &target_raws[0],
                edit_raw,
                trim_amount.try_into().unwrap(),
            );
        }

        let current_raws: Vec<ErasedSegment> = self
            .elements
            .iter()
            .flat_map(|elem| elem.segments().iter().cloned())
            .collect();

        let start_idx = current_raws
            .iter()
            .position(|s| *s == target_raws[0])
            .unwrap();
        let last_idx = current_raws
            .iter()
            .position(|s| *s == *target_raws.last().unwrap())
            .unwrap();

        let new_elements = Self::elements_from_raw_segments(
            current_raws[..start_idx]
                .iter()
                .chain(edit_raws.iter())
                .chain(current_raws[last_idx + 1..].iter())
                .cloned()
                .collect(),
            &self.depth_map,
            self.reflow_config,
        );

        ReflowSequence {
            elements: new_elements,
            root_segment: self.root_segment,
            reflow_config: self.reflow_config,
            depth_map: self.depth_map,
            lint_results: vec![LintResult::new(
                target.clone().into(),
                vec![LintFix::replace(target.clone(), edit.to_vec(), None)],
                None,
                None,
            )],
        }
    }

    pub fn reindent(self, tables: &Tables) -> Self {
        if !self.lint_results.is_empty() {
            panic!("reindent cannot currently handle pre-existing embodied fixes");
        }

        let single_indent = construct_single_indent(self.reflow_config.indent_unit);
        let mut indentation_align_following = HashMap::new();

        for syntax_kind in [SyntaxKind::Comma, SyntaxKind::BinaryOperator] {
            let block_config = self
                .reflow_config
                .get_block_config(&SyntaxSet::new(&[syntax_kind]), None);
            if block_config.line_position.is_some_and(|position| {
                position.position() == LinePosition::Leading && position.aligns_following()
            }) {
                let spaces_after = match block_config.spacing_after {
                    Spacing::Single => 1,
                    Spacing::Touch => 0,
                    spacing_after => panic!(
                        "spacing after type of `{spacing_after:?}` is not supported with \
                         line_position = leading:align-following"
                    ),
                };
                indentation_align_following.insert(syntax_kind, spaces_after);
            }
        }

        let (elements, indent_results) = lint_indent_points(
            tables,
            self.elements,
            &single_indent,
            IndentationExclusions {
                indentation: &self.reflow_config.skip_indentation_in,
                implicit_indents: &self.reflow_config.skip_implicit_indents_in,
            },
            self.reflow_config.implicit_indents,
            self.reflow_config.ignore_comment_lines,
            &indentation_align_following,
        );

        Self {
            root_segment: self.root_segment,
            elements,
            lint_results: indent_results,
            reflow_config: self.reflow_config,
            depth_map: self.depth_map,
        }
    }

    pub fn break_long_lines(self, tables: &Tables) -> Self {
        if !self.lint_results.is_empty() {
            panic!("break_long_lines cannot currently handle pre-existing embodied fixes");
        }

        let single_indent = construct_single_indent(self.reflow_config.indent_unit);

        let (elements, length_results) = lint_line_length(
            tables,
            &self.elements,
            self.root_segment,
            &single_indent,
            self.reflow_config.max_line_length,
            self.reflow_config.implicit_indents,
            self.reflow_config.trailing_comments,
            self.reflow_config.list_wrapping,
        );

        ReflowSequence {
            root_segment: self.root_segment,
            elements,
            lint_results: length_results,
            reflow_config: self.reflow_config,
            depth_map: self.depth_map,
        }
    }

    fn iter_points_with_constraints(
        &self,
    ) -> impl Iterator<Item = (&ReflowPoint, Option<&ReflowBlock>, Option<&ReflowBlock>)> + '_ {
        self.elements.iter().enumerate().filter_map(|(idx, elem)| {
            let point = elem.as_point()?;
            let mut pre = None;
            let mut post = None;

            if idx > 0 {
                pre = Some(self.elements[idx - 1].as_block().unwrap());
            }

            if idx < self.elements.len() - 1 {
                post = Some(self.elements[idx + 1].as_block().unwrap());
            }

            (point, pre, post).into()
        })
    }

    pub fn elements(&self) -> &[ReflowElement] {
        &self.elements
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Inline,
    Newline,
}

#[cfg(test)]
mod tests {
    use super::{ReflowSequence, ReflowSequenceIndex, TargetSide};
    use crate::core::config::FluffConfig;
    use crate::core::test_functions::parse_ansi_string;
    use sqruff_lib_core::dialects::syntax::SyntaxKind;

    #[test]
    fn whole_file_sequences_share_indexes_until_edited() {
        use super::{Rc, RootReflowCache, RuleContext, Tables};

        let root = parse_ansi_string("SELECT  1");
        let tables = Tables::default();
        let config = FluffConfig::default();
        let mut cache = RootReflowCache::new();
        let mut context = RuleContext::new(&tables, &config.dialect, &config, root.clone());
        context.root_reflow = Some(&cache);
        let first = ReflowSequence::from_root_context(&context);
        let second = ReflowSequence::from_root_context(&context);
        assert!(Rc::ptr_eq(&first.depth_map, &second.depth_map));
        let raws = root.get_raw_segments();
        let edited = first.replace(raws[0].clone(), &raws[2..3]);
        assert!(!Rc::ptr_eq(&edited.depth_map, &second.depth_map));
        let third = ReflowSequence::from_root_context(&context);
        assert_eq!(third.raw(), "SELECT  1");
        assert!(third.lint_results.is_empty());
        assert!(third.elements == second.elements);

        let original_depths = Rc::clone(&second.depth_map);
        cache.take();
        let changed = parse_ansi_string("SELECT 2");
        let mut context = RuleContext::new(&tables, &config.dialect, &config, changed);
        context.root_reflow = Some(&cache);
        let rebuilt = ReflowSequence::from_root_context(&context);
        assert_eq!(rebuilt.raw(), "SELECT 2");
        assert!(!Rc::ptr_eq(&rebuilt.depth_map, &original_depths));
    }

    #[test]
    fn indexed_sequences_preserve_target_context() {
        let root = parse_ansi_string(
            "SELECT * FROM (SELECT 1 /* before */ UNION ALL -- after\n SELECT 2)\nINTERSECT SELECT 3; SELECT 4 EXCEPT SELECT 5",
        );
        let config = FluffConfig::default();
        let index = ReflowSequenceIndex::from_root(&root);
        for target in root
            .recursive_crawl_all(false)
            .iter()
            .filter(|segment| segment.is_type(SyntaxKind::SetOperator))
        {
            for sides in [TargetSide::Both, TargetSide::Before, TargetSide::After] {
                let original = ReflowSequence::from_around_target(target, &root, sides, &config);
                let indexed = ReflowSequence::from_around_target_with_index(
                    target, &root, sides, &config, &index,
                );
                assert!(
                    indexed.elements == original.elements,
                    "Context mismatch for target {}",
                    target.id()
                );
            }
        }
    }
}
