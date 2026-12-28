use std::borrow::Cow;
use std::mem::take;

use hashbrown::{HashMap, HashSet};
use itertools::{Itertools, chain, enumerate};
use smol_str::SmolStr;
use sqruff_lib_core::dialects::syntax::{SyntaxKind, SyntaxSet};
use sqruff_lib_core::lint_fix::LintFix;
use sqruff_lib_core::parser::segments::{BlockType, ErasedSegment, SegmentBuilder, Tables};
use strum_macros::EnumString;

use super::elements::{ReflowBlock, ReflowElement, ReflowPoint, ReflowSequenceType};
use super::helpers::fixes_from_results;
use super::rebreak::{LinePosition, RebreakSpan, identify_rebreak_spans};
use crate::core::rules::LintResult;
use crate::utils::reflow::elements::IndentStats;

fn has_untemplated_newline(point: &ReflowPoint) -> bool {
    if !point
        .class_types()
        .intersects(const { &SyntaxSet::new(&[SyntaxKind::Newline, SyntaxKind::Placeholder]) })
    {
        return false;
    }
    point.segments().iter().any(|segment| {
        (segment.is_type(SyntaxKind::Newline)
            && segment
                .get_position_marker()
                .is_none_or(|position_marker| position_marker.is_literal()))
            || (segment.is_type(SyntaxKind::Placeholder)
                && segment.block_type() == Some(BlockType::Literal)
                && segment.source_str().contains('\n'))
    })
}

#[derive(Debug, Clone)]
struct IndentPoint {
    idx: usize,
    indent_impulse: isize,
    indent_trough: isize,
    initial_indent_balance: isize,
    last_line_break_idx: Option<usize>,
    is_line_break: bool,
    untaken_indents: Vec<isize>,
}

impl IndentPoint {
    fn closing_indent_balance(&self) -> isize {
        self.initial_indent_balance + self.indent_impulse
    }
}

#[derive(Debug, Clone)]
struct IndentLine {
    initial_indent_balance: isize,
    indent_points: Vec<IndentPoint>,
}

impl IndentLine {
    pub(crate) fn is_all_comments(&self, elements: &ReflowSequenceType) -> bool {
        self.block_segments(elements).all(|seg| {
            matches!(
                seg.get_type(),
                SyntaxKind::InlineComment | SyntaxKind::BlockComment | SyntaxKind::Comment
            )
        })
    }

    fn block_segments<'a>(
        &self,
        elements: &'a ReflowSequenceType,
    ) -> impl Iterator<Item = &'a ErasedSegment> {
        self.blocks(elements).map(|it| it.segment())
    }

    fn is_all_templates(&self, elements: &ReflowSequenceType) -> bool {
        self.blocks(elements).all(|b| b.is_all_unrendered())
    }

    fn is_source_only_template_line(&self, elements: &ReflowSequenceType) -> bool {
        let mut segments = self.block_segments(elements).peekable();
        segments.peek().is_some()
            && segments.all(|seg| {
                seg.is_type(SyntaxKind::Placeholder)
                    && matches!(
                        seg.block_type(),
                        Some(
                            BlockType::BlockStart
                                | BlockType::BlockMid
                                | BlockType::BlockEnd
                                | BlockType::SkippedSource
                                | BlockType::Comment
                        )
                    )
            })
    }

    fn blocks<'a>(
        &self,
        elements: &'a ReflowSequenceType,
    ) -> impl Iterator<Item = &'a ReflowBlock> {
        let slice = if self
            .indent_points
            .last()
            .unwrap()
            .last_line_break_idx
            .is_none()
        {
            0..self.indent_points.last().unwrap().idx
        } else {
            self.indent_points.first().unwrap().idx..self.indent_points.last().unwrap().idx
        };

        elements[slice].iter().filter_map(ReflowElement::as_block)
    }
}

impl IndentLine {
    fn from_points(indent_points: Vec<IndentPoint>) -> Self {
        let starting_balance = if indent_points.last().unwrap().last_line_break_idx.is_some() {
            indent_points[0].closing_indent_balance()
        } else {
            0
        };

        IndentLine {
            initial_indent_balance: starting_balance,
            indent_points,
        }
    }

    fn closing_balance(&self) -> isize {
        self.indent_points.last().unwrap().closing_indent_balance()
    }

    fn opening_balance(&self) -> isize {
        if self
            .indent_points
            .last()
            .unwrap()
            .last_line_break_idx
            .is_none()
        {
            return 0;
        }

        self.indent_points[0].closing_indent_balance()
    }

    fn desired_indent_units(&self, forced_indents: &[usize]) -> isize {
        let relevant_untaken_indents: usize = if self.indent_points[0].indent_trough != 0 {
            self.indent_points[0]
                .untaken_indents
                .iter()
                .filter(|&&i| {
                    i <= self.initial_indent_balance
                        - (self.indent_points[0].indent_impulse
                            - self.indent_points[0].indent_trough)
                })
                .count()
        } else {
            self.indent_points[0].untaken_indents.len()
        };

        self.initial_indent_balance - relevant_untaken_indents as isize
            + forced_indents.len() as isize
    }
}

impl std::fmt::Display for IndentLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let indent_points_str = self
            .indent_points
            .iter()
            .map(|ip| {
                format!(
                    "iPt@{}({}, {}, {}, {:?}, {}, {:?})",
                    ip.idx,
                    ip.indent_impulse,
                    ip.indent_trough,
                    ip.initial_indent_balance,
                    ip.last_line_break_idx,
                    ip.is_line_break,
                    ip.untaken_indents
                )
            })
            .collect::<Vec<String>>()
            .join(", ");

        write!(
            f,
            "IndentLine(iib={}, ipts=[{}])",
            self.initial_indent_balance, indent_points_str
        )
    }
}

fn revise_comment_lines(
    lines: &mut Vec<IndentLine>,
    elements: &ReflowSequenceType,
    ignore_comment_lines: bool,
) {
    if ignore_comment_lines {
        lines.retain(|line| !line.is_all_comments(elements));
        return;
    }

    let mut comment_line_buffer = Vec::new();
    let mut changes = Vec::new();

    for (idx, line) in enumerate(&mut *lines) {
        if line.is_all_comments(elements) {
            comment_line_buffer.push(idx);
        } else {
            for comment_line_idx in comment_line_buffer.drain(..) {
                changes.push((comment_line_idx, line.initial_indent_balance));
            }
        }
    }

    let changes = changes.into_iter().chain(
        comment_line_buffer
            .into_iter()
            .map(|comment_line_idx| (comment_line_idx, 0)),
    );
    for (comment_line_idx, initial_indent_balance) in changes {
        lines[comment_line_idx].initial_indent_balance = initial_indent_balance;
    }
}

/// Drop unrendered `{% if %}` lines that are rendered elsewhere in the
/// template, so they don't throw off templated-line detection. Mirrors
/// SQLFluff's `_revise_skipped_source_lines`.
fn revise_skipped_source_lines(lines: &mut Vec<IndentLine>, elements: &ReflowSequenceType) {
    let mut if_locs: HashMap<(usize, usize), Vec<(usize, usize)>> = HashMap::new();
    let mut skipped_source_blocks: Vec<((usize, usize), (usize, usize))> = Vec::new();

    for line in lines.iter() {
        let mut has_skipped_source = false;
        let mut template_loc: Option<(usize, usize)> = None;
        let mut source_loc: Option<(usize, usize)> = None;
        for (i, seg) in line.block_segments(elements).enumerate() {
            if !seg.is_type(SyntaxKind::Placeholder) {
                break;
            }
            let block_type = seg.block_type();
            if i == 0 {
                if block_type != Some(BlockType::BlockStart) {
                    break;
                }
                let pm = seg.get_position_marker().unwrap();
                template_loc = Some(pm.templated_position());
                source_loc = Some(pm.source_position());
                if_locs
                    .entry(source_loc.unwrap())
                    .or_default()
                    .push(template_loc.unwrap());
            } else if block_type == Some(BlockType::SkippedSource) {
                has_skipped_source = true;
            } else if block_type == Some(BlockType::BlockEnd)
                && has_skipped_source
                && let (Some(s), Some(t)) = (source_loc, template_loc)
            {
                skipped_source_blocks.push((s, t));
            }
        }
    }

    let mut ignore_locs: Vec<(usize, usize)> = Vec::new();
    for (source_loc, template_loc) in &skipped_source_blocks {
        if let Some(others) = if_locs.get(source_loc) {
            for other in others {
                if !skipped_source_blocks.contains(&(*source_loc, *other)) {
                    ignore_locs.push(*template_loc);
                }
            }
        }
    }

    let mut remove_idxs = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let Some(seg) = line.block_segments(elements).next() else {
            continue;
        };
        if !seg.is_type(SyntaxKind::Placeholder) || seg.block_type() != Some(BlockType::BlockStart)
        {
            continue;
        }
        let template_loc = seg.get_position_marker().unwrap().templated_position();
        if ignore_locs.contains(&template_loc) {
            remove_idxs.push(idx);
        }
    }
    for idx in remove_idxs.into_iter().rev() {
        lines.remove(idx);
    }
}

