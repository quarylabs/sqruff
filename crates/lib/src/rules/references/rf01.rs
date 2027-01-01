use std::cell::RefCell;

use hashbrown::{HashMap, HashSet};
use itertools::Itertools;
use smol_str::SmolStr;
use sqruff_lib_core::dialects::Dialect;
use sqruff_lib_core::dialects::common::AliasInfo;
use sqruff_lib_core::dialects::init::DialectKind;
use sqruff_lib_core::dialects::syntax::{SyntaxKind, SyntaxSet};
use sqruff_lib_core::parser::segments::object_reference::{
    ObjectReferenceLevel, ObjectReferencePart, ObjectReferenceSegment,
};
use sqruff_lib_core::utils::analysis::query::{Query, QueryInner, Selectable};

use crate::core::config::Value;
use crate::core::rules::context::RuleContext;
use crate::core::rules::crawlers::{Crawler, SegmentSeekerCrawler};
use crate::core::rules::reference::object_ref_matches_table;
use crate::core::rules::{Erased, ErasedRule, LintResult, Rule, RuleGroups};

#[derive(Debug, Default, Clone)]
struct RF01QueryData {
    aliases: Vec<AliasInfo>,
    standalone_aliases: Vec<SmolStr>,
}

type QueryKey<'a> = *const RefCell<QueryInner<'a>>;
type RF01State<'a> = HashMap<QueryKey<'a>, RF01QueryData>;

#[derive(Debug, Clone, Default)]
pub struct RuleRF01 {
    force_enable: bool,
}

impl RuleRF01 {
    fn supports_struct_access(dialect: DialectKind) -> bool {
        matches!(
            dialect,
            DialectKind::Athena
                | DialectKind::Databricks
                | DialectKind::Duckdb
                | DialectKind::Hive
                | DialectKind::Impala
                | DialectKind::Redshift
                | DialectKind::Trino
        )
    }

