use std::iter::zip;

use hashbrown::{HashMap, HashSet};
use itertools::{Itertools, enumerate};
use sqruff_lib_core::dialects::syntax::{SyntaxKind, SyntaxSet};
use sqruff_lib_core::lint_fix::LintFix;
use sqruff_lib_core::parser::segments::ErasedSegment;

use crate::core::config::Value;
use crate::core::rules::context::RuleContext;
use crate::core::rules::crawlers::{Crawler, SegmentSeekerCrawler};
use crate::core::rules::{Erased as _, ErasedRule, LintResult, Rule, RuleGroups};

#[derive(Clone, Debug)]
pub struct RuleST06;

impl Rule for RuleST06 {
    fn load_from_config(&self, _config: &HashMap<String, Value>) -> Result<ErasedRule, String> {
        Ok(RuleST06.erased())
    }

    fn name(&self) -> &'static str {
        "structure.column_order"
    }

    fn description(&self) -> &'static str {
        "Select wildcards then simple targets before calculations and aggregates."
    }

    fn long_description(&self) -> &'static str {
        r"
**Anti-pattern**

```sql
select
    a,
    *,
    row_number() over (partition by id order by date) as y,
    b
from x
```

**Best practice**

Order `select` targets in ascending complexity

```sql
select
    *,
    a,
    b,
    row_number() over (partition by id order by date) as y
from x
```"
    }

    fn groups(&self) -> &'static [RuleGroups] {
        &[RuleGroups::All, RuleGroups::Structure]
    }

    fn eval(&self, context: &RuleContext) -> Vec<LintResult> {
        let mut violation_exists = false;

        static SELECT_ELEMENT_ORDER_PREFERENCE: &[&[Validate]] = &[
            &[Validate::Types(
                const { SyntaxSet::new(&[SyntaxKind::WildcardExpression]) },
            )],
            &[
                Validate::Types(
                    const { SyntaxSet::new(&[SyntaxKind::ObjectReference, SyntaxKind::ColumnReference]) },
                ),
                Validate::Types(
                    const {
                        SyntaxSet::new(&[
                            SyntaxKind::Literal,
                            SyntaxKind::NumericLiteral,
                            SyntaxKind::QuotedLiteral,
                            SyntaxKind::BooleanLiteral,
                            SyntaxKind::NullLiteral,
                        ])
                    },
                ),
                Validate::Types(const { SyntaxSet::new(&[SyntaxKind::CastExpression]) }),
                Validate::Function,
                Validate::Expression {
                    child_typ: SyntaxKind::CastExpression,
                },
            ],
        ];

        // Inserts, merges, CREATE TABLE statements, and set expressions are
        // order-sensitive regardless of how deeply the SELECT is nested.
        if context.parent_stack.iter().rev().any(|segment| {
            matches!(
                segment.get_type(),
                SyntaxKind::InsertStatement
                    | SyntaxKind::SetExpression
                    | SyntaxKind::CreateTableStatement
                    | SyntaxKind::CreateTableAsStatement
                    | SyntaxKind::MergeStatement
            )
        }) {
            return Vec::new();
        }

        if select_has_positional_consumer(context) {
            return Vec::new();
        }

        // A CTE is order-sensitive when it is referenced by SELECT * in a set
        // expression, because reordering its columns changes union semantics.
        for (cte_index, cte) in context.parent_stack.iter().enumerate().rev() {
            if !cte.is_type(SyntaxKind::CommonTableExpression) {
                continue;
            }

            let cte_identifier = cte
                .child(
                    const {
                        &SyntaxSet::new(&[
                            SyntaxKind::Identifier,
                            SyntaxKind::NakedIdentifier,
                            SyntaxKind::QuotedIdentifier,
                        ])
                    },
                )
                .expect("common table expression should have an identifier");
            let Some(with_compound_statement) = cte_index
                .checked_sub(1)
                .and_then(|parent_index| context.parent_stack.get(parent_index))
            else {
                break;
            };

            for table_reference in with_compound_statement.recursive_crawl(
                const { &SyntaxSet::new(&[SyntaxKind::TableReference]) },
                true,
                &SyntaxSet::EMPTY,
                false,
            ) {
                if !table_reference
                    .raw()
                    .eq_ignore_ascii_case(cte_identifier.raw())
                {
                    continue;
                }

                let path = with_compound_statement.path_to(&table_reference);
                let used_in_set_expression = path
                    .iter()
                    .any(|step| step.segment.is_type(SyntaxKind::SetExpression));
                let selected_with_wildcard = path.iter().any(|step| {
                    matches!(
                        step.segment.get_type(),
                        SyntaxKind::SelectStatement | SyntaxKind::UnorderedSelectStatementSegment
                    ) && step
                        .segment
                        .descendant_type_set()
                        .contains(SyntaxKind::WildcardExpression)
                });

                if used_in_set_expression && selected_with_wildcard {
                    return Vec::new();
                }
            }
        }

        // Reordering the SELECT targets would corrupt the positional mapping
        // declared by an explicit CREATE VIEW column list.
        if is_view_with_explicit_columns(context) {
            return Vec::new();
        }

        let select_clause_segment = context.segment.clone();
        let select_target_elements: Vec<_> = select_clause_segment
            .children(const { &SyntaxSet::new(&[SyntaxKind::SelectClauseElement]) })
            .collect();

        if select_target_elements.is_empty() {
            return Vec::new();
        }

        let mut seen_band_elements: Vec<Vec<ErasedSegment>> = SELECT_ELEMENT_ORDER_PREFERENCE
            .iter()
            .map(|_| Vec::new())
            .collect();
        seen_band_elements.push(Vec::new());

        for &segment in &select_target_elements {
            let mut current_element_band: Option<usize> = None;

            for (i, band) in enumerate(SELECT_ELEMENT_ORDER_PREFERENCE) {
                for e in *band {
                    match e {
                        Validate::Types(types) => {
                            if let Some(child) = segment.child(types)
                                && (!child.is_type(SyntaxKind::CastExpression)
                                    || is_simple_cast_expression(&child))
                            {
                                validate(
                                    i,
                                    segment.clone(),
                                    &mut current_element_band,
                                    &mut violation_exists,
                                    &mut seen_band_elements,
                                );
                            }
                        }
                        Validate::Function => {
                            (|| {
                                let function = segment
                                    .child(const { &SyntaxSet::new(&[SyntaxKind::Function]) })?;
                                if is_simple_function(&function) {
                                    validate(
                                        i,
                                        segment.clone(),
                                        &mut current_element_band,
                                        &mut violation_exists,
                                        &mut seen_band_elements,
                                    );
                                }

                                Some(())
                            })();
                        }
                        Validate::Expression { child_typ } => {
                            (|| {
                                let expression = segment
                                    .child(const { &SyntaxSet::new(&[SyntaxKind::Expression]) })?;
                                if is_simple_expression(&expression, *child_typ) {
                                    validate(
                                        i,
                                        segment.clone(),
                                        &mut current_element_band,
                                        &mut violation_exists,
                                        &mut seen_band_elements,
                                    );
                                }

                                Some(())
                            })();
                        }
                    }
                }
            }

            if current_element_band.is_none() {
                seen_band_elements.last_mut().unwrap().push(segment.clone());
            }
        }

        if violation_exists {
            if context
                .parent_stack
                .last()
                .is_some_and(implicit_column_references)
            {
                return vec![LintResult::new(
                    select_clause_segment.into(),
                    Vec::new(),
                    None,
                    None,
                )];
            }

            let ordered_select_target_elements =
                seen_band_elements.into_iter().flatten().collect_vec();

            let moved_targets = select_target_elements
                .iter()
                .zip(&ordered_select_target_elements)
                .filter_map(|(original, replacement)| {
                    (!original.is(replacement)).then_some(original.addr())
                })
                .collect::<HashSet<_>>();
            if has_comments_on_moved_targets(context, &moved_targets) {
                return vec![LintResult::new(
                    select_clause_segment.into(),
                    Vec::new(),
                    None,
                    None,
                )];
            }

            let fixes = zip(select_target_elements, ordered_select_target_elements)
                .filter_map(
                    |(initial_select_target_element, replace_select_target_element)| {
                        (initial_select_target_element != &replace_select_target_element).then(
                            || {
                                LintFix::replace(
                                    initial_select_target_element.clone(),
                                    vec![replace_select_target_element],
                                    None,
                                )
                            },
                        )
                    },
                )
                .collect_vec();

            return vec![LintResult::new(
                select_clause_segment.into(),
                fixes,
                None,
                None,
            )];
        }

        Vec::new()
    }

    fn is_fix_compatible(&self) -> bool {
        true
    }

    fn crawl_behaviour(&self) -> Crawler {
        SegmentSeekerCrawler::new(const { SyntaxSet::new(&[SyntaxKind::SelectClause]) }).into()
    }
}