/// Make template-block lines indent consistently. Mirrors SQLFluff's
/// `_revise_templated_lines` (cases 1/2/3 of the docstring there).
fn revise_templated_lines(lines: &mut Vec<IndentLine>, elements: &ReflowSequenceType) {
    let mut depths: HashMap<u32, Vec<isize>> = HashMap::new();
    let mut grouped: HashMap<u32, Vec<usize>> = HashMap::new();

    for (idx, line) in lines.iter().enumerate() {
        if !line.is_all_templates(elements) {
            continue;
        }
        for block in line.blocks(elements) {
            if let Some(uuid) = block.segment().block_uuid() {
                grouped.entry(uuid).or_default().push(idx);
                depths
                    .entry(uuid)
                    .or_default()
                    .push(line.initial_indent_balance);
            }
        }
    }

    // Most-indented groups first; tie-break by uuid for determinism.
    let mut sorted_group_indices: Vec<u32> = grouped.keys().copied().collect();
    sorted_group_indices.sort_by(|a, b| {
        let ma = depths[a].iter().max().unwrap();
        let mb = depths[b].iter().max().unwrap();
        mb.cmp(ma).then(a.cmp(b))
    });

    for group_idx in 0..sorted_group_indices.len() {
        let group_uuid = sorted_group_indices[group_idx];
        let group_lines = grouped[&group_uuid].clone();

        // Case 1: already consistent.
        let distinct: HashSet<isize> = group_lines
            .iter()
            .map(|&idx| lines[idx].initial_indent_balance)
            .collect();
        if distinct.len() == 1 {
            continue;
        }

        // Build the set of indent options for each line.
        let mut options: Vec<HashSet<isize>> = Vec::new();
        for &idx in &group_lines {
            let line = &lines[idx];
            let mut steps: HashSet<isize> = HashSet::from([line.initial_indent_balance]);

            let first_point_idx = line.indent_points[0].idx;
            let first_segment = &elements[first_point_idx + 1].segments()[0];
            if first_segment.is_type(SyntaxKind::TemplateLoop) {
                continue;
            }

            // Backward look through the preceding points.
            let mut indent_balance = line.initial_indent_balance;
            for i in (1..=first_point_idx).rev() {
                let element = &elements[i];
                if let Some(point) = element.as_point() {
                    for indent_val in point.get_indent_segment_vals(true).into_iter().rev() {
                        indent_balance -= indent_val;
                        steps.insert(indent_balance);
                    }
                } else {
                    let seg0 = &element.segments()[0];
                    if !seg0.is_type(SyntaxKind::Placeholder) {
                        break;
                    }
                    if !matches!(
                        seg0.block_type(),
                        Some(
                            BlockType::BlockStart
                                | BlockType::BlockEnd
                                | BlockType::SkippedSource
                                | BlockType::BlockMid
                        )
                    ) {
                        break;
                    }
                }
            }

            // Forward look through the post point.
            indent_balance = line.initial_indent_balance;
            let last_point_idx = line.indent_points.last().unwrap().idx;
            let last_point = elements[last_point_idx].as_point().unwrap();
            for indent_val in last_point.get_indent_segment_vals(true) {
                indent_balance += indent_val;
                steps.insert(indent_balance);
            }

            let case_type = if first_segment.is_type(SyntaxKind::Placeholder) {
                first_segment.block_type()
            } else {
                None
            };

            if matches!(case_type, Some(BlockType::BlockStart | BlockType::BlockMid)) {
                let mut forward_indent_balance = line.initial_indent_balance;
                for element in &elements[line.indent_points[0].idx..] {
                    if let Some(block) = element.as_block() {
                        if !block.is_all_unrendered() {
                            break;
                        }
                        continue;
                    }
                    let point = element.as_point().unwrap();
                    for indent_val in point.get_indent_segment_vals(true) {
                        forward_indent_balance += indent_val;
                        steps.insert(forward_indent_balance);
                    }
                }
            }

            if matches!(case_type, Some(BlockType::BlockEnd | BlockType::BlockMid))
                && idx > 0
                && first_point_idx >= 1
                && first_point_idx - 1 == lines[idx - 1].indent_points[0].idx + 1
            {
                let seg = &elements[first_point_idx - 1].segments()[0];
                if seg.is_type(SyntaxKind::Placeholder)
                    && seg.block_type() == Some(BlockType::BlockEnd)
                {
                    let mut v = line.initial_indent_balance;
                    while v < lines[idx - 1].initial_indent_balance {
                        steps.insert(v);
                        v += 1;
                    }
                }
            }

            options.push(steps);
        }

        // Work out the indents _between_ the group lines, ignoring outer loops.
        // SQLFluff treats index 0 as falsy here, so map it to None.
        let mut last_group_line: Option<usize> = group_lines.first().copied().filter(|&l| l != 0);
        let mut net_balance: isize = 0;
        let mut balance_trough: Option<isize> = None;
        let mut temp_balance_trough: Option<isize> = None;
        let mut inner_lines: Vec<usize> = Vec::new();

        for idx in (group_lines[0] + 1)..=group_lines[group_lines.len() - 1] {
            // Reset on outer-group lines (then fall through, matching SQLFluff).
            for grp in &sorted_group_indices[group_idx + 1..] {
                if grouped[grp].contains(&idx) {
                    last_group_line = None;
                    net_balance = 0;
                    temp_balance_trough = None;
                    break;
                }
            }

            if group_lines.contains(&idx) {
                if let Some(lgl) = last_group_line {
                    inner_lines.extend((lgl + 1)..idx);
                }
                if let Some(tbt) = temp_balance_trough {
                    balance_trough = Some(balance_trough.map_or(tbt, |bt| bt.min(tbt)));
                    temp_balance_trough = None;
                }
                last_group_line = Some(idx);
                net_balance = 0;
            } else if last_group_line.is_some() {
                let is_subgroup_line = sorted_group_indices[..group_idx]
                    .iter()
                    .any(|grp| grouped[grp].contains(&idx));
                let ips = &lines[idx].indent_points;
                for ip in &ips[..ips.len().saturating_sub(1)] {
                    // Don't count the trough on already-covered block ends/mids.
                    if elements[ip.idx + 1]
                        .class_types()
                        .contains(SyntaxKind::Placeholder)
                        && matches!(
                            elements[ip.idx + 1].segments()[0].block_type(),
                            Some(BlockType::BlockEnd | BlockType::BlockMid)
                        )
                    {
                        continue;
                    }

                    if ip.indent_trough < 0 && !is_subgroup_line {
                        let next_group_line = group_lines
                            .iter()
                            .copied()
                            .filter(|&n| n > idx)
                            .min()
                            .unwrap();
                        let next_start = lines[next_group_line].indent_points[0].idx;
                        let rendered_between = elements[ip.idx..next_start]
                            .iter()
                            .any(|e| e.as_block().is_some_and(|b| !b.is_all_unrendered()));
                        if !rendered_between {
                            continue;
                        }

                        let this_trough = net_balance + ip.indent_trough;
                        let mut dedented_untaken = false;
                        if ip.indent_impulse < 0 {
                            let mut b = ip.initial_indent_balance;
                            while b > ip.closing_indent_balance() {
                                if ip.untaken_indents.contains(&b) {
                                    dedented_untaken = true;
                                }
                                b -= 1;
                            }
                        }
                        if this_trough == 0 && dedented_untaken {
                            net_balance += ip.indent_impulse;
                            continue;
                        }
                        temp_balance_trough =
                            Some(temp_balance_trough.map_or(this_trough, |t| t.min(this_trough)));
                    }
                    net_balance += ip.indent_impulse;
                }
            }
        }

        // Evaluate options.
        let overlap: HashSet<isize> = match options.split_first() {
            None => HashSet::new(),
            Some((first, rest)) => rest.iter().fold(first.clone(), |acc, o| {
                acc.intersection(o).copied().collect()
            }),
        };

        let best_indent;
        if overlap.is_empty() || balance_trough.is_some_and(|bt| bt <= 0) {
            // Case 3: cuts across the tree; use the lowest indent.
            best_indent = group_lines
                .iter()
                .map(|&idx| lines[idx].initial_indent_balance)
                .min()
                .unwrap();
            for &idx in &inner_lines {
                lines[idx].initial_indent_balance -= 1;
            }
        } else {
            let mut overlap = overlap;
            let mut fallback = 0;
            if overlap.len() > 1 {
                let check_lines = [group_lines[0] + 1, group_lines[group_lines.len() - 1] - 1];
                fallback = check_lines
                    .iter()
                    .map(|&idx| lines[idx].initial_indent_balance)
                    .max()
                    .unwrap();
                for &idx in &check_lines {
                    overlap.remove(&lines[idx].initial_indent_balance);
                }
            }
            best_indent = if overlap.is_empty() {
                fallback
            } else {
                *overlap.iter().max().unwrap()
            };
        }

        for &idx in &group_lines {
            lines[idx].initial_indent_balance = best_indent;
        }
    }

    // Drop lines whose placeholder source spans newlines (we can only fix the
    // start of such a tag).
    let mut remove_idxs = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let first_seg = &elements[line.indent_points[0].idx + 1].segments()[0];
        let src = first_seg.source_str();
        if src.as_str() != first_seg.raw().as_str() && src.contains('\n') {
            remove_idxs.push(idx);
        }
    }
    for idx in remove_idxs.into_iter().rev() {
        lines.remove(idx);
    }
}

/// Align suppressed loop renderings with the rendered copies of the same
/// source line. Otherwise a conditional trailing comma can alternate between
/// two indentation depths on successive fix passes.
fn revise_loop_repeated_lines(lines: &mut [IndentLine], elements: &ReflowSequenceType) {
    let mut groups: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (idx, line) in lines.iter().enumerate() {
        let Some(first_block) = line.blocks(elements).next() else {
            continue;
        };
        let Some(marker) = first_block.segment().get_position_marker() else {
            continue;
        };
        let source = &marker.source_slice;
        groups
            .entry((source.start, source.end))
            .or_default()
            .push(idx);
    }

    for group in groups.values() {
        if group.len() < 2 {
            continue;
        }
        let mut rendered = Vec::new();
        let mut unrendered = Vec::new();
        for &idx in group {
            if lines[idx].is_all_templates(elements) {
                unrendered.push(idx);
            } else {
                rendered.push(idx);
            }
        }
        align_suppressed_loop_balances(lines, &rendered, &unrendered);
    }
}

