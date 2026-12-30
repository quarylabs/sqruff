use hashbrown::HashMap;
use itertools::Itertools;
use sqruff_lib::core::config::{FluffConfig, Value};
use sqruff_lib::core::linter::core::Linter;
use sqruff_lib::core::test_functions::fresh_ansi_dialect;
use sqruff_lib_core::dialects::init::DialectKind;
use sqruff_lib_core::dialects::syntax::{SyntaxKind, SyntaxSet};
use sqruff_lib_core::parser::Parser;
use sqruff_lib_core::parser::context::ParseContext;
use sqruff_lib_core::parser::matchable::MatchableTrait;
use sqruff_lib_core::parser::segments::Tables;
use sqruff_lib_core::parser::segments::test_functions::lex;
use sqruff_lib_core::utils::analysis::query::Query;

#[test]
fn test_query_graphs_are_released() {
    use std::cell::RefCell;
    use std::rc::{Rc, Weak};

    use sqruff_lib_core::utils::analysis::query::QueryInner;

    fn watch_queries<'a>(query: &Query<'a>) -> Vec<Weak<RefCell<QueryInner<'a>>>> {
        let mut queries = vec![Rc::downgrade(&query.inner)];
        for child in query.children() {
            queries.extend(watch_queries(&child));
        }
        queries
    }

    let dialect = fresh_ansi_dialect();
    for (sql, expected_queries) in [
        ("SELECT 1 AS id", 1),
        (
            "WITH first AS (SELECT 1 AS id), second AS (SELECT id FROM first), \
             third AS (SELECT id FROM second) SELECT id FROM third",
            4,
        ),
        ("SELECT id FROM (SELECT 1 AS id) AS child", 2),
        (
            "WITH outer_cte AS (WITH inner_cte AS (SELECT 1 AS id) \
             SELECT id FROM inner_cte) SELECT id FROM outer_cte",
            3,
        ),
    ] {
        let tables = Tables::default();
        let (tokens, errors) = dialect.lexer().lex(&tables, sql);
        assert!(errors.is_empty());
        let tree = Parser::from(&dialect)
            .parse(&tables, &tokens)
            .unwrap()
            .unwrap();
        let query = Query::from_root(&tree, &dialect).unwrap();
        let queries = watch_queries(&query);
        assert_eq!(queries.len(), expected_queries, "{sql}");

        drop(query);
        assert!(
            queries.iter().all(|query| query.upgrade().is_none()),
            "query graph retained after dropping its owner: {sql}"
        );
    }
}

#[test]
fn test_query_parent_lookup_and_detached_child() {
    use std::rc::Rc;

    let dialect = fresh_ansi_dialect();
    let tables = Tables::default();
    let sql = "WITH first AS (SELECT 1 AS id), second AS (SELECT id FROM first) \
               SELECT id FROM second";
    let (tokens, errors) = dialect.lexer().lex(&tables, sql);
    assert!(errors.is_empty());
    let tree = Parser::from(&dialect)
        .parse(&tables, &tokens)
        .unwrap()
        .unwrap();
    let query = Query::from_root(&tree, &dialect).unwrap();
    let root = Rc::downgrade(&query.inner);
    let child = query.lookup_cte("second", false).unwrap();
    let first = query.lookup_cte("first", false).unwrap();

    assert_eq!(child.lookup_cte("first", false).unwrap().id(), first.id());
    assert!(child.lookup_cte("missing", false).is_none());
    assert_eq!(child.lookup_cte("first", true).unwrap().id(), first.id());
    assert!(query.lookup_cte("first", false).is_none());

    drop(first);
    drop(query);
    assert!(
        root.upgrade().is_none(),
        "child must not keep its parent alive"
    );
    assert!(child.lookup_cte("missing", false).is_none());
}

#[test]
fn test_dialect_ansi_file_lex() {
    // Define the test cases
    let test_cases = vec![
        ("a b", vec!["a", " ", "b", ""]),
        ("b.c", vec!["b", ".", "c", ""]),
        (
            "abc \n \t def  ;blah",
            vec!["abc", " ", "\n", " \t ", "def", "  ", ";", "blah", ""],
        ),
    ];

    for (raw, res) in test_cases {
        // Assume FluffConfig and Lexer are defined somewhere in your codebase
        let ansi = fresh_ansi_dialect();
        let lexer = ansi.lexer();

        let tables = Tables::default();
        // Assume that the lex function returns a Result with tokens
        let (tokens, errors) = lexer.lex(&tables, raw);

        assert_eq!(errors.len(), 0, "Lexing failed for input: {}", raw);

        // Check if the raw components of the tokens match the expected result
        let raw_list: Vec<_> = tokens.iter().map(|token| token.raw()).collect();
        assert_eq!(raw_list, res, "Mismatch for input: {:?}", raw);

        // Check if the concatenated raw components of the tokens match the original raw
        // string
        let concatenated: String = tokens.iter().map(|token| token.raw().as_str()).collect();
        assert_eq!(
            concatenated, raw,
            "Concatenation mismatch for input: {}",
            raw
        );
    }
}

#[test]
fn test_dialect_ansi_unlexable_error_message() {
    let tables = Tables::default();
    let linter = Linter::new(Default::default(), None, None, false).unwrap();
    let parsed = linter
        .parse_string(&tables, "SELECT ¡ FROM t", None)
        .unwrap();

    let lex_errors: Vec<_> = parsed
        .violations
        .iter()
        .filter(|error| error.rule_code() == "LXR")
        .collect();
    assert_eq!(lex_errors.len(), 1);
    assert_eq!(
        lex_errors[0].description,
        "Unable to lex characters: '¡ FROM t'"
    );
}