    fn get_implicit_targets(context: &RuleContext) -> Vec<Vec<SmolStr>> {
        if context.dialect.name == DialectKind::Postgres {
            for segment in context.parent_stack.iter().rev() {
                if segment.is_type(SyntaxKind::CreatePolicyStatement)
                    || segment.is_type(SyntaxKind::AlterPolicyStatement)
                {
                    let references = segment.recursive_crawl(
                        &SyntaxSet::single(SyntaxKind::TableReference),
                        true,
                        &SyntaxSet::EMPTY,
                        true,
                    );
                    if let Some(reference) = references.first() {
                        return vec![
                            reference
                                .reference()
                                .iter_raw_references()
                                .into_iter()
                                .map(|part| part.part.into())
                                .collect(),
                        ];
                    }
                }
            }
        }

        if context.dialect.name != DialectKind::Sqlite {
            return Vec::new();
        }

        let Some(create_trigger) = context
            .parent_stack
            .iter()
            .rev()
            .find(|segment| segment.is_type(SyntaxKind::CreateTriggerStatement))
        else {
            return Vec::new();
        };

        for segment in create_trigger.segments() {
            if segment.is_keyword("INSERT") {
                return vec![vec!["new".into()]];
            } else if segment.is_keyword("UPDATE") {
                return vec![vec!["new".into()], vec!["old".into()]];
            } else if segment.is_keyword("DELETE") {
                return vec![vec!["old".into()]];
            }
        }

        Vec::new()
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_reference<'a>(
        &self,
        r: &ObjectReferenceSegment,
        tbl_refs: Vec<(ObjectReferencePart, Vec<SmolStr>)>,
        dml_target_table: &[SmolStr],
        query: Query<'a>,
        payloads: &RF01State<'a>,
        implicit_targets: &[Vec<SmolStr>],
        is_parent_lookup: bool,
    ) -> Option<LintResult> {
        let possible_references: Vec<_> = tbl_refs
            .clone()
            .into_iter()
            .map(|tbl_ref| tbl_ref.1)
            .collect();

        let mut targets = vec![];

        if let Some(payload) = payloads.get(&query.id()) {
            for alias in &payload.aliases {
                if alias.aliased {
                    targets.push(vec![alias.ref_str.clone()]);
                }

                if let Some(object_reference) = &alias.object_reference {
                    let references = object_reference
                        .reference()
                        .iter_raw_references()
                        .into_iter()
                        .map(|it| it.part.into())
                        .collect_vec();

                    targets.push(references);
                }
            }

            for standalone_alias in &payload.standalone_aliases {
                targets.push(vec![standalone_alias.clone()]);
            }
        }

        let distinct_targets: HashSet<Vec<String>> = targets
            .iter()
            .map(|target| target.iter().map(|part| part.to_uppercase()).collect())
            .collect();
        let dialect = RefCell::borrow(&query.inner).dialect.name;

        if !self.force_enable && matches!(dialect, DialectKind::Bigquery | DialectKind::Sparksql) {
            return None;
        }

        let allow_struct_access = !self.force_enable && Self::supports_struct_access(dialect);
        // The single-source exemption belongs to this SELECT, never an
        // ancestor visited while resolving a correlated reference. One
        // aliased table contributes both its name and alias to targets.
        if allow_struct_access
            && !is_parent_lookup
            && (distinct_targets.len() == 1
                || payloads.get(&query.id()).is_some_and(|payload| {
                    payload.aliases.len() == 1 && payload.standalone_aliases.is_empty()
                }))
        {
            return None;
        }

        targets.extend(implicit_targets.iter().cloned());

        if allow_struct_access {
            // Struct access starts with a visible table/alias, then a column and
            // its fields. Match only the prefix, never an alias in a field suffix.
            // Every dialect with struct access ignores case in names by default.
            let reference = r.iter_raw_references();
            for end in 1..reference.len().saturating_sub(1) {
                if targets.iter().any(|target| {
                    target.len() >= end
                        && reference[..end]
                            .iter()
                            .zip(&target[target.len() - end..])
                            .all(|(part, name)| part.part.eq_ignore_ascii_case(name))
                }) {
                    return None;
                }
            }
        }

        if !object_ref_matches_table(&possible_references, &targets) {
            if let Some(parent) = query.parent() {
                return self.resolve_reference(
                    r,
                    tbl_refs.clone(),
                    dml_target_table,
                    parent,
                    payloads,
                    implicit_targets,
                    true,
                );
            } else if dml_target_table.is_empty()
                || !object_ref_matches_table(&possible_references, &[dml_target_table.to_vec()])
            {
                return LintResult::new(
                    tbl_refs[0].0.segments[0].clone().into(),
                    Vec::new(),
                    format!(
                        "Reference '{}' refers to table/view not found in the FROM clause or \
                         found in ancestor statement.",
                        r.0.raw()
                    )
                    .into(),
                    None,
                )
                .into();
            }
        }
        None
    }

    fn get_table_refs(
        &self,
        r: &ObjectReferenceSegment,
        dialect: &Dialect,
    ) -> Vec<(ObjectReferencePart, Vec<SmolStr>)> {
        let mut tbl_refs = Vec::new();

        for values in r.extract_possible_multipart_references(&[
            ObjectReferenceLevel::Schema,
            ObjectReferenceLevel::Table,
        ]) {
            tbl_refs.push((
                values[1].clone(),
                vec![values[0].part.clone().into(), values[1].part.clone().into()],
            ));
        }

        if tbl_refs.is_empty() || dialect.name == DialectKind::Bigquery {
            tbl_refs.extend(
                r.extract_possible_references(ObjectReferenceLevel::Table, dialect.name)
                    .into_iter()
                    .map(|it| (it.clone(), vec![it.part.into()])),
            );
        }

        tbl_refs
    }