fn align_suppressed_loop_balances(
    lines: &mut [IndentLine],
    rendered: &[usize],
    unrendered: &[usize],
) {
    if unrendered.is_empty() || rendered.is_empty() {
        return;
    }
    let mut counts: HashMap<isize, usize> = HashMap::new();
    for &idx in rendered {
        *counts.entry(lines[idx].initial_indent_balance).or_default() += 1;
    }
    // Most common rendered balance, with the larger balance winning ties.
    let target = counts
        .into_iter()
        .max_by_key(|(balance, count)| (*count, *balance))
        .unwrap()
        .0;
    for &idx in unrendered {
        lines[idx].initial_indent_balance = target;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IndentUnit {
    Tab,
    Space(usize),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, EnumString)]
#[strum(serialize_all = "lowercase")]
pub enum ImplicitIndents {
    #[default]
    Forbid,
    Allow,
    Require,
}

impl Default for IndentUnit {
    fn default() -> Self {
        IndentUnit::Space(4)
    }
}

impl IndentUnit {
    pub fn from_type_and_size(indent_type: &str, indent_size: usize) -> Self {
        match indent_type {
            "tab" => IndentUnit::Tab,
            "space" => IndentUnit::Space(indent_size),
            _ => unreachable!("Invalid indent type {}", indent_type),
        }
    }
}

pub fn construct_single_indent(indent_unit: IndentUnit) -> Cow<'static, str> {
    match indent_unit {
        IndentUnit::Tab => "\t".into(),
        IndentUnit::Space(space_size) => " ".repeat(space_size).into(),
    }
}

fn prune_untaken_indents(
    untaken_indents: Vec<isize>,
    incoming_balance: isize,
    indent_stats: &IndentStats,
    has_newline: bool,
) -> Vec<isize> {
    let new_balance_threshold = if indent_stats.trough < indent_stats.impulse {
        incoming_balance + indent_stats.impulse + indent_stats.trough
    } else {
        incoming_balance + indent_stats.impulse
    };

    let mut pruned_untaken_indents: Vec<_> = untaken_indents
        .iter()
        .filter(|&x| x <= &new_balance_threshold)
        .copied()
        .collect();

    if indent_stats.impulse > indent_stats.trough && !has_newline {
        for i in indent_stats.trough..indent_stats.impulse {
            let indent_val = incoming_balance + i + 1;

            if !indent_stats
                .implicit_indents
                .contains(&(indent_val - incoming_balance))
            {
                pruned_untaken_indents.push(indent_val);
            }
        }
    }

    pruned_untaken_indents
}

fn update_crawl_balances(
    untaken_indents: Vec<isize>,
    incoming_balance: isize,
    indent_stats: &IndentStats,
    has_newline: bool,
) -> (isize, Vec<isize>) {
    let new_untaken_indents =
        prune_untaken_indents(untaken_indents, incoming_balance, indent_stats, has_newline);
    let new_balance = incoming_balance + indent_stats.impulse;

    (new_balance, new_untaken_indents)
}

fn crawl_indent_points(
    elements: &ReflowSequenceType,
    implicit_indents: ImplicitIndents,
) -> Vec<IndentPoint> {
    let mut acc = Vec::new();

    let mut last_line_break_idx = None;
    let mut indent_balance = 0;
    let mut untaken_indents = Vec::new();
    let mut cached_indent_stats = None;
    let mut cached_point = None;

    for (idx, elem) in enumerate(elements) {
        if let ReflowElement::Point(elem) = elem {
            let mut indent_stats =
                IndentStats::from_combination(cached_indent_stats.clone(), elem.indent_impulse());

            if !indent_stats.implicit_indents.is_empty() {
                let mut unclosed_bracket = false;

                if implicit_indents != ImplicitIndents::Forbid
                    && elements[idx + 1]
                        .class_types()
                        .contains(SyntaxKind::StartBracket)
                {
                    let depth = elements[idx + 1]
                        .as_block()
                        .unwrap()
                        .depth_info()
                        .stack_depth;

                    let elems = &elements[idx + 1..];
                    unclosed_bracket = elems.is_empty();

                    for elem_j in elems {
                        if let Some(elem_j) = elem_j.as_point() {
                            if elem_j.num_newlines() > 0 {
                                unclosed_bracket = true;
                                break;
                            }
                        } else if elem_j.class_types().contains(SyntaxKind::EndBracket)
                            && elem_j.as_block().unwrap().depth_info().stack_depth == depth
                        {
                            unclosed_bracket = false;
                            break;
                        } else {
                            unclosed_bracket = true;
                        }
                    }
                }

                if unclosed_bracket || implicit_indents == ImplicitIndents::Forbid {
                    indent_stats.implicit_indents = Default::default();
                }
            }

            // Was there a cache?
            if cached_indent_stats.is_some() {
                let cached_point: &IndentPoint = cached_point.as_ref().unwrap();

                if cached_point.is_line_break {
                    acc.push(IndentPoint {
                        idx: cached_point.idx,
                        indent_impulse: indent_stats.impulse,
                        indent_trough: indent_stats.trough,
                        initial_indent_balance: indent_balance,
                        last_line_break_idx: cached_point.last_line_break_idx,
                        is_line_break: true,
                        untaken_indents: untaken_indents.clone(),
                    });
                    // Before zeroing, crystallise any effect on overall
                    // balances.

                    (indent_balance, untaken_indents) =
                        update_crawl_balances(untaken_indents, indent_balance, &indent_stats, true);

                    let implicit_indents = take(&mut indent_stats.implicit_indents);
                    indent_stats = IndentStats {
                        impulse: 0,
                        trough: 0,
                        implicit_indents,
                    };
                } else {
                    acc.push(IndentPoint {
                        idx: cached_point.idx,
                        indent_impulse: 0,
                        indent_trough: 0,
                        initial_indent_balance: indent_balance,
                        last_line_break_idx: cached_point.last_line_break_idx,
                        is_line_break: false,
                        untaken_indents: untaken_indents.clone(),
                    });
                }
            }

            // Reset caches.
            cached_indent_stats = None;
            cached_point = None;

            // Do we have a newline?
            let has_newline = has_untemplated_newline(elem) && Some(idx) != last_line_break_idx;

            // Construct the point we may yield
            let indent_point = IndentPoint {
                idx,
                indent_impulse: indent_stats.impulse,
                indent_trough: indent_stats.trough,
                initial_indent_balance: indent_balance,
                last_line_break_idx,
                is_line_break: has_newline,
                untaken_indents: untaken_indents.clone(),
            };

            if has_newline {
                last_line_break_idx = idx.into();
            }

            // Delay indentation across comments and invisible template markers: neither
            // represents source text that can be meaningfully indented before.
            let next_element = &elements[idx + 1];
            if next_element.class_types().intersects(
                const {
                    &SyntaxSet::new(&[
                        SyntaxKind::Comment,
                        SyntaxKind::InlineComment,
                        SyntaxKind::BlockComment,
                    ])
                },
            ) || (next_element.class_types().contains(SyntaxKind::Placeholder)
                && next_element.segments()[0].source_str().is_empty())
            {
                cached_indent_stats = indent_stats.clone().into();
                cached_point = indent_point.clone().into();

                continue;
            } else if has_newline
                || indent_stats.impulse != 0
                || indent_stats.trough != 0
                || idx == 0
                || elements[idx + 1].segments()[0].is_type(SyntaxKind::EndOfFile)
            {
                acc.push(indent_point);
            }

            (indent_balance, untaken_indents) =
                update_crawl_balances(untaken_indents, indent_balance, &indent_stats, has_newline);
        }
    }

    acc
}

fn map_line_buffers(
    elements: &ReflowSequenceType,
    implicit_indents: ImplicitIndents,
) -> (Vec<IndentLine>, Vec<usize>, HashSet<usize>) {
    let mut lines = Vec::new();
    let mut point_buffer = Vec::new();
    let mut previous_points = HashMap::new();
    let mut untaken_indent_locs = HashMap::new();
    let mut imbalanced_locs = Vec::new();
    let mut implicit_indent_locs = HashSet::new();

    for indent_point in crawl_indent_points(elements, implicit_indents) {
        point_buffer.push(indent_point.clone());
        previous_points.insert(indent_point.idx, indent_point.clone());

        let indent_stats = elements[indent_point.idx]
            .as_point()
            .unwrap()
            .indent_impulse();

        if implicit_indents == ImplicitIndents::Require
            && !indent_stats.implicit_indents.is_empty()
            && indent_point.is_line_break
        {
            implicit_indent_locs.insert(indent_point.idx);
        }

        if !indent_point.is_line_break {
            if (indent_stats.implicit_indents.is_empty()
                || implicit_indents == ImplicitIndents::Forbid)
                && indent_point.indent_impulse > indent_point.indent_trough
            {
                untaken_indent_locs.insert(
                    indent_point.initial_indent_balance + indent_point.indent_impulse,
                    indent_point.idx,
                );
            }

            continue;
        }

        lines.push(IndentLine::from_points(point_buffer.clone()));

        let following_class_types = elements[indent_point.idx + 1].class_types();
        if indent_point.indent_trough != 0 && !following_class_types.contains(SyntaxKind::EndOfFile)
        {
            let passing_indents = Range::new(
                indent_point.initial_indent_balance,
                indent_point.initial_indent_balance + indent_point.indent_trough,
                -1,
            )
            .reversed();

            for i in passing_indents {
                let Some(&loc) = untaken_indent_locs.get(&i) else {
                    break;
                };

                if elements[loc + 1]
                    .class_types()
                    .contains(SyntaxKind::StartBracket)
                {
                    continue;
                }

                if point_buffer.iter().any(|ip| ip.idx == loc) {
                    continue;
                }

                let mut _pt = None;
                for j in loc..indent_point.idx {
                    if let Some(pt) = previous_points.get(&j)
                        && pt.is_line_break
                    {
                        _pt = Some(pt);
                        break;
                    }
                }

                let _pt = _pt.unwrap();

                // Then check if all comments.
                if (_pt.idx + 1..indent_point.idx).step_by(2).all(|k| {
                    elements[k].class_types().intersects(
                        const {
                            &SyntaxSet::new(&[
                                SyntaxKind::Comment,
                                SyntaxKind::InlineComment,
                                SyntaxKind::BlockComment,
                            ])
                        },
                    )
                }) {
                    // It is all comments. Ignore it.
                    continue;
                }

                imbalanced_locs.push(loc);
            }
        }

        untaken_indent_locs
            .retain(|&k, _| k <= indent_point.initial_indent_balance + indent_point.indent_trough);
        point_buffer = vec![indent_point];
    }

    if point_buffer.len() > 1 {
        lines.push(IndentLine::from_points(point_buffer));
    }

    (lines, imbalanced_locs, implicit_indent_locs)
}