#[test]
fn test_dialect_ansi_specific_segment_parses() {
    let cases = [
        ("SELECT", "select"),
        ("NakedIdentifierSegment", "online_sales"),
        ("BareFunctionSegment", "current_timestamp"),
        ("FunctionSegment", "current_timestamp()"),
        ("NumericLiteralSegment", "1000.0"),
        ("ExpressionSegment", "online_sales / 1000.0"),
        ("IntervalExpressionSegment", "INTERVAL 1 YEAR"),
        (
            "ExpressionSegment",
            "CASE WHEN id = 1 THEN 'nothing' ELSE 'test' END",
        ),
        // Nested Case Expressions
        (
            "ExpressionSegment",
            "CASE WHEN id = 1 THEN CASE WHEN true THEN 'something' ELSE 'nothing' END
            ELSE 'test' END",
        ),
        // Casting expressions
        (
            "ExpressionSegment",
            "CAST(ROUND(online_sales / 1000.0) AS varchar)",
        ),
        // Like expressions
        ("ExpressionSegment", "name NOT LIKE '%y'"),
        // Functions with a space
        ("SelectClauseElementSegment", "MIN (test.id) AS min_test_id"),
        // Interval literals
        (
            "ExpressionSegment",
            "DATE_ADD(CURRENT_DATE('America/New_York'), INTERVAL 1
            year)",
        ),
        // Array accessors
        ("ExpressionSegment", "my_array[1]"),
        ("ExpressionSegment", "my_array[OFFSET(1)]"),
        ("ExpressionSegment", "my_array[5:8]"),
        ("ExpressionSegment", "4 + my_array[OFFSET(1)]"),
        ("ExpressionSegment", "bits[OFFSET(0)] + 7"),
        (
            "SelectClauseElementSegment",
            "(count_18_24 * bits[OFFSET(0)]) / audience_size AS relative_abundance",
        ),
        (
            "ExpressionSegment",
            "count_18_24 * bits[OFFSET(0)] + count_25_34",
        ),
        (
            "SelectClauseElementSegment",
            "(count_18_24 * bits[OFFSET(0)] + count_25_34) / audience_size AS \
                 relative_abundance",
        ),
        // Dense math expressions
        (
            "SelectStatementSegment",
            "SELECT t.val/t.id FROM test WHERE id*1.0/id > 0.8",
        ),
        (
            "SelectStatementSegment",
            "SELECT foo FROM bar INNER JOIN baz",
        ),
        ("SelectClauseElementSegment", "t.val/t.id"),
        // Issue with casting raise as part of PR #177
        ("SelectClauseElementSegment", "CAST(num AS INT64)"),
        // Casting as datatype with arguments
        ("SelectClauseElementSegment", "CAST(num AS numeric(8,4))"),
        // Wildcard field selection
        ("SelectClauseElementSegment", "a.*"),
        ("SelectClauseElementSegment", "a.b.*"),
        ("SelectClauseElementSegment", "a.b.c.*"),
        // Default Element Syntax
        ("SelectClauseElementSegment", "a..c.*"),
        // Negative Elements
        ("SelectClauseElementSegment", "-some_variable"),
        ("SelectClauseElementSegment", "- some_variable"),
        // Complex Functions
        (
            "ExpressionSegment",
            "concat(left(uaid, 2), '|', right(concat('0000000', SPLIT_PART(uaid, '|', 4)),
            10), '|', '00000000')",
        ),
        // Notnull and Isnull
        ("ExpressionSegment", "c is null"),
        ("ExpressionSegment", "c is not null"),
        ("SelectClauseElementSegment", "c is null as c_isnull"),
        ("SelectClauseElementSegment", "c is not null as c_notnull"),
        // Shorthand casting
        ("ExpressionSegment", "NULL::INT"),
        ("SelectClauseElementSegment", "NULL::INT AS user_id"),
        ("TruncateStatementSegment", "TRUNCATE TABLE test"),
        ("TruncateStatementSegment", "TRUNCATE test"),
        ("FunctionNameSegment", "cte_1.foo"),
        (
            "SelectStatementSegment",
            "select * from my_cte cross join other_cte",
        ),
    ];

    let dialect = fresh_ansi_dialect();
    let config: FluffConfig = FluffConfig::new(<_>::default(), None, None);

    for (segment_ref, sql_string) in cases {
        let config = config.clone();
        let parser: Parser = (&config).into();
        let mut ctx: ParseContext = (&parser).into();

        let segment = dialect.r#ref(segment_ref);
        let mut segments = lex(&dialect, sql_string);

        if segments.last().unwrap().get_type() == SyntaxKind::EndOfFile {
            segments.pop();
        }

        let tables = Tables::default();
        let match_result = segment.match_segments(&segments, 0, &mut ctx).unwrap();
        let mut parsed = match_result.apply(&tables, DialectKind::Ansi, &segments);

        assert_eq!(parsed.len(), 1, "failed {segment_ref}, {sql_string}");

        let parsed = parsed.pop().unwrap();
        assert_eq!(sql_string, parsed.raw());
    }
}

#[test]
fn test_dialect_ansi_specific_segment_not_parse() {
    let tests = vec![
        ("SELECT 1 + (2 ", vec![(1, 12)]),
        // ("SELECT * FROM a ORDER BY 1 UNION SELECT * FROM b", vec![(1, 28)]),
        // (
        //     "SELECT * FROM a LIMIT 1 UNION SELECT * FROM b",
        //     vec![(1, 25)],
        // ),
        // (
        //     "SELECT * FROM a ORDER BY 1 LIMIT 1 UNION SELECT * FROM b",
        //     vec![(1, 36)],
        // ),
    ];

    for (raw, err_locations) in tests {
        let lnt = Linter::new(
            FluffConfig::new(<_>::default(), None, None),
            None,
            None,
            false,
        )
        .unwrap();
        let tables = Tables::default();
        let parsed = lnt.parse_string(&tables, raw, None).unwrap();
        assert!(!parsed.violations.is_empty());

        let locs: Vec<(usize, usize)> = parsed
            .violations
            .iter()
            .map(|v| (v.line_no, v.line_pos))
            .collect();
        assert_eq!(locs, err_locations);
    }
}

