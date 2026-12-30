use hashbrown::{HashMap, HashSet};
use itertools::Itertools;
use sqruff_lib_core::dialects::syntax::{SyntaxKind, SyntaxSet};
use sqruff_lib_core::lint_fix::LintFix;
use sqruff_lib_core::parser::segments::{ErasedSegment, SegmentBuilder, Tables};
use sqruff_lib_core::utils::functional::segments::Segments;

use crate::core::config::Value;
use crate::core::rules::context::RuleContext;
use crate::core::rules::crawlers::{Crawler, RootOnlyCrawler};
use crate::core::rules::{Erased, ErasedRule, LintResult, Rule, RuleGroups};

#[derive(Default, Clone, Debug)]
pub struct RuleCV06 {
    multiline_newline: bool,
    require_final_semicolon: bool,
}

impl Rule for RuleCV06 {
    fn load_from_config(&self, config: &HashMap<String, Value>) -> Result<ErasedRule, String> {
        let multiline_newline = config["multiline_newline"].as_bool().unwrap();
        let require_final_semicolon = config["require_final_semicolon"].as_bool().unwrap();
        Ok(Self {
            multiline_newline,
            require_final_semicolon,
        }
        .erased())
    }

    fn name(&self) -> &'static str {
        "convention.terminator"
    }

    fn description(&self) -> &'static str {
        "Statements must end with a semi-colon."
    }

    fn long_description(&self) -> &'static str {
        r"
**Anti-pattern**

A statement is not immediately terminated with a semi-colon. The `•` represents space.

```sql
SELECT
    a
FROM foo

;

SELECT
    b
FROM bar••;
```

**Best practice**

Immediately terminate the statement with a semi-colon.

```sql
SELECT
    a
FROM foo;
```"
    }

    fn groups(&self) -> &'static [RuleGroups] {
        &[RuleGroups::All, RuleGroups::Convention]
    }

    fn eval(&self, context: &RuleContext) -> Vec<LintResult> {
        debug_assert!(context.segment.is_type(SyntaxKind::File));

        let mut results = vec![];
        let mut containers = vec![context.segment.clone()];
        containers.extend(
            context
                .segment
                .segments()
                .iter()
                .filter(|segment| segment.is_type(SyntaxKind::Batch))
                .cloned(),
        );

        for container in containers {
            for (idx, segment) in container.segments().iter().enumerate() {
                let mut res = None;
                if segment.is_type(SyntaxKind::StatementTerminator) {
                    // T-SQL statement terminators are peers of statements inside a batch.
                    if Self::is_segment_semicolon(segment) {
                        res = self.handle_semicolon(
                            context.tables,
                            segment.clone(),
                            container.clone(),
                        );
                    }
                } else if self.require_final_semicolon
                    && container == context.segment
                    && idx == container.segments().len() - 1
                {
                    // Only enforce the final terminator once, at file level.
                    if !Self::has_final_non_semicolon_terminator(&container) {
                        res = self.ensure_final_semicolon(context.tables, container.clone());
                    }
                }
                if let Some(res) = res {
                    results.push(res);
                }
            }
        }
        results
    }

    fn is_fix_compatible(&self) -> bool {
        true
    }

    fn crawl_behaviour(&self) -> Crawler {
        RootOnlyCrawler.into()
    }
}

impl RuleCV06 {
    fn is_segment_semicolon(segment: &ErasedSegment) -> bool {
        segment.is_type(SyntaxKind::StatementTerminator) && segment.raw() == ";"
    }

    fn get_last_statement(file_segment: &ErasedSegment) -> Option<ErasedSegment> {
        file_segment
            .recursive_crawl(
                const { &SyntaxSet::new(&[SyntaxKind::Statement]) },
                false,
                &SyntaxSet::EMPTY,
                false,
            )
            .into_iter()
            .last()
    }