/// Sibling comments stay in place when targets are replaced; nested comments
/// travel with their target and do not prevent reordering.
fn has_comments_on_moved_targets(context: &RuleContext, moved_targets: &HashSet<usize>) -> bool {
    let is_moved = |target: Option<&ErasedSegment>| {
        target.is_some_and(|target| moved_targets.contains(&target.addr()))
    };
    let segments = context.segment.segments();
    let mut previous_target: Option<&ErasedSegment> = None;
    for (index, segment) in segments.iter().enumerate() {
        if segment.is_type(SyntaxKind::SelectClauseElement) {
            previous_target = Some(segment);
        } else if segment.is_comment() {
            let next_target = segments[index + 1..]
                .iter()
                .find(|target| target.is_type(SyntaxKind::SelectClauseElement));
            let comment_position = segment.get_position_marker().unwrap();
            if let Some(previous) = previous_target {
                let previous_end_line = previous
                    .get_position_marker()
                    .unwrap()
                    .working_loc_after(previous.raw())
                    .0;
                if previous_end_line == comment_position.working_line_no {
                    if is_moved(previous_target) {
                        return true;
                    }
                    // Inline comments belong to the preceding target. A block
                    // comment can also describe the next target on that line.
                    if segment.is_type(SyntaxKind::InlineComment) || next_target.is_none() {
                        continue;
                    }
                    if comment_position.working_loc_after(segment.raw()).0
                        < next_target
                            .unwrap()
                            .get_position_marker()
                            .unwrap()
                            .working_line_no
                    {
                        continue;
                    }
                }
            }
            if is_moved(previous_target) || is_moved(next_target) {
                return true;
            }
        }
    }
    if !is_moved(previous_target) {
        return false;
    }

    // The final target's trailing comment can sit outside the select clause,
    // including beside a CTE's closing bracket. Stop at the first code/newline
    // so an enclosing expression's comment cannot block a nested SELECT.
    let mut child = &context.segment;
    for parent in context.parent_stack.iter().rev() {
        if let Some(index) = parent
            .segments()
            .iter()
            .position(|segment| segment.is(child))
        {
            for segment in &parent.segments()[index + 1..] {
                if segment.is_type(SyntaxKind::Newline) || segment.is_code() {
                    return false;
                }
                if segment.is_comment() {
                    return true;
                }
            }
        }
        child = parent;
    }
    false
}