#[test]
fn test_dialect_ansi_is_whitespace() {
    let lnt = Linter::new(
        FluffConfig::new(<_>::default(), None, None),
        None,
        None,
        false,
    )
    .unwrap();
    let file_content = std::fs::read_to_string(
        "../lib-dialects/test/fixtures/dialects/ansi/sqlfluff/select_in_multiline_comment.sql",
    )
    .expect("Unable to read file");

    let tables = Tables::default();
    let parsed = lnt.parse_string(&tables, &file_content, None).unwrap();

    for raw_seg in parsed.tree.unwrap().get_raw_segments() {
        if raw_seg.is_type(SyntaxKind::Whitespace) || raw_seg.is_type(SyntaxKind::Newline) {
            assert!(raw_seg.is_whitespace());
        }
    }
}

#[test]
fn test_dialect_ansi_parse_indented_joins() {
    let cases = [
        (
            "select field_1 from my_table as alias_1",
            [1, 4, 8, 11, 15, 16, 17].as_slice(),
        ),
        (
            "select field_1 from my_table as alias_1 join foo using (field_1)",
            [1, 4, 8, 11, 15, 17, 19, 23, 24, 26, 29, 31, 33, 34, 35].as_slice(),
        ),
    ];
    let lnt = Linter::new(
        FluffConfig::new(<_>::default(), None, None),
        None,
        None,
        false,
    )
    .unwrap();

    for (sql_string, meta_loc) in cases {
        let tables = Tables::default();
        let parsed = lnt.parse_string(&tables, sql_string, None).unwrap();
        let tree = parsed.tree.unwrap();

        let res_meta_locs = tree
            .get_raw_segments()
            .into_iter()
            .enumerate()
            .filter_map(|(idx, raw_seg)| raw_seg.is_meta().then_some(idx))
            .collect_vec();

        assert_eq!(res_meta_locs, meta_loc);
    }
}

/// Issue #2607: layout rules must not flag false positives inside
/// template-generated regions. Uses real jinja slices (captured from the jinja
/// templater) for a nested `{% for %}`/`{% if %}` so the test runs without the
/// Python jinja runtime. Before the template-placeholder reindent port this
/// produced false-positive LT02 violations on the template-tag lines.
#[test]
fn test_reindent_no_false_positive_in_jinja_for_loop() {
    use sqruff_lib_core::templaters::{
        RawFileSlice, TemplateSliceKind, TemplatedFile, TemplatedFileSlice,
    };

    let source = "select\n    {% for col in ['a', 'b', 'c'] %}\n        {{ col }}\n        {% if not loop.last %}, {% endif %}\n    {% endfor %}\nfrom my_table\n";
    let templated = "select\n    \n        a\n        , \n    \n        b\n        , \n    \n        c\n        \n    \nfrom my_table\n";

    // (slice_type, source_start, source_end, templated_start, templated_end)
    let sliced: &[(&str, usize, usize, usize, usize)] = &[
        ("literal", 0, 11, 0, 11),
        ("block_start", 11, 43, 11, 11),
        ("literal", 43, 52, 11, 20),
        ("templated", 52, 61, 20, 21),
        ("literal", 61, 70, 21, 30),
        ("block_start", 70, 92, 30, 30),
        ("literal", 92, 94, 30, 32),
        ("block_end", 94, 105, 32, 32),
        ("literal", 105, 110, 32, 37),
        ("block_end", 110, 122, 37, 37),
        ("literal", 43, 52, 37, 46),
        ("templated", 52, 61, 46, 47),
        ("literal", 61, 70, 47, 56),
        ("block_start", 70, 92, 56, 56),
        ("literal", 92, 94, 56, 58),
        ("block_end", 94, 105, 58, 58),
        ("literal", 105, 110, 58, 63),
        ("block_end", 110, 122, 63, 63),
        ("literal", 43, 52, 63, 72),
        ("templated", 52, 61, 72, 73),
        ("literal", 61, 70, 73, 82),
        ("block_start", 70, 92, 82, 82),
        ("block_end", 94, 105, 82, 82),
        ("literal", 105, 110, 82, 87),
        ("block_end", 110, 122, 87, 87),
        ("literal", 122, 137, 87, 102),
    ];
    // (slice_type, source_idx, block_idx, raw)
    let raw: &[(&str, usize, usize, &str)] = &[
        ("literal", 0, 0, "select\n    "),
        ("block_start", 11, 1, "{% for col in ['a', 'b', 'c'] %}"),
        ("literal", 43, 1, "\n        "),
        ("templated", 52, 1, "{{ col }}"),
        ("literal", 61, 1, "\n        "),
        ("block_start", 70, 2, "{% if not loop.last %}"),
        ("literal", 92, 2, ", "),
        ("block_end", 94, 2, "{% endif %}"),
        ("literal", 105, 3, "\n    "),
        ("block_end", 110, 3, "{% endfor %}"),
        ("literal", 122, 4, "\nfrom my_table\n"),
    ];

    let sliced_file = sliced
        .iter()
        .map(|&(k, ss, se, ts, te)| {
            TemplatedFileSlice::new_typed(
                TemplateSliceKind::from_slice_type(k).unwrap(),
                ss..se,
                ts..te,
            )
        })
        .collect();
    let raw_sliced = raw
        .iter()
        .map(|&(k, idx, blk, r)| {
            RawFileSlice::new_typed(
                r.to_string(),
                TemplateSliceKind::from_slice_type(k).unwrap(),
                idx,
                None,
                Some(blk),
            )
        })
        .collect();

    let templated_file = TemplatedFile::new(
        source.to_string(),
        "a.sql".to_string(),
        Some(templated.to_string()),
        Some(sliced_file),
        Some(raw_sliced),
    )
    .unwrap();

    // Use `crate::` paths so these match the internal crate instance (the
    // module imports `sqruff_lib` as an external crate at the top of the file).
    let rendered = crate::core::linter::common::RenderedFile {
        templated_file,
        alternate_templated_files: Vec::new(),
        templater_violations: vec![],
        filename: "a.sql".to_string(),
        source_str: source.to_string(),
        newline_map: crate::core::linter::common::NewlineMap::default(),
    };

    let lnt = crate::core::linter::core::Linter::new(
        crate::core::config::FluffConfig::new(<_>::default(), None, None),
        None,
        None,
        false,
    )
    .unwrap();
    let linted = lnt.lint_rendered(rendered, false).unwrap();

    let layout: Vec<_> = linted
        .violations()
        .iter()
        .filter(|v| matches!(v.rule_code(), "LT01" | "LT02"))
        .map(|v| (v.rule_code(), v.line_no, v.line_pos))
        .collect();
    assert!(
        layout.is_empty(),
        "unexpected layout violations in templated region: {layout:?}"
    );
}