    fn get_statement_container(
        parent_segment: &ErasedSegment,
        statement: &ErasedSegment,
    ) -> Option<ErasedSegment> {
        if parent_segment
            .segments()
            .iter()
            .any(|segment| segment == statement)
        {
            return Some(parent_segment.clone());
        }

        parent_segment
            .segments()
            .iter()
            .find_map(|segment| Self::get_statement_container(segment, statement))
    }

    fn get_final_statement_terminator(file_segment: &ErasedSegment) -> Option<ErasedSegment> {
        let last_statement = Self::get_last_statement(file_segment)?;
        let statement_end = last_statement.get_position_marker()?.templated_slice.end;

        file_segment
            .recursive_crawl(
                const {
                    &SyntaxSet::new(&[
                        SyntaxKind::StatementTerminator,
                        SyntaxKind::SlashBufferExecutor,
                    ])
                },
                true,
                &SyntaxSet::EMPTY,
                false,
            )
            .into_iter()
            .rfind(|segment| {
                segment
                    .get_position_marker()
                    .is_some_and(|marker| marker.templated_slice.end >= statement_end)
            })
    }

    fn has_final_non_semicolon_terminator(file_segment: &ErasedSegment) -> bool {
        Self::get_final_statement_terminator(file_segment)
            .is_some_and(|segment| !Self::is_segment_semicolon(&segment))
    }

    // Adjust anchor_segment to not move trailing inline comment.
    //
    // We don't want to move inline comments that are on the same line
    // as the preceding code segment as they could contain noqa instructions.
    fn handle_trailing_inline_comments(
        parent_segment: ErasedSegment,
        anchor_segment: ErasedSegment,
    ) -> ErasedSegment {
        // See if we have a trailing inline comment on the same line as the preceding
        // segment.
        for comment_segment in parent_segment
            .recursive_crawl(
                const {
                    &SyntaxSet::new(&[
                        SyntaxKind::Comment,
                        SyntaxKind::InlineComment,
                        SyntaxKind::BlockComment,
                    ])
                },
                true,
                &SyntaxSet::EMPTY,
                false,
            )
            .iter()
        {
            assert!(comment_segment.get_position_marker().is_some());
            assert!(anchor_segment.get_position_marker().is_some());
            if comment_segment
                .get_position_marker()
                .unwrap()
                .working_line_no
                == anchor_segment
                    .get_position_marker()
                    .unwrap()
                    .working_line_no
                && !comment_segment.is_type(SyntaxKind::BlockComment)
            {
                return comment_segment.clone();
            }
        }
        anchor_segment
    }

    fn is_one_line_statement(parent_segment: ErasedSegment, segment: ErasedSegment) -> bool {
        let statement_segment = parent_segment
            .path_to(&segment)
            .iter()
            .filter(|&it| it.segment.is_type(SyntaxKind::Statement))
            .map(|it| it.segment.clone())
            .next();

        match statement_segment {
            None => false,
            Some(statement_segment) => statement_segment
                .recursive_crawl(
                    const { &SyntaxSet::new(&[SyntaxKind::Newline]) },
                    true,
                    &SyntaxSet::EMPTY,
                    true,
                )
                .is_empty(),
        }
    }

    fn handle_semicolon(
        &self,
        tables: &Tables,
        target_segment: ErasedSegment,
        parent_segment: ErasedSegment,
    ) -> Option<LintResult> {
        let info = Self::get_segment_move_context(target_segment.clone(), parent_segment.clone());
        let semicolon_newline = if !info.is_one_line {
            self.multiline_newline
        } else {
            false
        };

        if !semicolon_newline {
            self.handle_semicolon_same_line(tables, target_segment, parent_segment, info)
        } else {
            self.handle_semicolon_newline(tables, target_segment, parent_segment, info)
        }
    }