fn is_simple_function(segment: &ErasedSegment) -> bool {
    segment
        .child(const { &SyntaxSet::new(&[SyntaxKind::FunctionName]) })
        .is_some_and(|function_name| function_name.raw().eq_ignore_ascii_case("CAST"))
}

fn is_simple_cast_expression(segment: &ErasedSegment) -> bool {
    segment.is_type(SyntaxKind::CastExpression)
        && segment
            .segments()
            .first()
            .is_some_and(is_simple_expression_segment)
}

fn is_simple_expression_segment(segment: &ErasedSegment) -> bool {
    match segment.get_type() {
        SyntaxKind::ColumnReference
        | SyntaxKind::ObjectReference
        | SyntaxKind::Literal
        | SyntaxKind::NumericLiteral
        | SyntaxKind::QuotedLiteral
        | SyntaxKind::BooleanLiteral
        | SyntaxKind::NullLiteral => true,
        SyntaxKind::Function => is_simple_function(segment),
        SyntaxKind::CastExpression => is_simple_cast_expression(segment),
        _ => false,
    }
}

fn is_simple_expression(segment: &ErasedSegment, child_type: SyntaxKind) -> bool {
    segment.is_type(SyntaxKind::Expression)
        && segment.child(&SyntaxSet::new(&[child_type])).is_some()
        && matches!(segment.segments().len(), 1 | 2)
        && segment
            .segments()
            .first()
            .is_some_and(is_simple_expression_segment)
}