#[test]
fn test_clickhouse_tuple_element_access_has_no_spacing_violation() {
    let config = FluffConfig::new(
        HashMap::from([(
            "core".into(),
            Value::Map(HashMap::from([
                ("dialect".into(), Value::String("clickhouse".into())),
                ("rules".into(), Value::String("LT01".into())),
            ])),
        )]),
        None,
        None,
    );
    let mut lnt = Linter::new(config, None, None, true).unwrap();
    let sql = concat!(
        "SELECT test.1.1.2;\n",
        "SELECT (test.1).2;\n",
        "SELECT test.2;\n",
        "SELECT tuple(1, 2).1 FROM t;\n",
        "SELECT ((test.1).2).3 FROM t;\n",
    );

    let linted = lnt.lint_string_wrapped(sql, true).unwrap();

    let lt01: Vec<_> = linted
        .violations()
        .iter()
        .filter(|v| v.rule_code() == "LT01")
        .map(|v| (v.line_no, v.line_pos))
        .collect();
    assert!(
        lt01.is_empty(),
        "unexpected LT01 tuple access violations: {lt01:?}"
    );
}

#[test]
fn test_clickhouse_tuple_element_access_parse_boundaries() {
    let config = FluffConfig::new(
        HashMap::from([(
            "core".into(),
            Value::Map(HashMap::from([(
                "dialect".into(),
                Value::String("clickhouse".into()),
            )])),
        )]),
        None,
        None,
    );
    let lnt = Linter::new(config, None, None, true).unwrap();
    let tables = Tables::default();

    let valid_sql = [
        "SELECT test.1.1.2;",
        "SELECT (test.1).2;",
        "SELECT test.2;",
        "SELECT tuple(1, 2).1 FROM t;",
        "SELECT ((test.1).2).3 FROM t;",
        "SELECT test.1[2] FROM t;",
        "SELECT test.1[2].3 FROM t;",
        "SELECT arr[1].2[3] FROM t;",
        "SELECT t.a.1 FROM foo AS t;",
        "SELECT uniq(col1) FROM table1 WHERE col1 IN (SELECT col1 FROM table1 WHERE col2 = 34);",
    ]
    .join("\n");
    let parsed = lnt.parse_string(&tables, &valid_sql, None).unwrap();
    assert!(
        parsed.violations.is_empty(),
        "expected valid ClickHouse tuple access to parse cleanly: {:?}",
        parsed.violations
    );

    for sql in [
        "SELECT .1abc;",
        "SELECT .123abc;",
        "SELECT test.1abc;",
        "SELECT test.12a;",
        "SELECT test.1.2e3;",
    ] {
        let parsed = lnt.parse_string(&tables, sql, None).unwrap();
        assert!(
            !parsed.violations.is_empty(),
            "expected invalid tuple index boundary to fail parsing: {sql}"
        );
    }

    // ClickHouse numeric literals fall back to strtod parsing and support
    // exponential notation and digit separators. Keep these forms as numeric
    // syntax rather than integer tuple access.
    // See: https://clickhouse.com/docs/sql-reference/syntax#numeric
    for sql in ["SELECT test.1e2;", "SELECT test.1_2;"] {
        let parsed = lnt.parse_string(&tables, sql, None).unwrap();
        assert!(parsed.violations.is_empty(), "{sql}");
        let tree = parsed.tree.unwrap();
        let tuple_access = tree.recursive_crawl(
            &SyntaxSet::new(&[SyntaxKind::ColumnReference, SyntaxKind::TupleElementAccess]),
            true,
            &SyntaxSet::EMPTY,
            true,
        );
        assert!(
            tuple_access
                .iter()
                .all(|segment| !["test.1e2", "test.1_2"].contains(&segment.raw().as_str())),
            "expected exponent or separator-style numeric literal not to parse as tuple access: {sql}"
        );
    }
}