    fn handle_semicolon_same_line(
        &self,
        tables: &Tables,
        target_segment: ErasedSegment,
        parent_segment: ErasedSegment,
        info: SegmentMoveContext,
    ) -> Option<LintResult> {
        if info.before_segment.is_empty() {
            return None;
        }

        let anchor_segment = info.anchor_segment.clone();
        let deletions = info.whitespace_to_delete(&target_segment, &parent_segment, None);

        // If preceding segments are found then delete the old
        // semicolon and its preceding whitespace and then insert
        // the semicolon in the correct location.
        let fixes = self.create_semicolon_and_delete_whitespace(
            target_segment,
            parent_segment,
            anchor_segment.clone(),
            deletions,
            vec![
                SegmentBuilder::token(tables.next_id(), ";", SyntaxKind::StatementTerminator)
                    .finish(),
            ],
        );

        Some(LintResult::new(Some(anchor_segment), fixes, None, None))
    }

    /// Adjust segments to not move preceding inline comments.
    ///
    /// We don't want to move inline comments that are on the same line
    /// as the preceding code segment as they could contain noqa instructions.
    fn handle_preceding_inline_comments(
        before_segment: Segments,
        anchor_segment: ErasedSegment,
    ) -> (Segments, ErasedSegment) {
        // See if we have a preceding inline comment on the same line as the preceding
        // segment.

        let same_line_comment = before_segment.iter().find(|s| {
            s.is_comment()
                && !s.is_type(SyntaxKind::BlockComment)
                && s.get_position_marker().is_some()
                && s.get_position_marker().unwrap().working_loc().0
                    == anchor_segment
                        .get_raw_segments()
                        .last()
                        .unwrap()
                        .get_position_marker()
                        .unwrap()
                        .working_loc()
                        .0
        });

        // If so then make that our new anchor segment and adjust
        // before_segment accordingly.
        if let Some(same_line_comment) = same_line_comment {
            let anchor_segment = same_line_comment.clone();
            let before_segment = before_segment
                .iter()
                .take_while(|s| *s != same_line_comment)
                .cloned()
                .collect();
            let before_segment = Segments::from_vec(before_segment, None);
            (before_segment, anchor_segment)
        } else {
            (before_segment, anchor_segment)
        }
    }

    fn handle_semicolon_newline(
        &self,
        tables: &Tables,
        target_segment: ErasedSegment,
        parent_segment: ErasedSegment,
        info: SegmentMoveContext,
    ) -> Option<LintResult> {
        // Adjust before_segment and anchor_segment for preceding inline
        // comments. Inline comments can contain noqa logic so we need to add the
        // newline after the inline comment.
        let (before_segment, anchor_segment) = Self::handle_preceding_inline_comments(
            info.before_segment.clone(),
            info.anchor_segment.clone(),
        );

        if before_segment.len() == 1
            && before_segment
                .all_match(|segment: &ErasedSegment| segment.is_type(SyntaxKind::Newline))
        {
            return None;
        }

        // If preceding segment is not a single newline then delete the old
        // semicolon/preceding whitespace and then insert the
        // semicolon in the correct location.
        let anchor_segment =
            Self::handle_trailing_inline_comments(parent_segment.clone(), anchor_segment.clone());
        let fixes = if anchor_segment == target_segment {
            vec![LintFix::replace(
                anchor_segment.clone(),
                vec![
                    SegmentBuilder::whitespace(tables.next_id(), "\n"),
                    SegmentBuilder::token(tables.next_id(), ";", SyntaxKind::StatementTerminator)
                        .finish(),
                ],
                None,
            )]
        } else {
            let deletions =
                info.whitespace_to_delete(&target_segment, &parent_segment, Some(&anchor_segment));
            self.create_semicolon_and_delete_whitespace(
                target_segment,
                parent_segment,
                anchor_segment.clone(),
                deletions,
                vec![
                    SegmentBuilder::newline(tables.next_id(), "\n"),
                    SegmentBuilder::token(tables.next_id(), ";", SyntaxKind::StatementTerminator)
                        .finish(),
                ],
            )
        };

        Some(LintResult::new(Some(anchor_segment), fixes, None, None))
    }