/// Explicit column aliases and row predicates interpret a subquery's outputs
/// by position, not by their original names.
fn select_has_positional_consumer(context: &RuleContext) -> bool {
    let mut parents = context.parent_stack.iter().rev().skip(1).peekable();
    // WITH changes the source of the rows, not the order of its output columns.
    parents.next_if(|parent| parent.is_type(SyntaxKind::WithCompoundStatement));
    let Some(mut bracketed) = parents.next_if(|parent| parent.is_type(SyntaxKind::Bracketed))
    else {
        return false;
    };
    while let Some(parent) = parents.next_if(|parent| parent.is_type(SyntaxKind::Bracketed)) {
        bracketed = parent;
    }
    let Some(consumer) = parents.next() else {
        return false;
    };
    match consumer.get_type() {
        SyntaxKind::CommonTableExpression => consumer
            .child(const { &SyntaxSet::new(&[SyntaxKind::CTEColumnList]) })
            .is_some(),
        SyntaxKind::TableExpression => parents
            .next()
            .filter(|parent| parent.is_type(SyntaxKind::FromExpressionElement))
            .and_then(|parent| {
                parent.child(const { &SyntaxSet::new(&[SyntaxKind::AliasExpression]) })
            })
            .is_some_and(|alias| {
                alias
                    .descendant_type_set()
                    .contains(SyntaxKind::IdentifierList)
            }),
        SyntaxKind::Expression => {
            let siblings = consumer.segments();
            let Some(index) = siblings.iter().position(|segment| segment.is(bracketed)) else {
                return false;
            };
            let mut before = siblings[..index]
                .iter()
                .rev()
                .filter(|segment| segment.is_code());
            let previous = before.next();
            if previous.is_some_and(|segment| {
                segment.is_type(SyntaxKind::Keyword) && segment.raw().eq_ignore_ascii_case("EXISTS")
            }) {
                return false;
            }
            let left_comparison = previous.is_some_and(|segment| {
                segment.is_type(SyntaxKind::ComparisonOperator)
                    || (segment.is_type(SyntaxKind::Keyword)
                        && segment.raw().eq_ignore_ascii_case("IN"))
                    || (segment.is_type(SyntaxKind::Keyword)
                        && ["ANY", "ALL", "SOME"]
                            .iter()
                            .any(|keyword| segment.raw().eq_ignore_ascii_case(keyword))
                        && before
                            .next()
                            .is_some_and(|op| op.is_type(SyntaxKind::ComparisonOperator)))
            });
            left_comparison
                || siblings[index + 1..]
                    .iter()
                    .find(|segment| segment.is_code())
                    .is_some_and(|op| op.is_type(SyntaxKind::ComparisonOperator))
        }
        _ => false,
    }
}