#[test]
fn test_clickhouse_group_by_totals_inside_indent() {
    let config = FluffConfig::new(
        HashMap::from([(
            "core".into(),
            Value::Map(HashMap::from([(
                "dialect".into(),
                Value::String("clickhouse".into()),
            )])),
        )]),
        None,
        None,
    );
    let lnt = Linter::new(config, None, None, true).unwrap();
    let tables = Tables::default();

    let parsed = lnt
        .parse_string(
            &tables,
            "SELECT a, count() FROM t GROUP BY a WITH TOTALS HAVING count() > 1;",
            None,
        )
        .unwrap();
    assert!(
        parsed.violations.is_empty(),
        "expected ClickHouse GROUP BY WITH TOTALS to parse cleanly: {:?}",
        parsed.violations
    );

    let tree = parsed.tree.unwrap();
    let groupby = tree
        .recursive_crawl(
            &SyntaxSet::new(&[SyntaxKind::GroupbyClause]),
            true,
            &SyntaxSet::EMPTY,
            true,
        )
        .into_iter()
        .next()
        .expect("expected a groupby_clause");

    let segments = groupby.segments();
    let indent_index = segments
        .iter()
        .position(|segment| segment.is_indent() && segment.indent_val() > 0)
        .expect("expected groupby_clause indent");
    let totals_index = segments
        .iter()
        .position(|segment| segment.raw().as_str().eq_ignore_ascii_case("TOTALS"))
        .expect("expected WITH TOTALS inside groupby_clause");
    let dedent_index = segments
        .iter()
        .position(|segment| segment.is_indent() && segment.indent_val() < 0)
        .expect("expected groupby_clause dedent");

    assert!(
        indent_index < totals_index && totals_index < dedent_index,
        "expected WITH TOTALS to stay inside the GROUP BY indent scope"
    );
}

/// LT12 is a source-file rule. A templated file can render with a final newline
/// while the source file still lacks one because trailing Jinja blocks render to
/// zero length.
#[test]
fn test_lt12_reports_missing_source_newline_after_jinja_block() {
    use sqruff_lib_core::templaters::{
        RawFileSlice, TemplateSliceKind, TemplatedFile, TemplatedFileSlice,
    };

    let source =
        "select\n    id\nfrom my_table\n{% if is_incremental() %}\nwhere id > 0\n{% endif %}";
    let templated = "select\n    id\nfrom my_table\n";

    let sliced_file = vec![
        TemplatedFileSlice::new_typed(TemplateSliceKind::Literal, 0..28, 0..28),
        TemplatedFileSlice::new_typed(TemplateSliceKind::BlockStart, 28..53, 28..28),
        TemplatedFileSlice::new_typed(TemplateSliceKind::Literal, 53..67, 28..28),
        TemplatedFileSlice::new_typed(TemplateSliceKind::BlockEnd, 67..78, 28..28),
    ];
    let raw_sliced = vec![
        RawFileSlice::new_typed(
            "select\n    id\nfrom my_table\n".to_string(),
            TemplateSliceKind::Literal,
            0,
            None,
            Some(0),
        ),
        RawFileSlice::new_typed(
            "{% if is_incremental() %}".to_string(),
            TemplateSliceKind::BlockStart,
            28,
            None,
            Some(1),
        ),
        RawFileSlice::new_typed(
            "\nwhere id > 0\n".to_string(),
            TemplateSliceKind::Literal,
            53,
            None,
            Some(1),
        ),
        RawFileSlice::new_typed(
            "{% endif %}".to_string(),
            TemplateSliceKind::BlockEnd,
            67,
            None,
            Some(1),
        ),
    ];

    let templated_file = TemplatedFile::new(
        source.to_string(),
        "a.sql".to_string(),
        Some(templated.to_string()),
        Some(sliced_file),
        Some(raw_sliced),
    )
    .unwrap();

    let rendered = crate::core::linter::common::RenderedFile {
        templated_file,
        alternate_templated_files: Vec::new(),
        templater_violations: vec![],
        filename: "a.sql".to_string(),
        source_str: source.to_string(),
        newline_map: crate::core::linter::common::NewlineMap::default(),
    };

    let lnt = crate::core::linter::core::Linter::new(
        crate::core::config::FluffConfig::new(<_>::default(), None, None),
        None,
        None,
        false,
    )
    .unwrap();
    let linted = lnt.lint_rendered(rendered, false).unwrap();

    let lt12: Vec<_> = linted
        .violations()
        .iter()
        .filter(|v| v.rule_code() == "LT12")
        .map(|v| (v.line_no, v.line_pos))
        .collect();
    assert!(!lt12.is_empty(), "expected LT12 violation");
}

/// Ports the SQLFluff regression test for the LT02/LT04 interaction where the
/// rebreak logic previously deleted dedent markers alongside the preceding
/// whitespace, leaving indentation adrift after the comma was relocated.
///
/// See <https://github.com/sqlfluff/sqlfluff/pull/6068>.
#[test]
fn test_rules_std_lt02_lt04_interaction_indentation_leading() {
    let config = FluffConfig::from_source(
        r#"
[sqruff]
dialect = snowflake
rules = LT02, LT04

[sqruff:layout:type:comma]
spacing_before = touch
line_position = leading
"#,
        None,
    );
    let mut lnt = Linter::new(config, None, None, true).unwrap();

    let in_sql = "SELECT
    acct_id,
    date_x,
    't' AS test,

    CASE
        WHEN condition_1 = '1' THEN ''
        ELSE condition_1
    END AS case_1,

    CASE
        WHEN condition_2 = '2' THEN ''
        ELSE condition_2
    END AS case_2,
    dollar_amt,
FROM
    table_x";

    let out_sql = "SELECT
    acct_id
    , date_x
    , 't' AS test

    , CASE
        WHEN condition_1 = '1' THEN ''
        ELSE condition_1
    END AS case_1

    , CASE
        WHEN condition_2 = '2' THEN ''
        ELSE condition_2
    END AS case_2
    , dollar_amt,
FROM
    table_x";

    let linted = lnt.lint_string_wrapped(in_sql, true).unwrap();

    let rule_codes: std::collections::HashSet<_> = linted
        .violations()
        .iter()
        .map(|v| v.rule_code().to_string())
        .collect();
    assert_eq!(
        rule_codes,
        std::collections::HashSet::from(["LT04".to_string()]),
        "only LT04 should fire once the fix skips dedent segments",
    );

    assert_eq!(linted.fix_string(), out_sql);
}