fn deduce_line_current_indent(
    elements: &ReflowSequenceType,
    last_line_break_idx: Option<usize>,
) -> SmolStr {
    let mut indent_seg = None;

    if elements[0].segments().is_empty() {
        return "".into();
    } else if let Some(last_line_break_idx) = last_line_break_idx {
        indent_seg = elements[last_line_break_idx]
            .as_point()
            .unwrap()
            .get_indent_segment();
    } else if matches!(elements[0], ReflowElement::Point(_))
        && elements[0].segments()[0]
            .get_position_marker()
            .is_some_and(|marker| marker.working_loc() == (1, 1))
    {
        if elements[0].segments()[0].is_type(SyntaxKind::Placeholder) {
            unimplemented!()
        } else {
            for segment in elements[0].segments().iter().rev() {
                if segment.is_type(SyntaxKind::Whitespace) && !segment.is_templated() {
                    indent_seg = Some(segment);
                    break;
                }
            }

            if let Some(seg) = indent_seg
                && !seg.is_type(SyntaxKind::Whitespace)
            {
                indent_seg = None;
            }
        }
    }

    let Some(indent_seg) = indent_seg else {
        return "".into();
    };

    if indent_seg.is_type(SyntaxKind::Placeholder) {
        indent_seg.source_str().rsplit('\n').next().unwrap().into()
    } else if indent_seg.get_position_marker().is_none() || !indent_seg.is_templated() {
        indent_seg.raw().clone()
    } else {
        unimplemented!()
    }
}

fn lint_line_starting_indent(
    tables: &Tables,
    elements: &mut ReflowSequenceType,
    indent_line: &IndentLine,
    single_indent: &str,
    forced_indents: &[usize],
    starting_indent_compensation_spaces: usize,
) -> Vec<LintResult> {
    let indent_points = &indent_line.indent_points;
    // Set up the default anchor
    let initial_point_idx = indent_points[0].idx;
    let before = elements[initial_point_idx + 1].segments()[0].clone();

    // Find initial indent, and deduce appropriate string indent.
    let current_indent =
        deduce_line_current_indent(elements, indent_points.last().unwrap().last_line_break_idx);
    let initial_point = elements[initial_point_idx].as_point().unwrap();
    let desired_indent_units = indent_line.desired_indent_units(forced_indents);
    let desired_starting_indent = calculate_desired_starting_indent(
        desired_indent_units,
        single_indent,
        starting_indent_compensation_spaces,
    );

    if current_indent == desired_starting_indent {
        return Vec::new();
    }

    if initial_point_idx > 0 && initial_point_idx < elements.len() - 1 {
        if elements[initial_point_idx + 1].class_types().intersects(
            const {
                &SyntaxSet::new(&[
                    SyntaxKind::Comment,
                    SyntaxKind::BlockComment,
                    SyntaxKind::InlineComment,
                ])
            },
        ) {
            let last_indent =
                deduce_line_current_indent(elements, indent_points[0].last_line_break_idx);

            if current_indent.len() == last_indent.len() {
                return Vec::new();
            }
        }

        if elements[initial_point_idx - 1]
            .class_types()
            .contains(SyntaxKind::BlockComment)
            && elements[initial_point_idx + 1]
                .class_types()
                .contains(SyntaxKind::BlockComment)
            && current_indent.len() > desired_starting_indent.len()
        {
            return Vec::new();
        }
    }

    let (new_results, new_point) = if indent_points[0].idx == 0 && !indent_points[0].is_line_break {
        let init_seg = &elements[indent_points[0].idx].segments()[0];
        let fixes = if init_seg.is_type(SyntaxKind::Placeholder) {
            unimplemented!()
        } else {
            initial_point
                .segments()
                .iter()
                .cloned()
                .map(LintFix::delete)
                .collect_vec()
        };

        (
            vec![LintResult::new(
                initial_point.segments()[0].clone().into(),
                fixes,
                Some("First line should not be indented.".into()),
                None,
            )],
            ReflowPoint::new(Vec::new()),
        )
    } else {
        initial_point.indent_to(
            tables,
            &desired_starting_indent,
            None,
            before.into(),
            None,
            None,
        )
    };

    elements[initial_point_idx] = new_point.into();

    new_results
}

fn calculate_desired_starting_indent(
    desired_indent_units: isize,
    single_indent: &str,
    starting_indent_compensation_spaces: usize,
) -> String {
    let mut desired_starting_indent = desired_indent_units
        .try_into()
        .map_or(String::new(), |n| single_indent.repeat(n));

    if starting_indent_compensation_spaces == 0 {
        return desired_starting_indent;
    }

    // At indent level zero (for example, leading commas between top-level
    // CTEs), there is no indentation to compensate. This is expected and
    // should be a silent no-op rather than a warning.
    if desired_indent_units == 0 {
        log::debug!("No indentation at indent level zero. Skipping indentation compensation.");
        return desired_starting_indent;
    }

    if desired_starting_indent.len() < starting_indent_compensation_spaces {
        log::warn!(
            "Not enough space to compensate indentation. Ignoring indentation compensation."
        );
        return desired_starting_indent;
    }

    log::debug!(
        "Compensating the starting indent by {starting_indent_compensation_spaces} spaces."
    );
    desired_starting_indent
        .truncate(desired_starting_indent.len() - starting_indent_compensation_spaces);
    desired_starting_indent
}

fn lint_line_untaken_positive_indents(
    tables: &Tables,
    elements: &mut [ReflowElement],
    indent_line: &IndentLine,
    single_indent: &str,
    imbalanced_indent_locs: &[usize],
    implicit_indent_locs: &HashSet<usize>,
) -> (Vec<LintResult>, Vec<usize>) {
    // First check whether this line contains any of the untaken problem points.
    for ip in &indent_line.indent_points {
        if imbalanced_indent_locs.contains(&ip.idx) && !implicit_indent_locs.contains(&ip.idx) {
            // Force it at the relevant position.
            let desired_indent = single_indent.repeat(
                (ip.closing_indent_balance() - ip.untaken_indents.len() as isize).max(0) as usize,
            );
            let target_point = elements[ip.idx].as_point().unwrap();

            let (results, new_point) = target_point.indent_to(
                tables,
                &desired_indent,
                None,
                Some(elements[ip.idx + 1].segments()[0].clone()),
                Some("reflow.indent.imbalance"),
                None,
            );

            elements[ip.idx] = ReflowElement::Point(new_point);
            // Keep track of the indent we forced, by returning it.
            return (results, vec![ip.closing_indent_balance() as usize]);
        }
    }

    // If we don't close the line higher there won't be any.
    let starting_balance = indent_line.opening_balance();
    let last_ip = indent_line.indent_points.last().unwrap();
    // Check whether it closes the opening indent.
    if last_ip.initial_indent_balance + last_ip.indent_trough <= starting_balance {
        return (vec![], vec![]);
    }

    // Account for the closing trough.
    let mut closing_trough = last_ip.initial_indent_balance
        + if last_ip.indent_trough == 0 {
            last_ip.indent_impulse
        } else {
            last_ip.indent_trough
        };

    // Edge case: Adjust closing trough for trailing indents after comments
    // disrupting closing trough.
    let mut _bal = 0;
    for elem in &elements[last_ip.idx + 1..] {
        if let ReflowElement::Point(_) = elem {
            let stats = elem.as_point().unwrap().indent_impulse();
            // If it's positive, stop. We likely won't find enough negative to come.
            if stats.impulse > 0 {
                break;
            }
            closing_trough = _bal + stats.trough;
            _bal += stats.impulse;
        } else if !elem.class_types().intersects(
            const {
                &SyntaxSet::new(&[
                    SyntaxKind::Comment,
                    SyntaxKind::InlineComment,
                    SyntaxKind::BlockComment,
                ])
            },
        ) {
            break;
        }
    }

    // On the way up we're looking for whether the ending balance was an untaken
    // indent or not.
    if !indent_line
        .indent_points
        .last()
        .unwrap()
        .untaken_indents
        .contains(&closing_trough)
    {
        // If the closing point doesn't correspond to an untaken indent within the line
        // (i.e. it _was_ taken), then there won't be an appropriate place to
        // force an indent.
        return (vec![], vec![]);
    }

    // The closing indent balance *does* correspond to an untaken indent on this
    // line. We *should* force a newline at that position.
    let mut target_point_idx = 0;
    let mut desired_indent = String::new();
    for ip in &indent_line.indent_points {
        if ip.closing_indent_balance() == closing_trough {
            target_point_idx = ip.idx;
            desired_indent = single_indent.repeat(
                (ip.closing_indent_balance() - ip.untaken_indents.len() as isize).max(0) as usize,
            );
            break;
        }
    }

    let target_point = elements[target_point_idx].as_point().unwrap();

    let (results, new_point) = target_point.indent_to(
        tables,
        &desired_indent,
        None,
        Some(elements[target_point_idx + 1].segments()[0].clone()),
        Some("reflow.indent.positive"),
        None,
    );

    elements[target_point_idx] = ReflowElement::Point(new_point);
    // Keep track of the indent we forced, by returning it.
    (results, vec![closing_trough as usize])
}