    fn create_semicolon_and_delete_whitespace(
        &self,
        target_segment: ErasedSegment,
        parent_segment: ErasedSegment,
        anchor_segment: ErasedSegment,
        mut whitespace_deletions: Segments,
        create_segments: Vec<ErasedSegment>,
    ) -> Vec<LintFix> {
        let anchor_segment = choose_anchor_segment(
            &parent_segment,
            EditType::CreateAfter,
            &anchor_segment,
            true,
        );

        let mut lintfix_fn: fn(
            ErasedSegment,
            Vec<ErasedSegment>,
            Option<Vec<ErasedSegment>>,
        ) -> LintFix = LintFix::create_after;
        if HashSet::<ErasedSegment>::from_iter(whitespace_deletions.base.clone())
            .contains(&anchor_segment)
        {
            lintfix_fn = LintFix::replace;
            whitespace_deletions =
                whitespace_deletions.filter(|it: &ErasedSegment| it.id() != anchor_segment.id());
        }

        let mut fixes = vec![
            lintfix_fn(anchor_segment, create_segments, None),
            LintFix::delete(target_segment),
        ];
        fixes.extend(whitespace_deletions.into_iter().map(LintFix::delete));
        fixes
    }

    fn ensure_final_semicolon(
        &self,
        tables: &Tables,
        parent_segment: ErasedSegment,
    ) -> Option<LintResult> {
        let last_statement = Self::get_last_statement(&parent_segment)?;
        let statement_container = Self::get_statement_container(&parent_segment, &last_statement)?;
        let last_statement_idx = statement_container
            .segments()
            .iter()
            .position(|segment| segment == &last_statement)?;

        // Some dialects include the terminator inside the statement itself.
        if last_statement
            .get_raw_segments()
            .last()
            .is_some_and(Self::is_segment_semicolon)
        {
            return None;
        }

        // A T-SQL terminator is a peer of its statement. Do not add a second one.
        for segment in &statement_container.segments()[last_statement_idx + 1..] {
            if Self::is_segment_semicolon(segment) {
                return None;
            }
            if segment.is_code() {
                break;
            }
        }

        let mut anchor_segment = statement_container.segments().last().cloned();
        let trigger_segment = statement_container.segments().last().cloned();
        let mut is_one_line = false;
        let mut before_segment = vec![];

        let mut found_code = false;
        for segment in statement_container.segments().iter().rev() {
            anchor_segment = Some(segment.clone());
            if segment.is_code() {
                is_one_line =
                    Self::is_one_line_statement(parent_segment.clone(), last_statement.clone());
                found_code = true;
                break;
            } else if !segment.is_meta() {
                before_segment.push(segment.clone());
            }
        }

        if !found_code {
            return None;
        }

        let semicolon_newline = if is_one_line {
            false
        } else {
            self.multiline_newline
        };

        // Create the final semicolon if it does not yet exist.
        if !semicolon_newline {
            let fixes = vec![LintFix::create_after(
                anchor_segment.unwrap().clone(),
                vec![
                    SegmentBuilder::token(tables.next_id(), ";", SyntaxKind::StatementTerminator)
                        .finish(),
                ],
                None,
            )];
            Some(LintResult::new(
                Some(trigger_segment.unwrap().clone()),
                fixes,
                None,
                None,
            ))
        } else {
            // Semi-colon on new line. Preserve any trailing inline comment.
            let (_before_segment, anchor_segment) = Self::handle_preceding_inline_comments(
                Segments::from_vec(before_segment, None),
                anchor_segment.unwrap().clone(),
            );
            let fixes = vec![LintFix::create_after(
                anchor_segment.clone(),
                vec![
                    SegmentBuilder::newline(tables.next_id(), "\n"),
                    SegmentBuilder::token(tables.next_id(), ";", SyntaxKind::StatementTerminator)
                        .finish(),
                ],
                None,
            )];

            Some(LintResult::new(
                Some(trigger_segment.unwrap().clone()),
                fixes,
                None,
                None,
            ))
        }
    }