#[test]
fn test_sqlite_create_temp_view_body_indent() {
    let config = FluffConfig::new(
        HashMap::from([(
            "core".into(),
            Value::Map(HashMap::from([
                ("dialect".into(), Value::String("sqlite".into())),
                ("rules".into(), Value::String("LT02".into())),
            ])),
        )]),
        None,
        None,
    );
    let mut lnt = Linter::new(config, None, None, true).unwrap();
    let sql =
        "CREATE TEMP VIEW IF NOT EXISTS view_name AS\nSELECT\ncol1,\ncol2\nFROM\ntable_name;\n";

    let linted = lnt.lint_string_wrapped(sql, true).unwrap();

    assert_eq!(
        linted.fix_string(),
        "CREATE TEMP VIEW IF NOT EXISTS view_name AS\nSELECT\n    col1,\n    col2\nFROM\n    table_name;\n"
    );
}

/// Ports the SQLFluff regression test for the ST05/LT08 interaction where
/// safely moved CTEs must retain their ordering and duplicate aliases must
/// remain untouched.
///
/// See <https://github.com/sqlfluff/sqlfluff/issues/5265>.
#[test]
fn test_rules_std_st05_lt08_cte_ordering() {
    let config = FluffConfig::from_source(
        r#"
[sqruff]
dialect = ansi
rules = ST05, LT08
"#,
        None,
    );
    let mut lnt = Linter::new(config, None, None, true).unwrap();
    let sql = "
WITH
cte1 AS (
    SELECT COUNT(*) AS qty
    FROM some_table AS st
    LEFT JOIN (
        SELECT 'first' AS id
    ) AS oops
    ON st.id = oops.id
),
cte2 AS (
    SELECT COUNT(*) AS other_qty
    FROM other_table AS sot
    LEFT JOIN (
        SELECT 'middle' AS id
    ) AS another
    ON sot.id = another.id
    LEFT JOIN (
        SELECT 'last' AS id
    ) AS oops
    ON sot.id = oops.id
)
SELECT CURRENT_DATE();
";
    let expected = "
WITH oops AS (
        SELECT 'first' AS id
    ),

cte1 AS (
    SELECT COUNT(*) AS qty
    FROM some_table AS st
    LEFT JOIN oops
    ON st.id = oops.id
),

another AS (
        SELECT 'middle' AS id
    ),

cte2 AS (
    SELECT COUNT(*) AS other_qty
    FROM other_table AS sot
    LEFT JOIN another
    ON sot.id = another.id
    LEFT JOIN (
        SELECT 'last' AS id
    ) AS oops
    ON sot.id = oops.id
)

SELECT CURRENT_DATE();
";

    let linted = lnt.lint_string_wrapped(sql, true).unwrap();
    assert_eq!(linted.fix_string(), expected);
}

/// Ports the SQLFluff regression test for the ST05/LT09 interaction where a
/// moved nested table must be created before the CTE that first uses it.
///
/// See <https://github.com/sqlfluff/sqlfluff/issues/4137>.
#[test]
fn test_rules_std_st05_lt09_cte_ordering() {
    let config = FluffConfig::from_source(
        r#"
[sqruff]
dialect = ansi
rules = ST05, LT09
"#,
        None,
    );
    let mut lnt = Linter::new(config, None, None, true).unwrap();
    let sql = "
with

cte1 as (
    select t1.x, t2.y
    from tbl1 t1
    join (select x, y from tbl2) t2
        on t1.x = t2.x
)

, cte2 as (
    select x, y from tbl2 t2
)

select x, y from cte1
union all
select x, y from cte2
;
";
    let expected = "
with t2 as (select
x,
y
from tbl2),
cte1 as (
    select
t1.x,
t2.y
    from tbl1 t1
    join t2
        on t1.x = t2.x
),
cte2 as (
    select
x,
y
from tbl2 t2
)
select
x,
y
from cte1
union all
select
x,
y
from cte2
;
";

    let linted = lnt.lint_string_wrapped(sql, true).unwrap();
    assert_eq!(linted.fix_string(), expected);
}

#[test]
fn clickhouse_cp03_preserves_function_case_across_fixes() {
    let sql = "SELECT randCanonical(), randBinomial(24, 0.5);\n";
    for policy in ["consistent", "upper", "lower"] {
        let config = FluffConfig::from_source(
            &format!(
                "[sqruff]\ndialect = clickhouse\nrules = CP03\n\
                 [sqruff:rules:capitalisation.functions]\nextended_capitalisation_policy = {policy}\n"
            ),
            None,
        );
        let mut linter = Linter::new(config, None, None, true).unwrap();
        let mut fixed = sql.to_string();
        for _ in 0..2 {
            let result = linter.lint_string_wrapped(&fixed, true).unwrap();
            assert!(
                result.violations().is_empty(),
                "{policy}: {:?}",
                result.violations()
            );
            fixed = result.fix_string();
            assert_eq!(fixed, sql, "{policy}");
        }
    }
}