    fn analyze_table_references<'a>(
        &self,
        query: Query<'a>,
        dml_target_table: &[SmolStr],
        payloads: &mut RF01State<'a>,
        implicit_targets: &[Vec<SmolStr>],
        violations: &mut Vec<LintResult>,
    ) {
        let mut all_branches = RF01QueryData::default();
        let selectables = std::mem::take(&mut RefCell::borrow_mut(&query.inner).selectables);

        for selectable in &selectables {
            if let Some(select_info) = selectable.select_info() {
                let table_aliases = select_info.table_aliases;
                let standalone_aliases = select_info.standalone_aliases;
                let reference_buffer = select_info.reference_buffer;

                all_branches.aliases.extend_from_slice(&table_aliases);
                all_branches
                    .standalone_aliases
                    .extend_from_slice(&standalone_aliases);

                // A SELECT in a set operation can't see its siblings' tables.
                payloads.insert(
                    query.id(),
                    RF01QueryData {
                        aliases: table_aliases,
                        standalone_aliases,
                    },
                );

                for r in reference_buffer {
                    if !self.should_ignore_reference(&r, selectable) {
                        let violation = self.resolve_reference(
                            &r,
                            self.get_table_refs(&r, RefCell::borrow(&query.inner).dialect),
                            dml_target_table,
                            query.clone(),
                            payloads,
                            implicit_targets,
                            false,
                        );
                        violations.extend(violation);
                    }
                }
            }
        }

        // Subqueries aren't tied to one SELECT, so they look up all of them.
        payloads.insert(query.id(), all_branches);
        RefCell::borrow_mut(&query.inner).selectables = selectables;

        for child in query.children() {
            self.analyze_table_references(
                child,
                dml_target_table,
                payloads,
                implicit_targets,
                violations,
            );
        }
    }

    fn should_ignore_reference(
        &self,
        reference: &ObjectReferenceSegment,
        selectable: &Selectable,
    ) -> bool {
        if Self::is_sequence_pseudocolumn(reference, selectable) {
            return true;
        }

        let ref_path = selectable.selectable.path_to(&reference.0);

        if !ref_path.is_empty() {
            ref_path.iter().any(|ps| {
                ps.segment.is_type(SyntaxKind::IntoTableClause)
                    || ps.segment.is_type(SyntaxKind::ContainstableSegment)
                    || ps.segment.is_type(SyntaxKind::SemanticView)
            })
        } else {
            false
        }
    }

    /// Whether the reference is a dialect-specific pseudocolumn access.
    ///
    /// Oracle and Snowflake treat `sequence.NEXTVAL` and `sequence.CURRVAL`
    /// (or `db.schema.sequence.NEXTVAL`) as sequence pseudocolumn access rather
    /// than table/column access. Databricks and SparkSQL treat `_metadata` as a
    /// virtual column for file-based data sources.
    fn is_sequence_pseudocolumn(
        reference: &ObjectReferenceSegment,
        selectable: &Selectable,
    ) -> bool {
        let reference_parts = reference.iter_raw_references();
        if reference_parts.len() < 2 {
            return false;
        }

        match selectable.dialect.name {
            DialectKind::Oracle | DialectKind::Snowflake => {
                let last_part = reference_parts.last().unwrap();

                // Quoted identifiers should still be treated as ordinary references.
                last_part
                    .segments
                    .first()
                    .is_some_and(|segment| segment.is_type(SyntaxKind::NakedIdentifier))
                    && matches!(
                        last_part.part.to_uppercase().as_str(),
                        "NEXTVAL" | "CURRVAL"
                    )
            }
            DialectKind::Databricks | DialectKind::Sparksql => {
                let first_part = &reference_parts[0];
                first_part
                    .segments
                    .first()
                    .is_some_and(|segment| segment.is_type(SyntaxKind::NakedIdentifier))
                    && first_part.part.eq_ignore_ascii_case("_metadata")
            }
            _ => false,
        }
    }
}

impl Rule for RuleRF01 {
    fn load_from_config(&self, config: &HashMap<String, Value>) -> Result<ErasedRule, String> {
        Ok(RuleRF01 {
            force_enable: config["force_enable"].as_bool().unwrap(),
        }
        .erased())
    }

    fn name(&self) -> &'static str {
        "references.from"
    }

    fn description(&self) -> &'static str {
        "References cannot reference objects not present in 'FROM' clause."
    }

    fn long_description(&self) -> &'static str {
        r#"