fn is_view_with_explicit_columns(context: &RuleContext) -> bool {
    for parent in &context.parent_stack {
        if !parent.is_type(SyntaxKind::CreateViewStatement) {
            continue;
        }

        if parent.segments().iter().any(|child| {
            if !child.is_type(SyntaxKind::Bracketed) {
                return false;
            }

            let descendant_types = child.descendant_type_set();
            descendant_types.contains(SyntaxKind::ColumnReference)
                || descendant_types.contains(SyntaxKind::IndexColumnDefinition)
                || descendant_types.contains(SyntaxKind::ColumnDefinition)
                || child.segments().iter().any(|segment| {
                    segment.is_type(SyntaxKind::NakedIdentifier)
                        || segment.is_type(SyntaxKind::QuotedIdentifier)
                })
        }) {
            return true;
        }
    }

    false
}

enum Validate {
    Types(SyntaxSet),
    Function,
    Expression { child_typ: SyntaxKind },
}

fn validate(
    i: usize,
    segment: ErasedSegment,
    current_element_band: &mut Option<usize>,
    violation_exists: &mut bool,
    seen_band_elements: &mut [Vec<ErasedSegment>],
) {
    if seen_band_elements[i + 1..] != vec![Vec::new(); seen_band_elements[i + 1..].len()] {
        *violation_exists = true;
    }

    *current_element_band = Some(1);
    seen_band_elements[i].push(segment);
}

fn implicit_column_references(segment: &ErasedSegment) -> bool {
    if !matches!(
        segment.get_type(),
        SyntaxKind::WithingroupClause | SyntaxKind::WindowSpecification
    ) {
        if matches!(
            segment.get_type(),
            SyntaxKind::GroupbyClause | SyntaxKind::OrderbyClause
        ) {
            for seg in segment.segments() {
                if seg.is_type(SyntaxKind::NumericLiteral) {
                    return true;
                }
            }
        } else {
            for seg in segment.segments() {
                if implicit_column_references(seg) {
                    return true;
                }
            }
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use sqruff_lib_core::parser::segments::Tables;

    use super::*;
    use crate::core::config::FluffConfig;
    use crate::core::linter::core::Linter;

    #[test]
    fn simple_expression_helpers_reject_non_simple_segments() {
        let config = FluffConfig::from_source("[sqruff]\ndialect = ansi\n", None);
        let linter = Linter::new(config, None, None, false).unwrap();
        let tables = Tables::default();
        let parsed = linter
            .parse_string(&tables, "SELECT a + 1 AS sum FROM foo", None)
            .unwrap();
        assert!(parsed.violations.is_empty());
        let expression = parsed
            .tree
            .unwrap()
            .recursive_crawl(
                &SyntaxSet::single(SyntaxKind::Expression),
                true,
                &SyntaxSet::EMPTY,
                true,
            )
            .into_iter()
            .next()
            .unwrap();

        assert!(!is_simple_cast_expression(&expression));
        assert!(!is_simple_expression_segment(&expression));
    }

    #[test]
    fn shorthand_casts_only_remain_simple_for_simple_operands() {
        let config = FluffConfig::from_source("[sqruff]\ndialect = postgres\n", None);
        let linter = Linter::new(config, None, None, false).unwrap();
        let tables = Tables::default();
        let parsed = linter
            .parse_string(
                &tables,
                "SELECT 2::INT, a::DATE, MIN(c)::DATE FROM foo",
                None,
            )
            .unwrap();
        assert!(parsed.violations.is_empty());
        let cast_expressions = parsed.tree.unwrap().recursive_crawl(
            &SyntaxSet::single(SyntaxKind::CastExpression),
            true,
            &SyntaxSet::EMPTY,
            true,
        );

        assert_eq!(cast_expressions.len(), 3);
        assert!(is_simple_cast_expression(&cast_expressions[0]));
        assert!(is_simple_cast_expression(&cast_expressions[1]));
        assert!(!is_simple_cast_expression(&cast_expressions[2]));
    }
}