#[test]
fn test_clickhouse_parametric_type_spacing_fix() {
    let config = FluffConfig::new(
        HashMap::from([(
            "core".into(),
            Value::Map(HashMap::from([
                ("dialect".into(), Value::String("clickhouse".into())),
                ("rules".into(), Value::String("LT01".into())),
            ])),
        )]),
        None,
        None,
    );
    let mut lnt = Linter::new(config, None, None, true).unwrap();
    let sql = concat!(
        "CREATE TABLE t (\n",
        "    event_created_at DateTime64 (3),\n",
        "    event_created_at_tz DateTime ('UTC'),\n",
        "    obs_value Decimal (18, 9),\n",
        "    fixed_str FixedString (16),\n",
        "    nullable_col Nullable (String),\n",
        "    lc_col LowCardinality (String),\n",
        "    arr_col Array (UInt8),\n",
        "    map_col Map (String, UInt8),\n",
        "    enum_col Enum8 ('a' = 1, 'b' = 2),\n",
        "    tuple_col Tuple (UInt8, String),\n",
        "    nested_col Nested (a UInt8, b String),\n",
        "    t64 Time64 (3),\n",
        "    dec32 Decimal32 (3),\n",
        "    dec64 Decimal64 (6)\n",
        ") ENGINE = MergeTree ORDER BY event_created_at;",
    );

    let linted = lnt.lint_string_wrapped(sql, true).unwrap();

    assert_eq!(
        linted.fix_string(),
        concat!(
            "CREATE TABLE t (\n",
            "    event_created_at DateTime64(3),\n",
            "    event_created_at_tz DateTime('UTC'),\n",
            "    obs_value Decimal(18, 9),\n",
            "    fixed_str FixedString(16),\n",
            "    nullable_col Nullable(String),\n",
            "    lc_col LowCardinality(String),\n",
            "    arr_col Array(UInt8),\n",
            "    map_col Map(String, UInt8),\n",
            "    enum_col Enum8('a' = 1, 'b' = 2),\n",
            "    tuple_col Tuple(UInt8, String),\n",
            "    nested_col Nested(a UInt8, b String),\n",
            "    t64 Time64(3),\n",
            "    dec32 Decimal32(3),\n",
            "    dec64 Decimal64(6)\n",
            ") ENGINE = MergeTree ORDER BY event_created_at;",
        )
    );
}

#[test]
fn test_clickhouse_select_apply_spacing_fix() {
    let config = FluffConfig::new(
        HashMap::from([(
            "core".into(),
            Value::Map(HashMap::from([
                ("dialect".into(), Value::String("clickhouse".into())),
                ("rules".into(), Value::String("LT01".into())),
            ])),
        )]),
        None,
        None,
    );
    let mut lnt = Linter::new(config, None, None, true).unwrap();
    let sql = concat!(
        "SELECT * APPLY (sum) FROM t1;\n",
        "SELECT * EXCEPT (c1) APPLY (col -> sum(col)) FROM t1;\n",
    );

    let linted = lnt.lint_string_wrapped(sql, true).unwrap();

    assert_eq!(
        linted.fix_string(),
        concat!(
            "SELECT * APPLY(sum) FROM t1;\n",
            "SELECT * EXCEPT (c1) APPLY(col -> sum(col)) FROM t1;\n",
        )
    );

    let correct_sql = concat!(
        "SELECT * APPLY(sum) FROM t1;\n",
        "SELECT * EXCEPT (c1) APPLY(col -> sum(col)) FROM t1;\n",
    );
    let correct_linted = lnt.lint_string_wrapped(correct_sql, false).unwrap();
    let lt01: Vec<_> = correct_linted
        .violations()
        .iter()
        .filter(|v| v.rule_code() == "LT01")
        .map(|v| (v.rule_code(), v.line_no, v.line_pos))
        .collect();

    assert!(
        lt01.is_empty(),
        "unexpected LT01 violations for correctly spaced APPLY clauses: {lt01:?}"
    );
}

#[test]
fn test_clickhouse_ternary_spacing_no_false_positive() {
    let config = FluffConfig::new(
        HashMap::from([(
            "core".into(),
            Value::Map(HashMap::from([
                ("dialect".into(), Value::String("clickhouse".into())),
                ("rules".into(), Value::String("LT01".into())),
            ])),
        )]),
        None,
        None,
    );
    let mut lnt = Linter::new(config, None, None, true).unwrap();
    let sql = concat!(
        "SELECT a ? b : c AS x FROM t;\n",
        "SELECT col = '' ? 0 : 1 AS x FROM t;\n",
    );

    let linted = lnt.lint_string_wrapped(sql, false).unwrap();
    let lt01: Vec<_> = linted
        .violations()
        .iter()
        .filter(|v| v.rule_code() == "LT01")
        .map(|v| (v.rule_code(), v.line_no, v.line_pos))
        .collect();

    assert!(
        lt01.is_empty(),
        "unexpected LT01 violations for correctly spaced ternary expressions: {lt01:?}"
    );
}

/// Ports SQLFluff's regression coverage for fixes generated beside an
/// unparsable T-SQL section.
#[test]
fn test_rules_unparsable_tsql_does_not_crash() {
    let config = FluffConfig::from_source(
        r#"
[sqruff]
dialect = tsql
rules = LT09, LT02, LT05
"#,
        None,
    );
    let mut lnt = Linter::new(config, None, None, true).unwrap();
    let sql = concat!(
        "SELECT\n",
        "  Race, SELECT, Cha, Authority, Points, Gold, Bind, PX, PZ, PY, ",
        "col2, col3, col4, col5,col6\n",
        "FROM USERDATA",
    );

    let linted = lnt.lint_string_wrapped(sql, true).unwrap();

    assert!(
        linted
            .violations()
            .iter()
            .any(|violation| violation.description.contains("Unparsable")),
        "the reserved identifier should leave an unparsable section",
    );
}

#[test]
fn test_clickhouse_datetime64_rejects_timezone_without_precision() {
    let config = FluffConfig::new(
        HashMap::from([(
            "core".into(),
            Value::Map(HashMap::from([(
                "dialect".into(),
                Value::String("clickhouse".into()),
            )])),
        )]),
        None,
        None,
    );
    let lnt = Linter::new(config, None, None, true).unwrap();
    let tables = Tables::default();

    let parsed = lnt
        .parse_string(
            &tables,
            "SELECT '2024-01-01'::DateTime64('UTC') AS dt;",
            None,
        )
        .unwrap();

    assert!(
        !parsed.violations.is_empty(),
        "expected DateTime64 timezone argument without precision to fail parsing"
    );
}