fn lint_line_untaken_negative_indents(
    tables: &Tables,
    elements: &mut ReflowSequenceType,
    indent_line: &IndentLine,
    single_indent: &str,
    forced_indents: &[usize],
) -> Vec<LintResult> {
    let mut results = Vec::new();

    if indent_line.closing_balance() >= indent_line.opening_balance() {
        return Vec::new();
    }

    for ip in indent_line.indent_points.split_last().unwrap().1 {
        if ip.is_line_break || ip.indent_impulse >= 0 {
            continue;
        }

        if ip.initial_indent_balance + ip.indent_trough >= indent_line.opening_balance() {
            continue;
        }

        let covered_indents: HashSet<isize> = Range::new(
            ip.initial_indent_balance,
            ip.initial_indent_balance + ip.indent_trough,
            -1,
        )
        .collect();

        let untaken_indents: HashSet<_> = ip
            .untaken_indents
            .iter()
            .copied()
            .collect::<HashSet<_>>()
            .difference(&forced_indents.iter().map(|it| *it as isize).collect())
            .copied()
            .collect();

        if covered_indents.is_subset(&untaken_indents) {
            continue;
        }

        if elements.get(ip.idx + 1).is_some_and(|elem| {
            elem.class_types().intersects(
                const { &SyntaxSet::new(&[SyntaxKind::StatementTerminator, SyntaxKind::Comma]) },
            )
        }) {
            continue;
        }

        // Template blocks can sit in unusual places in the parse tree. Do not
        // introduce a forced line break immediately before one.
        if elements.get(ip.idx + 1).is_some_and(|element| {
            element.class_types().contains(SyntaxKind::Placeholder)
                && element.segments().iter().any(|segment| {
                    segment.is_type(SyntaxKind::Placeholder)
                        && matches!(
                            segment.block_type(),
                            Some(BlockType::BlockStart | BlockType::BlockMid | BlockType::BlockEnd)
                        )
                })
        }) {
            continue;
        }

        let desired_indent = single_indent.repeat(
            (ip.closing_indent_balance() - ip.untaken_indents.len() as isize
                + forced_indents.len() as isize)
                .max(0) as usize,
        );

        let target_point = elements[ip.idx].as_point().unwrap();
        let (mut new_results, new_point) = target_point.indent_to(
            tables,
            &desired_indent,
            None,
            elements[ip.idx + 1].segments()[0].clone().into(),
            None,
            "reflow.indent.negative".into(),
        );
        elements[ip.idx] = new_point.into();
        results.append(&mut new_results);
    }

    results
}

struct LineIndentContext<'a> {
    single_indent: &'a str,
    imbalanced_indent_locs: &'a [usize],
    starting_indent_compensation_spaces: usize,
    implicit_indent_locs: &'a HashSet<usize>,
}

fn lint_line_buffer_indents(
    tables: &Tables,
    elements: &mut ReflowSequenceType,
    indent_line: IndentLine,
    forced_indents: &mut Vec<usize>,
    context: LineIndentContext<'_>,
) -> Vec<LintResult> {
    let mut results = Vec::new();

    let mut new_results = lint_line_starting_indent(
        tables,
        elements,
        &indent_line,
        context.single_indent,
        forced_indents,
        context.starting_indent_compensation_spaces,
    );
    results.append(&mut new_results);

    let (mut new_results, mut new_indents) = lint_line_untaken_positive_indents(
        tables,
        elements,
        &indent_line,
        context.single_indent,
        context.imbalanced_indent_locs,
        context.implicit_indent_locs,
    );

    if !new_results.is_empty() {
        results.append(&mut new_results);
        forced_indents.append(&mut new_indents);
        return results;
    }

    results.extend(lint_line_untaken_negative_indents(
        tables,
        elements,
        &indent_line,
        context.single_indent,
        forced_indents,
    ));

    forced_indents.retain(|&i| (i as isize) < indent_line.closing_balance());

    results
}

fn convert_newlines_to_spaces(
    tables: &Tables,
    elem_buffer: &ReflowSequenceType,
    implicit_indent_locs: &HashSet<usize>,
) -> Vec<LintResult> {
    let mut results = Vec::new();

    for &idx in implicit_indent_locs {
        let Some(elem) = elem_buffer.get(idx).and_then(ReflowElement::as_point) else {
            continue;
        };

        if elem.num_newlines() == 0 || elem.segments().is_empty() {
            continue;
        }

        let mut replacement_segments = elem
            .segments()
            .iter()
            .filter(|seg| seg.is_type(SyntaxKind::Implicit))
            .cloned()
            .collect_vec();
        replacement_segments.push(SegmentBuilder::whitespace(tables.next_id(), " "));

        let mut fixes = vec![LintFix::replace(
            elem.segments()[0].clone(),
            replacement_segments,
            None,
        )];
        fixes.extend(elem.segments()[1..].iter().cloned().map(LintFix::delete));

        results.push(LintResult::new(
            elem.segments()[0].clone().into(),
            fixes,
            Some("Removed line break in favor of implicit indentation.".into()),
            Some("reflow.indent.require_implicit".into()),
        ));
    }

    results
}

pub struct IndentationExclusions<'a> {
    pub indentation: &'a SyntaxSet,
    pub implicit_indents: &'a SyntaxSet,
}

pub fn lint_indent_points(
    tables: &Tables,
    elements: ReflowSequenceType,
    single_indent: &str,
    exclusions: IndentationExclusions<'_>,
    implicit_indents: ImplicitIndents,
    ignore_comment_lines: bool,
    indentation_align_following: &HashMap<SyntaxKind, usize>,
) -> (ReflowSequenceType, Vec<LintResult>) {
    let (mut lines, imbalanced_indent_locs, mut implicit_indent_locs) =
        map_line_buffers(&elements, implicit_indents);

    let mut results = Vec::new();
    let mut elem_buffer = elements.clone();
    let mut forced_indents = Vec::new();

    revise_skipped_source_lines(&mut lines, &elements);
    revise_templated_lines(&mut lines, &elements);
    revise_loop_repeated_lines(&mut lines, &elements);
    revise_comment_lines(&mut lines, &elements, ignore_comment_lines);

    lines.retain(|line| {
        !line.blocks(&elements).any(|block| {
            block
                .depth_info()
                .stack_class_types
                .iter()
                .any(|class_types| exclusions.indentation.intersects(class_types))
        })
    });

    for line in lines {
        if line.is_source_only_template_line(&elements) {
            continue;
        }

        let starting_indent_compensation_spaces =
            calculate_indent_compensation(&elements, &line, indentation_align_following);

        let line_results = lint_line_buffer_indents(
            tables,
            &mut elem_buffer,
            line,
            &mut forced_indents,
            LineIndentContext {
                single_indent,
                imbalanced_indent_locs: &imbalanced_indent_locs,
                starting_indent_compensation_spaces,
                implicit_indent_locs: &implicit_indent_locs,
            },
        );

        results.extend(line_results);
    }

    if implicit_indents == ImplicitIndents::Require && !implicit_indent_locs.is_empty() {
        implicit_indent_locs.retain(|idx| {
            let Some(block) = elem_buffer.get(idx + 1).and_then(ReflowElement::as_block) else {
                return true;
            };

            !block
                .depth_info()
                .stack_class_types
                .iter()
                .any(|class_types| exclusions.implicit_indents.intersects(class_types))
        });

        // NOTE: Use the original `elements` rather than the working copy.
        // The line pass above may have swapped points in `elem_buffer` for
        // ones holding newly created segments, which can't be fix anchors.
        let mut implicit_results =
            convert_newlines_to_spaces(tables, &elements, &implicit_indent_locs);

        // The line break is being removed, so drop any indent results for the
        // same point. Otherwise they would be conflicting fixes on the same
        // anchor, and neither would be applied.
        let collapsed_anchors: HashSet<u32> = implicit_results
            .iter()
            .flat_map(|res| res.fixes.iter().map(|fix| fix.anchor().id()))
            .collect();
        results.retain(|res| {
            !res.fixes
                .iter()
                .any(|fix| collapsed_anchors.contains(&fix.anchor().id()))
        });

        implicit_results.extend(results);
        results = implicit_results;
    }

    (elem_buffer, results)
}

fn calculate_indent_compensation(
    elements: &ReflowSequenceType,
    line: &IndentLine,
    indentation_align_following: &HashMap<SyntaxKind, usize>,
) -> usize {
    let Some(block) = line.blocks(elements).next() else {
        return 0;
    };
    let segment = block.segment();
    let Some(spaces_after) = indentation_align_following.get(&segment.get_type()) else {
        return 0;
    };

    let compensation = segment.raw().chars().count() + spaces_after;
    log::debug!(
        "Compensating line starting with {:?}: token width {}, following spaces {}.",
        segment.get_type(),
        segment.raw().chars().count(),
        spaces_after
    );
    compensation
}

fn source_char_len(elements: &[ReflowElement]) -> usize {
    let mut char_len = 0;
    let mut last_source_slice = None;

    for seg in elements.iter().flat_map(|elem| elem.segments()) {
        if seg.is_type(SyntaxKind::Indent) || seg.is_type(SyntaxKind::Dedent) {
            continue;
        }

        let Some(pos_marker) = seg.get_position_marker() else {
            break;
        };

        let source_slice = pos_marker.source_slice.clone();
        let source_str = pos_marker.source_str();

        if let Some(pos) = source_str.find('\n') {
            char_len += pos;
            break;
        }

        let slice_len = source_slice.end - source_slice.start;

        if Some(source_slice.clone()) != last_source_slice {
            if !seg.raw().is_empty() && slice_len == 0 {
                char_len += seg.raw().chars().count();
            } else if slice_len == 0 {
                continue;
            } else if pos_marker.is_literal() {
                char_len += seg.raw().chars().count();
                last_source_slice = Some(source_slice);
            } else {
                char_len += source_slice.end - source_slice.start;
                last_source_slice = Some(source_slice);
            }
        }
    }

    char_len
}

/// Wraps an index like Python does: negative indices wrap from the end.
fn wrap_index(idx: isize, len: usize) -> usize {
    if idx < 0 {
        (len as isize + idx) as usize
    } else {
        idx as usize
    }
}