For Athena, Databricks, DuckDB, Hive, Impala, Redshift and Trino, dotted
references can access ROW or struct fields. RF01 exempts single-source SELECTs
by default. In multi-source SELECTs, the qualifier must resolve to a visible
table or alias. Set `force_enable = True` for strict checking of field access.

**Anti-pattern**

In this example, the reference `vee` has not been declared.

```sql
SELECT
    vee.a
FROM foo
```

**Best practice**

Remove the reference.

```sql
SELECT
    a
FROM foo
```
"#
    }

    fn groups(&self) -> &'static [RuleGroups] {
        &[RuleGroups::All, RuleGroups::Core, RuleGroups::References]
    }

    fn force_enable(&self) -> bool {
        self.force_enable
    }

    fn eval(&self, context: &RuleContext) -> Vec<LintResult> {
        let query = Query::from_segment(&context.segment, context.dialect, None);
        let mut payloads = RF01State::default();
        let mut violations = Vec::new();
        let implicit_targets = Self::get_implicit_targets(context);
        let tmp;

        let dml_target_table = if !context.segment.is_type(SyntaxKind::SelectStatement) {
            let refs = context.segment.recursive_crawl(
                const { &SyntaxSet::new(&[SyntaxKind::TableReference]) },
                true,
                &SyntaxSet::EMPTY,
                true,
            );
            if let Some(reference) = refs.first() {
                let reference = reference.reference();

                tmp = reference
                    .iter_raw_references()
                    .into_iter()
                    .map(|it| it.part.into())
                    .collect_vec();
                &tmp
            } else {
                [].as_slice()
            }
        } else {
            &[]
        };

        self.analyze_table_references(
            query,
            dml_target_table,
            &mut payloads,
            &implicit_targets,
            &mut violations,
        );

        violations
    }

    fn crawl_behaviour(&self) -> Crawler {
        SegmentSeekerCrawler::new(
            const {
                SyntaxSet::new(&[
                    SyntaxKind::DeleteStatement,
                    SyntaxKind::MergeStatement,
                    SyntaxKind::SelectStatement,
                    SyntaxKind::UpdateStatement,
                ])
            },
        )
        .disallow_recurse()
        .into()
    }
}

#[cfg(test)]
mod tests {
    use sqruff_lib_core::parser::segments::Tables;
    use sqruff_lib_core::utils::analysis::select::get_aliases_from_select;

    use super::*;
    use crate::core::config::FluffConfig;
    use crate::core::linter::core::Linter;

    #[test]
    fn test_unnest_offset_aliases_are_collected_from_from_and_join() {
        let config = FluffConfig::from_source("[sqruff]\ndialect = bigquery\n", None);
        let linter = Linter::new(config, None, None, false).unwrap();
        for sql in [
            "SELECT ix, v FROM UNNEST([1, 2]) AS v WITH OFFSET AS ix",
            "SELECT ix, v FROM t LEFT JOIN UNNEST(t.value_list) AS v WITH OFFSET AS ix",
        ] {
            let tables = Tables::default();
            let parsed = linter.parse_string(&tables, sql, None).unwrap();
            assert!(parsed.violations.is_empty());
            let tree = parsed.tree.unwrap();
            assert!(
                tree.recursive_crawl(
                    &SyntaxSet::single(SyntaxKind::Unparsable),
                    true,
                    &SyntaxSet::EMPTY,
                    true,
                )
                .is_empty()
            );
            let select = tree
                .recursive_crawl(
                    &SyntaxSet::single(SyntaxKind::SelectStatement),
                    true,
                    &SyntaxSet::EMPTY,
                    true,
                )
                .into_iter()
                .next()
                .unwrap();
            let (_, aliases) = get_aliases_from_select(&select, Some(&linter.config().dialect));
            assert_eq!(
                aliases,
                vec![SmolStr::new("v"), SmolStr::new("ix")],
                "{sql}"
            );
        }
    }
}