    fn get_segment_move_context(
        target_segment: ErasedSegment,
        parent_segment: ErasedSegment,
    ) -> SegmentMoveContext {
        // Locate the segment to be moved (i.e. context.segment) and search back
        // over the raw stack to find the end of the preceding statement.

        let reversed_raw_stack =
            Segments::from_vec(parent_segment.get_raw_segments(), None).reversed();

        let before_code = reversed_raw_stack
            .after(&target_segment)
            .take_while(|s| !s.is_code());
        let before_segment = before_code.filter(|segment: &ErasedSegment| !segment.is_meta());

        // We're selecting from the raw stack, so we know that before_code is made of
        // raw elements.
        let anchor_segment = if !before_code.is_empty() {
            before_code.last().unwrap().clone()
        } else {
            target_segment.clone()
        };

        let first_code = reversed_raw_stack
            .after(&target_segment)
            .filter(|s: &ErasedSegment| s.is_code())
            .first()
            .cloned();

        let is_one_line = first_code
            .is_some_and(|segment| Self::is_one_line_statement(parent_segment, segment.clone()));

        // We can tidy up any whitespace between the segment and the preceding
        // code/comment segment. Don't mess with the comment spacing/placement.
        let whitespace_deletions = before_segment.take_while(|segment| segment.is_whitespace());
        SegmentMoveContext {
            anchor_segment,
            is_one_line,
            before_segment,
            whitespace_deletions,
        }
    }
}

struct SegmentMoveContext {
    anchor_segment: ErasedSegment,
    is_one_line: bool,
    before_segment: Segments,
    whitespace_deletions: Segments,
}

impl SegmentMoveContext {
    /// Keep the newline ending a line comment if moving the semicolon would
    /// otherwise comment out the next statement or a following comment.
    fn whitespace_to_delete(
        self,
        target: &ErasedSegment,
        parent: &ErasedSegment,
        newline_anchor: Option<&ErasedSegment>,
    ) -> Segments {
        let mut deletions = self.whitespace_deletions;
        // Segments run backwards from the semicolon. If it moves after the
        // comment, the fix itself supplies the newline that ends the comment.
        if let Some(comment) = self.before_segment.base.get(deletions.len())
            && comment.is_type(SyntaxKind::InlineComment)
            && Some(comment) != newline_anchor
            && let Some(newline) = deletions
                .base
                .iter()
                .rposition(|s| s.is_type(SyntaxKind::Newline))
            && Segments::from_vec(parent.get_raw_segments(), None)
                .iter_after_while(target, |s| !s.is_type(SyntaxKind::Newline))
                .any(|s| s.is_code() || (newline_anchor.is_some() && s.is_comment()))
        {
            deletions.base.remove(newline);
        }
        deletions
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum EditType {
    CreateAfter,
}

fn choose_anchor_segment(
    root_segment: &ErasedSegment,
    edit_type: EditType,
    segment: &ErasedSegment,
    filter_meta: bool,
) -> ErasedSegment {
    if !matches!(edit_type, EditType::CreateAfter) {
        return segment.clone();
    }

    let mut anchor = segment.clone();
    let mut child = segment.clone();

    let mut path = root_segment
        .path_to(segment)
        .into_iter()
        .map(|it| it.segment)
        .collect_vec();
    path.reverse();

    for seg in path {
        if seg.can_start_end_non_code() {
            break;
        }

        let mut children_lists = Vec::new();
        if filter_meta {
            children_lists.push(
                seg.segments()
                    .iter()
                    .filter(|child| !child.is_meta())
                    .cloned()
                    .collect_vec(),
            );
        }
        children_lists.push(seg.segments().to_vec());
        for children in children_lists {
            match edit_type {
                EditType::CreateAfter if children.last().unwrap().id() == child.id() => {
                    anchor = seg.clone();
                    child = seg;
                    break;
                }
                _ => {}
            }
        }
    }

    anchor
}