fn rebreak_priorities(spans: Vec<RebreakSpan>, buffer_len: usize) -> HashMap<usize, usize> {
    let mut rebreak_priority = HashMap::with_capacity(spans.len());

    for span in spans {
        // Use isize arithmetic to handle potential negative indices,
        // then wrap like Python does (negative indices count from the end).
        let rebreak_indices: Vec<usize> = match span.line_position {
            LinePosition::Leading => {
                vec![wrap_index(span.start_idx as isize - 1, buffer_len)]
            }
            LinePosition::Trailing => {
                vec![wrap_index(span.end_idx as isize + 1, buffer_len)]
            }
            LinePosition::Alone => vec![
                wrap_index(span.start_idx as isize - 1, buffer_len),
                wrap_index(span.end_idx as isize + 1, buffer_len),
            ],
            _ => {
                unimplemented!()
            }
        };

        let span_raw = span.target.raw().to_uppercase();
        let mut priority = 6;

        if span_raw == "," {
            priority = 1;
        } else if span.target.is_type(SyntaxKind::AssignmentOperator) {
            priority = 2;
        } else if span_raw == "OR" {
            priority = 3;
        } else if span_raw == "AND" {
            priority = 4;
        } else if span.target.is_type(SyntaxKind::ComparisonOperator) {
            priority = 5;
        } else if ["*", "/", "%"].contains(&span_raw.as_str()) {
            priority = 7;
        }

        for rebreak_idx in rebreak_indices {
            rebreak_priority.insert(rebreak_idx, priority);
        }
    }

    rebreak_priority
}

type MatchedIndentsType = HashMap<FloatTypeWrapper, Vec<usize>>;

fn increment_balance(
    input_balance: isize,
    indent_stats: &IndentStats,
    elem_idx: usize,
) -> (isize, MatchedIndentsType) {
    let mut balance = input_balance;
    let mut matched_indents = HashMap::new();

    if indent_stats.trough < 0 {
        for b in 0..indent_stats.trough.abs() {
            let key = FloatTypeWrapper::new((balance + -b) as f64);
            matched_indents
                .entry(key)
                .or_insert_with(Vec::new)
                .push(elem_idx);
        }
        balance += indent_stats.impulse;
    } else if indent_stats.impulse > 0 {
        for b in 0..indent_stats.impulse {
            let key = FloatTypeWrapper::new((balance + b + 1) as f64);
            matched_indents
                .entry(key)
                .or_insert_with(Vec::new)
                .push(elem_idx);
        }
        balance += indent_stats.impulse;
    }

    (balance, matched_indents)
}

fn is_point_before_final_statement_terminator(
    elements: &[ReflowElement],
    point_idx: usize,
) -> bool {
    let mut found_terminator = false;
    for element in &elements[point_idx + 1..] {
        for segment in element.segments() {
            if segment.is_type(SyntaxKind::StatementTerminator) {
                found_terminator = true;
            } else if segment.is_type(SyntaxKind::Newline) {
                return found_terminator;
            } else if segment.is_code() {
                return false;
            }
        }
    }
    found_terminator
}

fn match_indents(
    line_elements: ReflowSequenceType,
    rebreak_priorities: HashMap<usize, usize>,
    newline_idx: usize,
    implicit_indents: ImplicitIndents,
) -> MatchedIndentsType {
    let mut balance = 0;
    let mut matched_indents: MatchedIndentsType = HashMap::new();
    let mut implicit_indent_dict = HashMap::new();

    for (idx, e) in enumerate(&line_elements) {
        let ReflowElement::Point(point) = e else {
            continue;
        };

        let indent_stats = point.indent_impulse();

        let e_idx =
            (newline_idx as isize - line_elements.len() as isize + idx as isize + 1) as usize;

        if !indent_stats.implicit_indents.is_empty() {
            implicit_indent_dict.insert(e_idx, indent_stats.implicit_indents.clone());
        }

        let nmi;
        (balance, nmi) = increment_balance(balance, indent_stats, e_idx);
        if is_point_before_final_statement_terminator(&line_elements, idx) {
            continue;
        }
        for (b, indices) in nmi {
            matched_indents.entry(b).or_default().extend(indices);
        }

        let Some(&priority) = rebreak_priorities.get(&idx) else {
            continue;
        };

        let balance = FloatTypeWrapper::new(balance as f64 + 0.5 + (priority as f64 / 100.0));
        matched_indents.entry(balance).or_default().push(e_idx);
    }

    matched_indents.retain(|_key, value| value != &[newline_idx]);

    if implicit_indents != ImplicitIndents::Forbid {
        let keys: Vec<_> = matched_indents.keys().copied().collect();
        for indent_level in keys {
            let major_points: HashSet<_> = matched_indents[&indent_level]
                .iter()
                .copied()
                .collect::<HashSet<_>>()
                .difference(&HashSet::from([newline_idx]))
                .copied()
                .collect::<HashSet<_>>()
                .difference(&implicit_indent_dict.keys().copied().collect::<HashSet<_>>())
                .copied()
                .collect();

            if major_points.is_empty() {
                matched_indents.remove(&indent_level);
            }
        }
    }

    matched_indents
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Eq, EnumString)]
#[strum(serialize_all = "lowercase")]
pub enum TrailingComments {
    #[default]
    Before,
    After,
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Eq, EnumString)]
pub enum ListWrapping {
    #[default]
    #[strum(serialize = "one_per_line")]
    OnePerLine,
    #[strum(serialize = "fill")]
    Fill,
}

fn fix_long_line_with_comment(
    tables: &Tables,
    line_buffer: &ReflowSequenceType,
    elements: &ReflowSequenceType,
    current_indent: &str,
    line_length_limit: usize,
    last_indent_idx: Option<usize>,
    trailing_comments: TrailingComments,
) -> (ReflowSequenceType, Vec<LintFix>) {
    if line_buffer
        .last()
        .unwrap()
        .segments()
        .last()
        .unwrap()
        .raw()
        .contains("noqa")
    {
        return (elements.clone(), Vec::new());
    }

    if line_buffer
        .last()
        .unwrap()
        .segments()
        .last()
        .unwrap()
        .raw()
        .len()
        + current_indent.len()
        > line_length_limit
    {
        return (elements.clone(), Vec::new());
    }

    let comment_seg = line_buffer.last().unwrap().segments().last().unwrap();
    let first_seg = line_buffer.first().unwrap().segments().first().unwrap();
    let last_elem_idx = elements
        .iter()
        .position(|elem| elem == line_buffer.last().unwrap())
        .unwrap();

    // If the source of the comment contains a template tag, neither move is
    // safe. Moving it before the line rebuilds it from its rendered text, so
    // the tags are lost. The placeholders for the tags sit before the comment,
    // so a break before the comment splits its source.
    if !comment_seg
        .get_position_marker()
        .is_none_or(|position_marker| position_marker.is_literal())
    {
        return (elements.clone(), Vec::new());
    }

    if trailing_comments == TrailingComments::After {
        let mut elements = elements.clone();
        let anchor_point = line_buffer[line_buffer.len() - 2].as_point().unwrap();
        let (results, new_point) = anchor_point.indent_to(
            tables,
            current_indent,
            None,
            comment_seg.clone().into(),
            None,
            None,
        );
        elements.splice(
            last_elem_idx - 1..last_elem_idx,
            [new_point.into()].iter().cloned(),
        );
        return (elements, fixes_from_results(results.into_iter()).collect());
    }

    let mut fixes = chain(
        Some(LintFix::delete(comment_seg.clone())),
        line_buffer[line_buffer.len() - 2]
            .segments()
            .iter()
            .filter(|ws| ws.is_type(SyntaxKind::Whitespace))
            .map(|ws| LintFix::delete(ws.clone())),
    )
    .collect_vec();

    let new_point;
    let prev_elems: Vec<ReflowElement>;

    if let Some(idx) = last_indent_idx {
        // Always a newline, only whitespace if there's a non zero indent.
        let mut new_segments = vec![SegmentBuilder::newline(tables.next_id(), "\n")];
        if !current_indent.is_empty() {
            new_segments.push(SegmentBuilder::whitespace(tables.next_id(), current_indent));
        }
        new_point = ReflowPoint::new(new_segments);
        prev_elems = elements[..=idx].to_vec();

        // Use the last segment of the indent point as anchor for create_after.
        // This inserts the comment at the correct tree level (e.g. expression list)
        // rather than deep inside a function name node where LT01 would remove
        // the newline.
        let indent_point = elements[idx].as_point().unwrap();
        let indent_anchor = indent_point.segments().last().unwrap().clone();
        fixes.push(LintFix::create_after(
            indent_anchor,
            chain(
                Some(comment_seg.clone()),
                new_point.segments().iter().cloned(),
            )
            .collect_vec(),
            None,
        ));
    } else {
        new_point = ReflowPoint::new(vec![SegmentBuilder::newline(tables.next_id(), "\n")]);
        prev_elems = Vec::new();

        // No indent point: insert before the first segment on the line.
        fixes.push(LintFix::create_before(
            first_seg.clone(),
            chain(
                Some(comment_seg.clone()),
                new_point.segments().iter().cloned(),
            )
            .collect_vec(),
        ));
    }

    let elements: Vec<_> = prev_elems
        .into_iter()
        .chain(Some(line_buffer.last().unwrap().clone()))
        .chain(Some(new_point.into()))
        .chain(line_buffer.iter().take(line_buffer.len() - 2).cloned())
        .chain(elements.iter().skip(last_elem_idx + 1).cloned())
        .collect();

    (elements, fixes)
}

/// Is the point at this index a break before or after a comma?
fn is_comma_break(elements: &[ReflowElement], e_idx: usize) -> bool {
    elements[e_idx - 1]
        .class_types()
        .contains(SyntaxKind::Comma)
        || elements[e_idx + 1]
            .class_types()
            .contains(SyntaxKind::Comma)
}