/// Rendered newlines before a trailing Jinja block aren't source EOF whitespace.
/// SQLFluff accepts this source because it ends with a single newline.
#[test]
fn test_lt12_ignores_rendered_newlines_before_trailing_jinja_block() {
    use sqruff_lib_core::templaters::{
        RawFileSlice, TemplateSliceKind, TemplatedFile, TemplatedFileSlice,
    };

    let source = "select\n    id\nfrom my_table\n\n{% if is_incremental() %}\n{% endif %}\n";
    let templated = "select\n    id\nfrom my_table\n\n";

    let sliced_file = vec![
        TemplatedFileSlice::new_typed(TemplateSliceKind::Literal, 0..29, 0..29),
        TemplatedFileSlice::new_typed(TemplateSliceKind::BlockStart, 29..54, 29..29),
        TemplatedFileSlice::new_typed(TemplateSliceKind::Literal, 54..55, 29..29),
        TemplatedFileSlice::new_typed(TemplateSliceKind::BlockEnd, 55..66, 29..29),
        TemplatedFileSlice::new_typed(TemplateSliceKind::Literal, 66..67, 29..29),
    ];
    let raw_sliced = vec![
        RawFileSlice::new_typed(
            "select\n    id\nfrom my_table\n\n".to_string(),
            TemplateSliceKind::Literal,
            0,
            None,
            Some(0),
        ),
        RawFileSlice::new_typed(
            "{% if is_incremental() %}".to_string(),
            TemplateSliceKind::BlockStart,
            29,
            None,
            Some(1),
        ),
        RawFileSlice::new_typed(
            "\n".to_string(),
            TemplateSliceKind::Literal,
            54,
            None,
            Some(1),
        ),
        RawFileSlice::new_typed(
            "{% endif %}".to_string(),
            TemplateSliceKind::BlockEnd,
            55,
            None,
            Some(1),
        ),
        RawFileSlice::new_typed(
            "\n".to_string(),
            TemplateSliceKind::Literal,
            66,
            None,
            Some(1),
        ),
    ];

    let templated_file = TemplatedFile::new(
        source.to_string(),
        "a.sql".to_string(),
        Some(templated.to_string()),
        Some(sliced_file),
        Some(raw_sliced),
    )
    .unwrap();

    let rendered = crate::core::linter::common::RenderedFile {
        templated_file,
        alternate_templated_files: Vec::new(),
        templater_violations: vec![],
        filename: "a.sql".to_string(),
        source_str: source.to_string(),
        newline_map: crate::core::linter::common::NewlineMap::default(),
    };

    let lnt = crate::core::linter::core::Linter::new(
        crate::core::config::FluffConfig::new(<_>::default(), None, None),
        None,
        None,
        false,
    )
    .unwrap();
    let linted = lnt.lint_rendered(rendered, false).unwrap();

    let lt12: Vec<_> = linted
        .violations()
        .iter()
        .filter(|v| v.rule_code() == "LT12")
        .map(|v| (v.line_no, v.line_pos))
        .collect();
    assert!(lt12.is_empty(), "unexpected LT12 violations: {lt12:?}");
}

/// Port SQLFluff #8687's autofix fixtures, including the EOF case without a newline.
#[test]
fn test_lt05_long_order_by_final_semicolon_autofix() {
    let config = FluffConfig::from_source("[sqruff]\ndialect = ansi\nrules = LT05\n", None);
    let mut linter = Linter::new(config, None, None, true).unwrap();

    for (fixture, final_newline) in [
        ("035_long_order_by_with_semicolon", true),
        ("036_long_order_by_semicolon_without_final_newline", false),
    ] {
        let directory = format!("test/fixtures/linter/autofix/ansi/{fixture}");
        let before = std::fs::read_to_string(format!("{directory}/before.sql")).unwrap();
        let expected = std::fs::read_to_string(format!("{directory}/after.sql")).unwrap();
        assert_eq!(before.ends_with('\n'), final_newline, "{fixture}");
        assert_eq!(expected.ends_with('\n'), final_newline, "{fixture}");
        let linted = linter.lint_string_wrapped(&before, true).unwrap();
        assert_eq!(linted.fix_string(), expected, "{fixture}");

        let relinted = linter.lint_string_wrapped(&expected, false).unwrap();
        assert!(relinted.violations().is_empty(), "{fixture}");
    }
}

/// Port SQLFluff #8733: LT09 must not move meta segments out of the select
/// clause. With `implicit_indents = require`, the select clause's `Indent`
/// sits after the leading whitespace; moving it would insert a zero-width
/// segment and orphan its `Dedent`, corrupting the fix.
#[test]
fn test_lt09_does_not_move_meta_segments_out_of_select_clause() {
    let config = FluffConfig::from_source(
        "[sqruff]\ndialect = sparksql\nrules = LT02, LT09\n\
         [sqruff:indentation]\nimplicit_indents = require\n",
        None,
    );
    let mut linter = Linter::new(config, None, None, true).unwrap();

    let directory =
        "test/fixtures/linter/autofix/sparksql/002_LT02_LT09_single_target_subquery_join";
    let before = std::fs::read_to_string(format!("{directory}/before.sql")).unwrap();
    let expected = std::fs::read_to_string(format!("{directory}/after.sql")).unwrap();

    let linted = linter.lint_string_wrapped(&before, true).unwrap();
    assert_eq!(linted.fix_string(), expected);

    let relinted = linter.lint_string_wrapped(&expected, false).unwrap();
    assert!(relinted.violations().is_empty());
}