/// Choose a subset of target breaks which fills each line.
///
/// Each break is only taken if the line would otherwise run past the
/// next break (or the end of the line) and go over the limit. Lengths
/// are measured the same way as in `lint_line_length`.
///
/// If no earlier break is taken, the last one is checked against the
/// whole line, which is already too long, so at least one break is
/// always taken.
///
/// This is a helper function within `lint_line_length`.
fn fill_breaks(
    elements: &[ReflowElement],
    target_breaks: Vec<usize>,
    line_start: usize,
    line_end: usize,
    first_indent: &str,
    next_indent: &str,
    line_length_limit: usize,
) -> Vec<usize> {
    let mut chosen: Vec<usize> = Vec::new();
    let mut start_idx = line_start;
    let mut indent_len = first_indent.len();
    let mut idx = 0;
    while idx < target_breaks.len() {
        // A comma with `line_position = alone` has a break on each side.
        // Take both or neither, so the comma is never left trailing.
        let mut group_len = 1;
        if idx + 1 < target_breaks.len() && target_breaks[idx + 1] == target_breaks[idx] + 2 {
            group_len = 2;
        }
        let group = &target_breaks[idx..idx + group_len];
        idx += group_len;
        let next_idx = if idx < target_breaks.len() {
            target_breaks[idx]
        } else {
            line_end
        };
        if indent_len + source_char_len(&elements[start_idx..next_idx]) > line_length_limit {
            chosen.extend_from_slice(group);
            start_idx = group[group.len() - 1] + 1;
            indent_len = next_indent.len();
        }
    }
    chosen
}

fn fix_long_line_with_fractional_targets(
    tables: &Tables,
    elements: &mut [ReflowElement],
    target_breaks: Vec<usize>,
    desired_indent: &str,
) -> Vec<LintResult> {
    let mut line_results = Vec::new();

    for e_idx in target_breaks {
        let e = elements[e_idx].as_point().unwrap();
        let (new_results, new_point) = e.indent_to(
            tables,
            desired_indent,
            elements[e_idx - 1].segments().last().cloned(),
            elements[e_idx + 1].segments()[0].clone().into(),
            None,
            None,
        );

        elements[e_idx] = new_point.into();
        line_results.extend(new_results);
    }

    line_results
}

fn fix_long_line_with_integer_targets(
    tables: &Tables,
    elements: &mut [ReflowElement],
    mut target_breaks: Vec<usize>,
    line_length_limit: usize,
    inner_indent: &str,
    outer_indent: &str,
) -> Vec<LintResult> {
    let mut line_results = Vec::new();

    let mut purge_before = 0;
    for &e_idx in &target_breaks {
        let Some(pos_marker) = elements[e_idx + 1].segments()[0].get_position_marker() else {
            break;
        };

        if pos_marker.working_line_pos > line_length_limit {
            break;
        }

        let e = elements[e_idx].as_point().unwrap();
        if e.indent_impulse().trough < 0 {
            continue;
        }

        purge_before = e_idx;
    }

    target_breaks.retain(|&e_idx| e_idx >= purge_before);

    for e_idx in target_breaks {
        let e = elements[e_idx].as_point().unwrap().clone();
        let indent_stats = e.indent_impulse();

        let new_indent = if indent_stats.impulse < 0 {
            if elements[e_idx + 1].class_types().intersects(
                const { &SyntaxSet::new(&[SyntaxKind::StatementTerminator, SyntaxKind::Comma]) },
            ) {
                break;
            }

            outer_indent
        } else {
            inner_indent
        };

        let (new_results, new_point) = e.indent_to(
            tables,
            new_indent,
            elements[e_idx - 1].segments().last().cloned(),
            elements[e_idx + 1].segments().first().cloned(),
            None,
            None,
        );

        elements[e_idx] = new_point.into();
        line_results.extend(new_results);

        if indent_stats.trough < 0 {
            break;
        }
    }

    line_results
}

fn is_templated_safe_break(elements: &[ReflowElement], e_idx: usize) -> bool {
    let before_literal = e_idx == 0
        || elements[e_idx - 1]
            .segments()
            .last()
            .and_then(|segment| segment.get_position_marker())
            .is_none_or(|position_marker| position_marker.is_literal());

    let after_literal = e_idx + 1 >= elements.len()
        || elements[e_idx + 1]
            .segments()
            .first()
            .and_then(|segment| segment.get_position_marker())
            .is_none_or(|position_marker| position_marker.is_literal());

    before_literal || after_literal
}

#[allow(clippy::too_many_arguments)]
pub fn lint_line_length(
    tables: &Tables,
    elements: &ReflowSequenceType,
    root_segment: &ErasedSegment,
    single_indent: &str,
    line_length_limit: usize,
    implicit_indents: ImplicitIndents,
    trailing_comments: TrailingComments,
    list_wrapping: ListWrapping,
) -> (ReflowSequenceType, Vec<LintResult>) {
    if line_length_limit == 0 {
        return (elements.clone(), Vec::new());
    }

    let mut elem_buffer = elements.clone();
    let mut line_buffer = Vec::new();
    let mut results = Vec::new();

    let mut last_indent_idx = None;
    for (i, elem) in enumerate(elements) {
        if elem
            .as_point()
            .filter(|point| {
                elem_buffer[i + 1]
                    .class_types()
                    .contains(SyntaxKind::EndOfFile)
                    || has_untemplated_newline(point)
            })
            .is_some()
        {
            // In either case we want to process this, so carry on.
        } else {
            line_buffer.push(elem.clone());
            continue;
        }

        if line_buffer.is_empty() {
            continue;
        }

        let current_indent = if let Some(last_indent_idx) = last_indent_idx {
            deduce_line_current_indent(&elem_buffer, Some(last_indent_idx))
        } else {
            "".into()
        };

        let char_len = source_char_len(&line_buffer);
        let line_len = current_indent.len() + char_len;

        let first_seg = line_buffer[0].segments()[0].clone();
        let line_no = first_seg.get_position_marker().unwrap().working_line_no;

        if line_len <= line_length_limit {
            log::info!("Line #{line_no}. Length {line_len} <= {line_length_limit}. OK.")
        } else {
            let line_elements = chain(line_buffer.clone(), Some(elem.clone())).collect_vec();
            let mut fixes: Vec<LintFix> = Vec::new();

            let mut combined_elements = line_elements.clone();
            combined_elements.push(elements[i + 1].clone());

            let spans = identify_rebreak_spans(&combined_elements, root_segment);
            let rebreak_priorities = rebreak_priorities(spans, combined_elements.len());

            let matched_indents =
                match_indents(line_elements, rebreak_priorities, i, implicit_indents);

            let desc = format!("Line is too long ({line_len} > {line_length_limit}).");

            if line_buffer.len() > 1
                && line_buffer
                    .last()
                    .unwrap()
                    .segments()
                    .last()
                    .unwrap()
                    .is_type(SyntaxKind::InlineComment)
            {
                (elem_buffer, fixes) = fix_long_line_with_comment(
                    tables,
                    &line_buffer,
                    elements,
                    &current_indent,
                    line_length_limit,
                    last_indent_idx,
                    trailing_comments,
                );
            } else if matched_indents.is_empty() {
                log::debug!("Handling as unfixable line.");
            } else {
                log::debug!("Handling as normal line.");
                let target_balance = matched_indents
                    .keys()
                    .map(|k| k.into_f64())
                    .fold(f64::INFINITY, f64::min);
                let mut desired_indent = current_indent.to_string();

                if target_balance >= 1.0 {
                    desired_indent += single_indent;
                }

                let mut target_breaks =
                    matched_indents[&FloatTypeWrapper::new(target_balance)].clone();

                if let Some(pos) = target_breaks.iter().position(|&x| x == i) {
                    target_breaks.remove(pos);
                }

                target_breaks.retain(|&e_idx| is_templated_safe_break(&elem_buffer, e_idx));

                let line_results = if target_breaks.is_empty() {
                    log::debug!("No safe templated break points found. Leaving line unmodified.");
                    Vec::new()
                } else if target_balance % 1.0 == 0.0 {
                    fix_long_line_with_integer_targets(
                        tables,
                        &mut elem_buffer,
                        target_breaks,
                        line_length_limit,
                        &desired_indent,
                        &current_indent,
                    )
                } else {
                    // All the commas of one list share a balance, so by
                    // default the list is split at every comma. With
                    // "fill", only split where the line would be too long.
                    if list_wrapping == ListWrapping::Fill
                        && target_breaks
                            .iter()
                            .all(|&e_idx| is_comma_break(&elem_buffer, e_idx))
                    {
                        target_breaks = fill_breaks(
                            &elem_buffer,
                            target_breaks,
                            i - line_buffer.len(),
                            i,
                            &current_indent,
                            &desired_indent,
                            line_length_limit,
                        );
                    }
                    fix_long_line_with_fractional_targets(
                        tables,
                        &mut elem_buffer,
                        target_breaks,
                        &desired_indent,
                    )
                };

                fixes = fixes_from_results(line_results.into_iter()).collect();
            }

            results.push(LintResult::new(first_seg.into(), fixes, desc.into(), None))
        }

        line_buffer.clear();
        last_indent_idx = Some(i);
    }

    (elem_buffer, results)
}

#[derive(Default, Hash, Clone, Copy, Eq, PartialEq, PartialOrd, Ord)]
struct FloatTypeWrapper(u64);

impl FloatTypeWrapper {
    fn new(value: f64) -> Self {
        Self(value.to_bits())
    }

    fn into_f64(self) -> f64 {
        f64::from_bits(self.0)
    }
}

impl std::fmt::Debug for FloatTypeWrapper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", f64::from_bits(self.0))
    }
}

impl std::fmt::Display for FloatTypeWrapper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", f64::from_bits(self.0))
    }
}

#[derive(Clone)]
pub(crate) struct Range {
    index: isize,
    start: isize,
    step: isize,
    length: isize,
}

impl Range {
    pub(crate) fn new(start: isize, stop: isize, step: isize) -> Self {
        Self {
            index: 0,
            start,
            step,
            length: if step.is_negative() && start > stop {
                (start - stop - 1) / (-step) + 1
            } else if start < stop {
                if step.is_positive() && step == 1 {
                    stop - start
                } else {
                    (stop - start - 1) / step + 1
                }
            } else {
                0
            },
        }
    }

    fn reversed(self) -> Self {
        let length = self.length;
        let stop = self.start - self.step;
        let start = stop + length * self.step;
        let step = -self.step;

        Self {
            index: 0,
            start,
            step,
            length,
        }
    }
}

impl Iterator for Range {
    type Item = isize;

    fn next(&mut self) -> Option<Self::Item> {
        let index = self.index;
        self.index += 1;
        if index < self.length {
            Some(self.start + index * self.step)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sqruff_lib::core::test_functions::parse_ansi_string;
    use sqruff_lib_core::dialects::syntax::SyntaxKind;
    use sqruff_lib_core::parser::segments::{BlockType, SegmentBuilder, TemplateInfo};

    use super::{
        ImplicitIndents, IndentLine, IndentPoint, align_suppressed_loop_balances,
        calculate_desired_starting_indent, crawl_indent_points,
    };
    use crate::utils::reflow::config::ReflowConfig;
    use crate::utils::reflow::depth_map::DepthInfo;
    use crate::utils::reflow::elements::{ReflowBlock, ReflowPoint};
    use crate::utils::reflow::sequence::ReflowSequence;

    #[test]
    fn test_align_suppressed_loop_balances_prefers_rendered_majority_and_larger_ties() {
        let mut lines = [1, 2, 2, 3, 0].map(|initial_indent_balance| IndentLine {
            initial_indent_balance,
            indent_points: Vec::new(),
        });

        align_suppressed_loop_balances(&mut lines, &[0, 1, 2, 3], &[4]);
        assert_eq!(lines[4].initial_indent_balance, 2);

        lines[4].initial_indent_balance = 0;
        align_suppressed_loop_balances(&mut lines, &[0, 3], &[4]);
        assert_eq!(lines[4].initial_indent_balance, 3);
    }

    #[test]
    fn test_reflow_point_get_indent() {
        let cases = [
            ("select 1", 1, None),
            ("select\n  1", 1, "  ".into()),
            ("select\n \n  \n   1", 1, "   ".into()),
        ];

        for (raw_sql_in, elem_idx, indent_out) in cases {
            let root = parse_ansi_string(raw_sql_in);
            let config = <_>::default();
            let seq = ReflowSequence::from_root(&root, &config);
            let elem = seq.elements()[elem_idx].as_point().unwrap();

            assert_eq!(indent_out, elem.get_indent().as_deref());
        }
    }

    #[test]
    fn test_desired_starting_indent_compensation() {
        assert_eq!(calculate_desired_starting_indent(1, "    ", 2), "  ");
        assert_eq!(calculate_desired_starting_indent(1, "  ", 4), "  ");
        assert_eq!(calculate_desired_starting_indent(1, "    ", 0), "    ");
        assert_eq!(calculate_desired_starting_indent(0, "    ", 2), "");
    }

    #[test]
    fn test_crawl_indent_points_delays_empty_source_template_placeholder() {
        let config = ReflowConfig::default();
        let depth_info = DepthInfo {
            stack_depth: 0,
            stack_hashes: Vec::new(),
            stack_segments: Vec::new(),
            stack_hash_set: Default::default(),
            stack_class_types: Vec::new(),
            stack_positions: Default::default(),
        };
        let block = |segment| ReflowBlock::from_config(segment, &config, depth_info.clone()).into();

        let invisible_marker = SegmentBuilder::token(3, "", SyntaxKind::Placeholder)
            .with_template_info(TemplateInfo {
                block_type: BlockType::Templated,
                block_uuid: None,
                source_str: "".into(),
                is_template: false,
            })
            .finish();

        let elements = vec![
            ReflowPoint::new(Vec::new()).into(),
            block(SegmentBuilder::keyword(1, "SELECT")),
            ReflowPoint::new(vec![
                SegmentBuilder::token(2, "", SyntaxKind::Indent).finish(),
            ])
            .into(),
            block(invisible_marker),
            ReflowPoint::new(Vec::new()).into(),
            block(SegmentBuilder::keyword(4, "1")),
            ReflowPoint::new(Vec::new()).into(),
            block(SegmentBuilder::token(5, "", SyntaxKind::EndOfFile).finish()),
        ];

        let points = crawl_indent_points(&elements, ImplicitIndents::Forbid);
        let point_impulses = points
            .iter()
            .map(|point| (point.idx, point.indent_impulse))
            .collect::<Vec<_>>();

        assert_eq!(point_impulses, vec![(0, 0), (2, 0), (4, 1), (6, 0)]);
    }

    #[test]
    fn test_reflow_desired_indent_units() {
        let cases: [(IndentLine, &[usize], isize); 7] = [
            // Trivial case of a first line.
            (
                IndentLine {
                    initial_indent_balance: 0,
                    indent_points: vec![IndentPoint {
                        idx: 0,
                        indent_impulse: 0,
                        indent_trough: 0,
                        initial_indent_balance: 0,
                        last_line_break_idx: None,
                        is_line_break: false,
                        untaken_indents: Vec::new(),
                    }],
                },
                &[],
                0,
            ),
            // Simple cases of a normal lines.
            (
                IndentLine {
                    initial_indent_balance: 3,
                    indent_points: vec![IndentPoint {
                        idx: 6,
                        indent_impulse: 0,
                        indent_trough: 0,
                        initial_indent_balance: 3,
                        last_line_break_idx: 1.into(),
                        is_line_break: true,
                        untaken_indents: Vec::new(),
                    }],
                },
                &[],
                3,
            ),
            (
                IndentLine {
                    initial_indent_balance: 3,
                    indent_points: vec![IndentPoint {
                        idx: 6,
                        indent_impulse: 0,
                        indent_trough: 0,
                        initial_indent_balance: 3,
                        last_line_break_idx: Some(1),
                        is_line_break: true,
                        untaken_indents: vec![1],
                    }],
                },
                &[],
                2,
            ),
            (
                IndentLine {
                    initial_indent_balance: 3,
                    indent_points: vec![IndentPoint {
                        idx: 6,
                        indent_impulse: 0,
                        indent_trough: 0,
                        initial_indent_balance: 3,
                        last_line_break_idx: Some(1),
                        is_line_break: true,
                        untaken_indents: vec![1, 2],
                    }],
                },
                &[],
                1,
            ),
            (
                IndentLine {
                    initial_indent_balance: 3,
                    indent_points: vec![IndentPoint {
                        idx: 6,
                        indent_impulse: 0,
                        indent_trough: 0,
                        initial_indent_balance: 3,
                        last_line_break_idx: Some(1),
                        is_line_break: true,
                        untaken_indents: vec![2],
                    }],
                },
                &[2], // Forced indent takes us back up.
                3,
            ),
            (
                IndentLine {
                    initial_indent_balance: 3,
                    indent_points: vec![IndentPoint {
                        idx: 6,
                        indent_impulse: 0,
                        indent_trough: 0,
                        initial_indent_balance: 3,
                        last_line_break_idx: Some(1),
                        is_line_break: true,
                        untaken_indents: vec![3],
                    }],
                },
                &[],
                2,
            ),
            (
                IndentLine {
                    initial_indent_balance: 3,
                    indent_points: vec![IndentPoint {
                        idx: 6,
                        indent_impulse: 0,
                        indent_trough: -1,
                        initial_indent_balance: 3,
                        last_line_break_idx: Some(1),
                        is_line_break: true,
                        untaken_indents: vec![3],
                    }],
                },
                &[],
                3,
            ),
        ];

        for (indent_line, forced_indents, expected_units) in cases {
            assert_eq!(
                indent_line.desired_indent_units(forced_indents),
                expected_units
            );
        }
    }

    #[test]
    fn test_reindent_cte_with_aliased_join_no_panic() {
        // Regression test for https://github.com/quarylabs/sqruff/issues/2289
        // A CTE with select on the same line as `as (`, an aliased join, and
        // the ON condition on a new line caused a capacity overflow panic in
        // lint_line_untaken_positive_indents due to a negative repeat count.
        use crate::core::linter::core::Linter;

        let sql = "with a as (select 1\nfrom t join u v on\n1=1\n)\nselect * from a\n";
        let linter = Linter::new(<_>::default(), None, None, false).unwrap();
        let result = linter.lint_string(sql, None, false).unwrap();
        // The panic is caught by catch_unwind and surfaced as an
        // "Unexpected exception" violation. Assert none are present.
        for v in result.violations() {
            assert!(
                !v.desc().contains("Unexpected exception"),
                "Rule evaluation panicked: {}",
                v.desc()
            );
        }
    }

    #[test]
    fn test_skip_indentation_in_with_comma_whitespace() {
        use crate::core::config::FluffConfig;
        use crate::core::linter::core::Linter;

        let sql = "SELECT\n1\n";
        let mut default_linter = Linter::new(
            FluffConfig::from_source("[sqruff]\nrules = LT02\n", None),
            None,
            None,
            true,
        )
        .unwrap();
        assert!(
            !default_linter
                .lint_string_wrapped(sql, false)
                .unwrap()
                .violations()
                .is_empty()
        );

        let config = FluffConfig::from_source(
            "[sqruff]\nrules = LT02\n\
             [sqruff:indentation]\nskip_indentation_in = script_content, statement\n",
            None,
        );
        let mut configured_linter = Linter::new(config, None, None, true).unwrap();

        assert!(
            configured_linter
                .lint_string_wrapped(sql, false)
                .unwrap()
                .violations()
                .is_empty()
        );
    }

    #[test]
    fn test_rf01_lt09_segment_copy_isolation() {
        use crate::core::config::FluffConfig;
        use crate::core::linter::core::Linter;

        let config = FluffConfig::from_source(
            r#"
[sqruff]
dialect = mysql
rules = RF01,LT09
"#,
            None,
        );
        let mut linter = Linter::new(config, None, None, true).unwrap();
        let linted = linter
            .lint_string_wrapped("SELECT\n    DISTINCT `FIELD`\nFROM `TABLE`;\n", false)
            .unwrap();

        assert!(
            linted
                .violations()
                .iter()
                .all(|violation| !violation.desc().contains("Unexpected exception"))
        );
        assert_eq!(linted.violations().len(), 1);
        assert_eq!(linted.violations()[0].rule_code(), "LT09");
    }
}
