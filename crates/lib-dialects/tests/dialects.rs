use std::path::PathBuf;
use std::str::FromStr;

use configparser::ini::Ini;
use expect_test::expect_file;
use hashbrown::{HashMap, HashSet};
use itertools::Itertools;
use rayon::iter::ParallelIterator;
use rayon::prelude::IntoParallelRefIterator;
use sqruff_lib_core::dialects::Dialect;
use sqruff_lib_core::dialects::init::DialectKind;
use sqruff_lib_core::dialects::syntax::SyntaxKind;
use sqruff_lib_core::helpers;
use sqruff_lib_core::helpers::ToMatchable;
use sqruff_lib_core::parser::context::ParseContext;
use sqruff_lib_core::parser::lexer::Lexer;
use sqruff_lib_core::parser::match_algorithms::{
    skip_start_index_forward_to_code, skip_stop_index_backward_to_code, trim_to_terminator,
};
use sqruff_lib_core::parser::parsers::StringParser;
use sqruff_lib_core::parser::segments::{ErasedSegment, Tables};
use sqruff_lib_core::parser::{IndentationConfig, Parser};
use sqruff_lib_core::value::Value;
use sqruff_lib_dialects::kind_to_dialect;
use strum::IntoEnumIterator;

fn absolute_path(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        std::env::current_dir().unwrap().join(path)
    }
}

fn manifest_dir() -> PathBuf {
    if let Some(manifest) = std::env::var_os("SQRUFF_TEST_MANIFEST") {
        return absolute_path(PathBuf::from(manifest))
            .parent()
            .unwrap()
            .to_path_buf();
    }

    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn check_no_unparsable_segments(tree: &ErasedSegment) -> Vec<String> {
    tree.recursive_crawl_all(false)
        .into_iter()
        .filter(|segment| segment.is_type(SyntaxKind::Unparsable))
        .map(|segment| {
            format!(
                "Unparsable segment found: {} at position {:?}",
                segment.raw(),
                segment.get_position_marker()
            )
        })
        .collect()
}

fn dialect_config_from_fixture_dir(
    fixture_dir: &std::path::Path,
    dialect_kind: DialectKind,
) -> Option<Value> {
    for file_name in [".sqlfluff", ".sqruff"] {
        let config_path = fixture_dir.join(file_name);
        if !config_path.exists() {
            continue;
        }

        let mut config = Ini::new();
        config
            .read(std::fs::read_to_string(config_path).unwrap())
            .unwrap();

        let dialect_section = format!("sqruff:dialect:{}", dialect_kind.as_ref());
        let sqlfluff_dialect_section = format!("sqlfluff:dialect:{}", dialect_kind.as_ref());

        for section_name in [dialect_section, sqlfluff_dialect_section] {
            let Some(section) = config.get_map_ref().get(&section_name) else {
                continue;
            };

            let values = section
                .iter()
                .map(|(key, value)| {
                    (
                        key.to_owned(),
                        value
                            .as_deref()
                            .unwrap_or_default()
                            .parse::<Value>()
                            .unwrap(),
                    )
                })
                .collect::<HashMap<_, _>>();

            return Some(Value::Map(values));
        }
    }

    None
}

fn dialect_for_fixture_dir(
    fixture_dir: &std::path::Path,
    dialect_kind: DialectKind,
) -> Option<Dialect> {
    let config = dialect_config_from_fixture_dir(fixture_dir, dialect_kind);
    kind_to_dialect(&dialect_kind, config.as_ref())
}

fn known_missing_references(dialect: DialectKind) -> &'static [&'static str] {
    match dialect {
        DialectKind::Bigquery => &[
            "ACTION",
            "BEFORE",
            "CATALOG",
            "CONSTRUCTOR",
            "DEFERRABLE",
            "DEFERRED",
            "EACH",
            "FORMATS",
            "FUNCTIONS",
            "INITIALLY",
            "INSTANCE",
            "INSTEAD",
            "METHOD",
            "OLD",
            "POLICIES",
            "PROCEDURES",
            "REFERENCING",
            "ROUTINES",
            "SEQUENCES",
            "SPECIFIC",
            "STAGES",
            "STATEMENT",
            "STATIC",
            "STREAMS",
            "TABLES",
            "TASKS",
            "VIEWS",
        ],
        DialectKind::Duckdb | DialectKind::Greenplum | DialectKind::Postgres => &["EXECUTION"],
        DialectKind::Oracle => &[
            "AUTHENTICATION",
            "EXCEPTIONS",
            "HASH",
            "METADATA",
            "RETENTION",
            "SETTINGS",
            "STEP",
            "UNUSED",
        ],
        DialectKind::Redshift => &[
            "ALLOW_CONNECTIONS",
            "BUFFER_USAGE_LIMIT",
            "COMMUTATOR",
            "CORRELATION",
            "DEPENDENCIES",
            "FORMATS",
            "GENERIC_PLAN",
            "HASHES",
            "ICU",
            "IS_TEMPLATE",
            "LC_COLLATE",
            "LC_CTYPE",
            "LEFTARG",
            "LIBC",
            "LOCALE",
            "MCV",
            "MEMORY",
            "MERGES",
            "NDISTINCT",
            "NEGATOR",
            "PERMISSIVE",
            "POLICIES",
            "PROVIDER",
            "RESTRICTIVE",
            "RIGHTARG",
            "SERIALIZE",
            "SKIP_LOCKED",
            "SUMMARY",
            "TIMING",
            "WAL",
        ],
        DialectKind::Snowflake => &[
            "ASSIGNMENT",
            "CONSTRUCTOR",
            "EACH",
            "INSTANCE",
            "INSTEAD",
            "METHOD",
            "NEW",
            "OLD",
            "REFERENCING",
            "SPECIFIC",
            "STATIC",
        ],
        DialectKind::Sqlite => &["BINDING", "DATA", "MATCHED", "PARTIAL", "SCHEMA", "SIMPLE"],
        // Inherited MySQL reference absent from both upstream keyword sets.
        DialectKind::Doris | DialectKind::Starrocks => &["OPTIMIZER_COSTS"],
        DialectKind::Trino => &["BINDING", "LANGUAGE", "RETURNS"],
        _ => &[],
    }
}

fn validate_dialect_reference_baseline(arg_dialect: Option<DialectKind>) {
    for dialect_kind in
        DialectKind::iter().filter(|dialect| arg_dialect.is_none_or(|arg| arg == *dialect))
    {
        let Some(dialect) = kind_to_dialect(&dialect_kind, None) else {
            continue;
        };
        let actual = dialect
            .validation_errors()
            .into_iter()
            .map(|error| error.missing_reference().to_string())
            .collect::<HashSet<_>>();
        let expected = known_missing_references(dialect_kind)
            .iter()
            .map(|reference| reference.to_string())
            .collect::<HashSet<_>>();

        let unexpected = actual.difference(&expected).sorted().collect_vec();
        let stale = expected.difference(&actual).sorted().collect_vec();
        assert!(
            unexpected.is_empty() && stale.is_empty(),
            "Dialect {} reference baseline changed. New missing references: {unexpected:?}. \
             Fixed references to remove from known_missing_references: {stale:?}",
            dialect_kind.as_ref(),
        );
    }
}

#[test]
fn dialects() {
    // Set SQRUFF_TEST_DIALECT to run the fixtures for a single dialect.
    let arg_dialect = std::env::var("SQRUFF_TEST_DIALECT").ok().map(|dialect| {
        DialectKind::from_str(&dialect)
            .unwrap_or_else(|_| panic!("unknown dialect in SQRUFF_TEST_DIALECT: {dialect}"))
    });

    validate_dialect_reference_baseline(arg_dialect);

    let dialects = DialectKind::iter()
        .filter(|dialect| arg_dialect.is_none() || &arg_dialect.unwrap() == dialect)
        .map(|dialect| dialect.as_ref().to_string())
        .collect::<HashSet<String>>();
    println!("{dialects:?}");

    // list folders in the dialects directory
    let dialects_dir = manifest_dir().join("test/fixtures/dialects");
    let dialects_dirs = dialects_dir
        .read_dir()
        .unwrap()
        .filter_map(|entry| {
            // if file ignore
            if entry.as_ref().unwrap().file_type().unwrap().is_file() {
                return None;
            }
            Some(entry.unwrap().path())
        })
        .collect::<HashSet<PathBuf>>();
    println!("{dialects_dirs:?}");

    // check if all dialects have a corresponding folder
    for dialect in &dialects {
        let dialect_dir = dialects_dir.join(dialect);
        assert!(dialects_dirs.contains(&dialect_dir), "{}", dialect);
    }

    if arg_dialect.is_none() {
        assert_eq!(dialects_dirs.len(), dialects.len());
    }

    // Go through each of the dialects and check if the files are present
    for dialect_name in &dialects {
        let dialect_kind = DialectKind::from_str(dialect_name).unwrap();
        if kind_to_dialect(&dialect_kind, None).is_none() {
            println!("{dialect_name} disabled");
            continue;
        }

        let path = dialects_dir.join(dialect_name).join("*").join("*.sql");
        let files = glob::glob(path.to_str().unwrap())
            .unwrap()
            .flatten()
            .collect_vec();
        let dialects_by_fixture_dir = files
            .iter()
            .map(|file| file.parent().unwrap())
            .unique()
            .map(|fixture_dir| {
                (
                    fixture_dir.to_path_buf(),
                    dialect_for_fixture_dir(fixture_dir, dialect_kind).unwrap(),
                )
            })
            .collect::<HashMap<_, _>>();

        println!("For dialect: {dialect_name}, found {} files", files.len());

        files.par_iter().for_each(|file| {
            let _panic = helpers::enter_panic(file.display().to_string());

            let yaml = file.with_extension("yml");
            let yaml = std::path::absolute(yaml).unwrap();

            let actual = {
                let sql = std::fs::read_to_string(file).unwrap();
                let tables = Tables::default();
                let dialect = dialects_by_fixture_dir.get(file.parent().unwrap()).unwrap();
                let lexer = Lexer::from(dialect);
                let parser = if file.ends_with("ansi/sqlfluff/expression_recursion.sql") {
                    Parser::new_with_max_parse_depth(dialect, IndentationConfig::default(), 2000)
                } else {
                    Parser::from(dialect)
                };
                let tokens = lexer.lex(&tables, sql);
                assert!(tokens.1.is_empty());

                let parsed = parser.parse(&tables, &tokens.0).unwrap();
                let tree = parsed.unwrap();

                // Check for unparsable segments
                let unparsable_segments = check_no_unparsable_segments(&tree);
                if !unparsable_segments.is_empty() {
                    panic!(
                        "Found unparsable segments in {}: {}",
                        file.display(),
                        unparsable_segments.join(", ")
                    );
                }

                let tree = tree.to_serialised(true, true, false, false);

                serde_yaml::to_string(&tree).unwrap()
            };

            expect_file![yaml].assert_eq(&actual);
        });
    }
}

#[test]
fn sparksql_set_config_values() {
    for dialect_kind in [DialectKind::Sparksql, DialectKind::Databricks] {
        let dialect = kind_to_dialect(&dialect_kind, None).unwrap();
        let tables = Tables::default();
        let lexer = Lexer::from(&dialect);
        let parser = Parser::from(&dialect);

        for (sql, expected_value) in [
            ("SET c_date = CURRENT_DATE();", "CURRENT_DATE()"),
            (
                "SET path = s3a://bucket/path/to/data;",
                "s3a://bucket/path/to/data",
            ),
            ("SET key = a-b;", "a-b"),
            (
                "SET spark.sql.sources.partitionOverwriteMode = dynamic,static;",
                "dynamic,static",
            ),
            ("SET key = foo bar;", "foo bar"),
            ("SET key = values;", "values"),
            ("SET key = comment;", "comment"),
            ("SET key = declare;", "declare"),
        ] {
            let (tokens, lex_errors) = lexer.lex(&tables, sql);
            assert!(lex_errors.is_empty(), "{dialect_kind:?}: {sql}");
            let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
            assert!(
                check_no_unparsable_segments(&tree).is_empty(),
                "{dialect_kind:?}: {sql}"
            );
            let values = tree
                .recursive_crawl_all(false)
                .into_iter()
                .filter(|segment| segment.is_type(SyntaxKind::SetConfigValue))
                .map(|segment| segment.raw().to_string())
                .collect::<Vec<_>>();
            assert_eq!(values, [expected_value], "{dialect_kind:?}: {sql}");
        }

        let sql = "SET key = 200; DROP TABLE t;";
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{dialect_kind:?}: {sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(
            check_no_unparsable_segments(&tree).is_empty(),
            "{dialect_kind:?}: {sql}"
        );
        let values = tree
            .recursive_crawl_all(false)
            .into_iter()
            .filter(|segment| segment.is_type(SyntaxKind::SetConfigValue))
            .map(|segment| segment.raw().to_string())
            .collect::<Vec<_>>();
        assert_eq!(values, ["200"], "{dialect_kind:?}: {sql}");
    }
}

#[test]
fn bigquery_with_expression_requires_assignment_and_result() {
    let dialect = kind_to_dialect(&DialectKind::Bigquery, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);
    for sql in [
        "SELECT WITH(1);",
        "SELECT WITH (1);",
        "SELECT WITH(a AS 1);",
        "SELECT WITH (a AS 1);",
    ] {
        let (tokens, errors) = lexer.lex(&tables, sql);
        assert!(errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn bigquery_cast_as_float_is_unparsable() {
    let dialect = kind_to_dialect(&DialectKind::Bigquery, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);
    let (tokens, lex_errors) = lexer.lex(&tables, "SELECT CAST('4.0' AS FLOAT)");

    assert!(lex_errors.is_empty());

    let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
    assert!(
        !check_no_unparsable_segments(&tree).is_empty(),
        "BigQuery only supports FLOAT64, so FLOAT must not parse as a data type",
    );
}

#[test]
fn bigquery_semi_structured_wildcard_is_terminal() {
    let dialect = kind_to_dialect(&DialectKind::Bigquery, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "SELECT x.y.*.z FROM t",
        "SELECT results[0].*.z FROM t",
        "SELECT testFunction(a).b.*.z FROM t",
        "SELECT testFunction(a).*.z FROM t",
        "SELECT testFunction(a)[0].b.*.z FROM t",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn bigquery_semi_structured_wildcard_accepts_except_replace() {
    let dialect = kind_to_dialect(&DialectKind::Bigquery, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "SELECT results[0].* FROM t",
        "SELECT results[0].* EXCEPT (cola) FROM t",
        "SELECT results[0].* REPLACE (1 AS cola) FROM t",
        "SELECT s.arr[0].field.* EXCEPT (cola) FROM t",
        "SELECT testFunction(a).b.* FROM t",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn clickhouse_rejects_misplaced_commas() {
    let dialect = kind_to_dialect(&DialectKind::Clickhouse, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "CREATE TABLE t (,a UInt8) ENGINE = Memory",
        "CREATE TABLE t (a UInt8,,) ENGINE = Memory",
        "CREATE TEMPORARY TABLE t (a UInt8,, b UInt8)",
        "SELECT (,)",
        "SELECT (1,,2)",
        "SELECT (1,2,,)",
        "SELECT a IN (SELECT 1,) FROM t",
        "SELECT [1,2,]",
        "SELECT tuple(1,2,)",
        "SELECT a FROM t GROUP BY a,",
        "SELECT a FROM t ORDER BY a,",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn clickhouse_regexp_rejects_not_and_escape() {
    let dialect = kind_to_dialect(&DialectKind::Clickhouse, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "SELECT 'string' NOT REGEXP '[0-9]'",
        "SELECT 'string' REGEXP '[0-9]' ESCAPE '|'",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn clickhouse_index_granularity_requires_unsigned_integer() {
    let dialect = kind_to_dialect(&DialectKind::Clickhouse, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "ALTER TABLE t ADD INDEX idx_a a TYPE minmax GRANULARITY 1.5;",
        "ALTER TABLE t ADD INDEX idx_a a TYPE minmax GRANULARITY 1e2;",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn databricks_replace_using_requires_sequence_by() {
    let dialect = kind_to_dialect(&DialectKind::Databricks, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);
    let sql = "CREATE FLOW f AS INSERT INTO t BY NAME REPLACE USING (a) SELECT * FROM STREAM s;";
    let (tokens, lex_errors) = lexer.lex(&tables, sql);
    assert!(lex_errors.is_empty());
    let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
    assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
}

#[test]
fn databricks_materialized_view_rejects_invalid_constraint_order() {
    let dialect = kind_to_dialect(&DialectKind::Databricks, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "CREATE MATERIALIZED VIEW bad_mv (CONSTRAINT c EXPECT (value > 0), value INT) AS SELECT 1 AS value;",
        "CREATE MATERIALIZED VIEW bad_mv (value INT, CONSTRAINT pk PRIMARY KEY (value), CONSTRAINT c EXPECT (value > 0)) AS SELECT 1 AS value;",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn databricks_or_refresh_is_not_a_view_clause() {
    // OR REFRESH belongs to streaming tables and materialized views, not to a
    // plain CREATE VIEW, so these must not parse as a create_view_statement.
    let dialect = kind_to_dialect(&DialectKind::Databricks, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "CREATE OR REFRESH VIEW v AS SELECT 1;",
        "CREATE OR REFRESH LIVE VIEW v AS SELECT 1;",
        "CREATE OR REFRESH TEMPORARY STREAMING LIVE VIEW v AS SELECT 1;",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn databricks_view_requires_bound_clauses() {
    // `USING` needs a data source, the data-source production is only for a
    // TEMPORARY view, and `WITH` needs a clause.
    let dialect = kind_to_dialect(&DialectKind::Databricks, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "CREATE TEMPORARY VIEW v USING;",
        "CREATE VIEW v USING csv OPTIONS (path '/data');",
        "CREATE VIEW v WITH AS SELECT a FROM t;",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn teradata_rejects_duplicate_data_type_attributes() {
    let dialect = kind_to_dialect(&DialectKind::Teradata, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "CREATE TABLE t (c VARCHAR(10) UPPERCASE UPPERCASE);",
        "CREATE TABLE t (c VARCHAR(10) CHARACTER SET LATIN CHARACTER SET UNICODE);",
        "CREATE TABLE t (c VARCHAR(10) CS NOT CS);",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn mysql_client_keeps_command_arguments_out_of_sql() {
    let dialect = kind_to_dialect(&DialectKind::Mysql, None).unwrap();
    let lexer = Lexer::from(&dialect);
    for (input, expected) in [
        (
            "DELIMITER go\nSELECT good go",
            vec![
                (SyntaxKind::DelimiterArgument, "go"),
                (SyntaxKind::ClientDelimiter, "go"),
                (SyntaxKind::ClientDelimiter, "go"),
            ],
        ),
        (
            "DELIMITER ÉÉÉÉÉÉÉÉ\nSELECT 1 ÉÉÉÉÉÉÉ",
            vec![
                (SyntaxKind::DelimiterArgument, "ÉÉÉÉÉÉÉÉ"),
                (SyntaxKind::ClientDelimiter, "ÉÉÉÉÉÉÉ"),
            ],
        ),
        (
            "DELIMITER 'a b'\nSELECT 1;",
            vec![
                (SyntaxKind::ClientCommandRejected, "'a b'"),
                (SyntaxKind::Semicolon, ";"),
            ],
        ),
        (
            "DELIMITER // \\g\nSOURCE a.sql \\G\n",
            vec![
                (SyntaxKind::ClientCommandMisread, "//"),
                (SyntaxKind::ClientShortCommand, "\\g"),
                (SyntaxKind::SourceFileName, "a.sql \\G"),
            ],
        ),
        (
            "SOURCE\tfile.sql\n",
            vec![(SyntaxKind::ClientCommandRejected, "file.sql")],
        ),
        (
            "DELIMITER //\r\nSELECT 1 --//\r\n",
            vec![
                (SyntaxKind::DelimiterArgument, "//"),
                (SyntaxKind::InlineComment, "--"),
                (SyntaxKind::ClientDelimiter, "//"),
            ],
        ),
        (
            r"DELIMITER \$\$
SELECT 'a$$b' $$",
            vec![
                (SyntaxKind::DelimiterArgument, r"\$\$"),
                (SyntaxKind::ClientDelimiter, "$$"),
            ],
        ),
    ] {
        let (segments, errors) = lexer.lex(&Tables::default(), input);
        assert!(errors.is_empty(), "{input}: {errors:?}");
        assert_eq!(segments.iter().map(|s| s.raw().as_str()).join(""), input);
        let actual = segments
            .iter()
            .filter(|s| {
                s.get_type().is_client_text()
                    || matches!(
                        s.get_type(),
                        SyntaxKind::ClientShortCommand
                            | SyntaxKind::InlineComment
                            | SyntaxKind::Semicolon
                    )
            })
            .map(|s| (s.get_type(), s.raw().as_str()))
            .collect_vec();
        assert_eq!(actual, expected, "{input}");
    }

    // The delimiter belongs to a single lexing pass.
    let (segments, errors) = lexer.lex(&Tables::default(), "SELECT 1 \u{1};");
    assert_eq!(errors.len(), 1);
    assert!(segments.iter().any(|s| s.is_type(SyntaxKind::Semicolon)));
}

#[test]
fn mysql_and_mariadb_handle_dollar_quotes_differently() {
    for (kind, count) in [(DialectKind::Mysql, 1), (DialectKind::Mariadb, 2)] {
        let dialect = kind_to_dialect(&kind, None).unwrap();
        let (tokens, errors) = Lexer::from(&dialect).lex(
            &Tables::default(),
            "DELIMITER ;;\nSELECT $js$ a ;; b $js$;;\n",
        );
        assert!(errors.is_empty());
        assert_eq!(
            tokens
                .iter()
                .filter(|s| s.is_type(SyntaxKind::ClientDelimiter))
                .count(),
            count
        );
    }
}

#[test]
fn mysql_delimiter_is_only_matched_by_type() {
    use sqruff_lib_core::parser::matchable::MatchableTrait;
    use sqruff_lib_core::parser::parsers::{MultiStringParser, RegexParser, TypedParser};

    let dialect = kind_to_dialect(&DialectKind::Mysql, None).unwrap();
    let (tokens, errors) =
        Lexer::from(&dialect).lex(&Tables::default(), "go; DELIMITER go ;\nSELECT 1 go");
    assert!(errors.is_empty());
    let mut context = ParseContext::new(&dialect, Default::default());
    let delimiter = tokens
        .iter()
        .position(|s| s.is_type(SyntaxKind::ClientDelimiter))
        .unwrap() as u32;

    for text in [
        StringParser::new("GO", SyntaxKind::Keyword).to_matchable(),
        MultiStringParser::new(vec!["GO".to_string()], SyntaxKind::Keyword).to_matchable(),
        RegexParser::new("GO", SyntaxKind::Keyword).to_matchable(),
    ] {
        assert!(
            text.match_segments(&tokens, 0, &mut context)
                .unwrap()
                .has_match()
        );
        assert!(
            !text
                .match_segments(&tokens, delimiter, &mut context)
                .unwrap()
                .has_match()
        );
    }
    let typed = TypedParser::new(SyntaxKind::ClientDelimiter, SyntaxKind::StatementTerminator);
    assert!(
        typed
            .match_segments(&tokens, delimiter, &mut context)
            .unwrap()
            .has_match()
    );
}

#[test]
fn mysql_client_rejects_malformed_commands_and_unclosed_quotes() {
    let dialect = kind_to_dialect(&DialectKind::Mysql, None).unwrap();
    let lexer = Lexer::from(&dialect);
    for sql in [
        "DELIMITER\nSELECT 1;\n",
        "DELIMITER ''\nSELECT 1;\n",
        "DELIMITER \\\\\nSELECT 1;\n",
        "SELECT 1; DELIMITER $$\nSELECT 2 $$\n",
        "SELECT 1\nDELIMITER $$\nSELECT 2 $$\n",
        "DELIMITER ;;\nSELECT 1;\nDELIMITER ;\nSELECT 2;\n",
        "DELIMITER go\nSELECT 1 AS good go\n",
        "DELIMITER abcdefghijklmnopqrstuvwxyz\nSELECT 1 abcdefghijklmnopqrstuvwxyz\n",
        "\\d '$$' rest\nSELECT 1 $$\n",
        "SOURCE\tt.sql\n",
        "\\.a.sql\n",
        "SOURCE C:\\db\\x.sql;\n",
        "SOURCE C:\\games\\x.sql\n",
        "SOURCE \\\\gitserver\\share\\x.sql\n",
        "SOURCE \\g\n",
        "SELECT 1 \\d  \\ \nSELECT 2;\n",
        "DELIMITER a\\ b\nSELECT 1 a b\n",
        "DELIMITER 'a b'\nSELECT 1 a b\n",
        "DELIMITER ' x'\nSELECT 1 x\n",
        "DELIMITER '$$ '\nSELECT 1 $$ \n",
        "DELIMITER '$$\nSELECT 1 $$\n",
        "\\d '$$\nSELECT 1 $$\n",
        "DELIMITER // \\g\nSELECT 1 //\n",
        "SELECT 1; SOURCE a.sql\nSELECT 2;\n",
        "SELECT 1; DELIMITER //\nSELECT 2 //\n",
        "SELECT 1; DELIMITER //\n",
        "DELIMITER $$\nSELECT 1 $$ DELIMITER ;\nSELECT 2;\nSELECT 3;\n",
        "SELECT 1; DELIMITER \\$\\$ ;\nSELECT 2 $$\n",
        "SELECT 1; DELIMITER ;\nSELECT 2;\n",
        "--Hello\nSELECT 1;\n",
        "SELECT 1; --inline\n",
    ] {
        let tables = Tables::default();
        let (tokens, _) = lexer.lex(&tables, sql);
        let tree = Parser::from(&dialect)
            .parse(&tables, &tokens)
            .unwrap()
            .unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
    let dialect = kind_to_dialect(&DialectKind::Mariadb, None).unwrap();
    let lexer = Lexer::from(&dialect);
    for sql in [
        "/* comment */ DELIMITER $$\nSELECT 1 $$\n",
        "/* comment */ SOURCE after_comment.sql\n",
    ] {
        let tables = Tables::default();
        let (tokens, _) = lexer.lex(&tables, sql);
        let tree = Parser::from(&dialect)
            .parse(&tables, &tokens)
            .unwrap()
            .unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn mysql_unclosed_dollar_quote_is_a_lex_error() {
    let dialect = kind_to_dialect(&DialectKind::Mysql, None).unwrap();
    let lexer = Lexer::from(&dialect);
    for sql in [
        "SELECT 1 AS $$;\n",
        "SELECT 1 AS $a$;\n",
        "SELECT 1 AS $1$;\n",
        "SELECT 1 AS $$a;\n",
        "SELECT 1 AS $a$b;\n",
        "DELIMITER $$\nSELECT $a$$\n",
    ] {
        let (_, errors) = lexer.lex(&Tables::default(), sql);
        assert!(!errors.is_empty(), "{sql}");
    }
}

#[test]
fn mysql_family_rejects_invalid_typed_literals_and_aggregate_clauses() {
    let mysql = [
        "SELECT HARD 5",
        "SELECT foo 5 FROM t",
        "SELECT INT 5",
        "SELECT GROUP_CONCAT(v SEPARATOR '|' ORDER BY v) FROM t",
        "SELECT GROUP_CONCAT(v SEPARATOR 5) FROM t",
        "SELECT GROUP_CONCAT(v SEPARATOR 'a' 'b') FROM t",
        "SELECT GROUP_CONCAT(v SEPARATOR CONCAT('|')) FROM t",
        "SELECT GROUP_CONCAT(v LIMIT 2) FROM t",
    ];
    let mariadb = [
        "SELECT GROUP_CONCAT(v LIMIT 1 SEPARATOR '|') FROM t",
        "SELECT JSON_ARRAYAGG(v SEPARATOR ',') FROM t",
        "SELECT GROUP_CONCAT(v LIMIT ALL) FROM t",
        "SELECT GROUP_CONCAT(v LIMIT 1 + 1) FROM t",
        "SELECT GROUP_CONCAT(v LIMIT @x) FROM t",
    ];
    for (kind, cases) in [
        (DialectKind::Mysql, mysql.as_slice()),
        (DialectKind::Mariadb, mariadb.as_slice()),
    ] {
        let dialect = kind_to_dialect(&kind, None).unwrap();
        let tables = Tables::default();
        let lexer = Lexer::from(&dialect);
        let parser = Parser::from(&dialect);
        for &sql in cases {
            let (tokens, errors) = lexer.lex(&tables, sql);
            assert!(errors.is_empty(), "{sql}");
            let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
            assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
        }
    }
}

#[test]
fn mysql_kill_rejects_mariadb_only_forms() {
    let dialect = kind_to_dialect(&DialectKind::Mysql, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "KILL HARD 5",
        "KILL SOFT CONNECTION 5",
        "KILL QUERY ID 5",
        "KILL USER 'u'@'h'",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn mysql_rejects_mariadb_alter_table_conditions() {
    let dialect = kind_to_dialect(&DialectKind::Mysql, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "ALTER TABLE t DROP INDEX IF EXISTS idx;",
        "ALTER TABLE t ADD INDEX IF NOT EXISTS idx (a);",
        "ALTER TABLE t ALTER KEY IF EXISTS idx NOT IGNORED;",
        "ALTER TABLE t RENAME COLUMN IF EXISTS a TO b;",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn mysql_routine_header_rejects_invalid_syntax() {
    let dialect = kind_to_dialect(&DialectKind::Mysql, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        // In MySQL only procedure parameters take a direction; MariaDB also
        // allows one on function parameters.
        "CREATE FUNCTION f(IN a INT) RETURNS INT RETURN a",
        "CREATE FUNCTION f(OUT a INT) RETURNS INT RETURN 1",
        "CREATE FUNCTION f(INOUT a INT) RETURNS INT RETURN a",
        // A characteristic counts only when complete: READS SQL needs DATA,
        // SQL SECURITY needs DEFINER or INVOKER, NOT needs DETERMINISTIC.
        "CREATE FUNCTION f() RETURNS INT READS SQL RETURN 1",
        "CREATE FUNCTION f() RETURNS INT SQL SECURITY OWNER RETURN 1",
        "CREATE PROCEDURE p() NOT SELECT 1",
        // A character set is a name, not a variable.
        "CREATE FUNCTION f() RETURNS VARCHAR(10) CHARACTER SET @cs RETURN 'x'",
        // A parameter needs a name as well as a type.
        "CREATE PROCEDURE p(INT) SELECT 1",
        "CREATE FUNCTION f(INT) RETURNS INT RETURN 1",
        // The brackets are required even when there are no parameters.
        "CREATE PROCEDURE p SELECT 1",
        "CREATE FUNCTION f RETURNS INT RETURN 1",
        // The header order is fixed: CREATE [DEFINER = user]
        // {FUNCTION | PROCEDURE} [IF NOT EXISTS] name (params)
        // [RETURNS type] [characteristics].
        "CREATE FUNCTION f() DETERMINISTIC RETURNS INT RETURN 1",
        "CREATE FUNCTION DEFINER = CURRENT_USER f() RETURNS INT RETURN 1",
        "CREATE IF NOT EXISTS FUNCTION f() RETURNS INT RETURN 1",
        // OR REPLACE, parameter defaults, AGGREGATE and CURRENT_ROLE() are
        // MariaDB-only.
        "CREATE OR REPLACE FUNCTION f() RETURNS INT RETURN 1",
        "CREATE FUNCTION f(a INT DEFAULT 1) RETURNS INT RETURN a",
        "CREATE AGGREGATE FUNCTION f(x INT) RETURNS INT RETURN x",
        "CREATE DEFINER = CURRENT_ROLE() PROCEDURE p() SELECT 1",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn mysql_family_user_variable_is_not_a_name() {
    // Labels, collations, character sets and cursor names are names on the
    // server; a user variable is a syntax error in each place.
    for dialect_kind in [DialectKind::Mysql, DialectKind::Mariadb] {
        let dialect = kind_to_dialect(&dialect_kind, None).unwrap();
        let tables = Tables::default();
        let lexer = Lexer::from(&dialect);
        let parser = Parser::from(&dialect);

        for sql in [
            "CREATE PROCEDURE p() @lbl: BEGIN END",
            "CREATE FUNCTION f() RETURNS VARCHAR(10) COLLATE @c RETURN 'x'",
            "CREATE TABLE t (a TEXT CHARACTER SET @cs)",
            "CREATE TABLE t (a TEXT COLLATE @c)",
            "CREATE PROCEDURE p() BEGIN DECLARE c CURSOR FOR SELECT 1; OPEN @c; END",
        ] {
            let (tokens, lex_errors) = lexer.lex(&tables, sql);
            assert!(lex_errors.is_empty(), "{dialect_kind:?}: {sql}");
            let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
            assert!(
                !check_no_unparsable_segments(&tree).is_empty(),
                "{dialect_kind:?}: {sql}"
            );
        }
    }
}

#[test]
fn mysql_case_statement_rejects_invalid_syntax() {
    let dialect = kind_to_dialect(&DialectKind::Mysql, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    // The simple form carries a case value, then compares it with each value;
    // the searched form tests each condition. Both are rejected the same way.
    for (head, a, b) in [("CASE @v", "1", "2"), ("CASE", "@v = 1", "@v = 2")] {
        for body in [
            // A branch must contain a statement, wherever it is.
            format!("WHEN {a} THEN SET @x = 1; WHEN {b} THEN END CASE"),
            format!("WHEN {a} THEN SET @x = 1; WHEN {b} THEN SET @x = 2; ELSE END CASE"),
            // At least one WHEN is required.
            "ELSE SET @x = 1; END CASE".to_string(),
            // The statement ends with END CASE; a plain END ends the expression.
            format!("WHEN {a} THEN SET @x = 1; WHEN {b} THEN SET @x = 2; END"),
        ] {
            let sql = format!("CREATE PROCEDURE p() BEGIN {head} {body}; END");
            let (tokens, lex_errors) = lexer.lex(&tables, sql.as_str());
            assert!(lex_errors.is_empty(), "{sql}");
            let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
            assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
        }
    }
}

#[test]
fn postgres_family_checks_column_type_keywords() {
    for kind in [DialectKind::Postgres, DialectKind::Greenplum] {
        let dialect = kind_to_dialect(&kind, None).unwrap();
        let tables = Tables::default();
        let lexer = Lexer::from(&dialect);
        let parser = Parser::from(&dialect);
        let valid_type = |columns: &str| {
            let sql = format!("CREATE TABLE t ({columns})");
            let (tokens, errors) = lexer.lex(&tables, sql.as_str());
            assert!(errors.is_empty(), "{sql}");
            let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
            check_no_unparsable_segments(&tree).is_empty()
        };

        for columns in [
            "a int, b varchar(10), c timestamp, d numeric(5, 2)",
            "a dec, b dec(10, 2)",
            "a nchar(5), b national character(5), c national char",
            "a nchar varying(5), b national character varying(5), c national char varying(5)",
            "x my_custom_type",
            r#"x "between""#,
            "a bigint, b boolean, c json",
        ] {
            assert!(valid_type(columns), "{kind:?}: {columns}");
        }
        for columns in ["type between NOT NULL", "a values", "a setof", "a row"] {
            assert!(!valid_type(columns), "{kind:?}: {columns}");
        }
        if kind == DialectKind::Greenplum {
            for keyword in ["cube", "rollup", "sets", "median", "group_id", "grouping"] {
                assert!(!valid_type(&format!("a {keyword} NOT NULL")), "{keyword}");
            }
        }
    }
}

#[test]
fn redshift_rejects_postgres_foreign_tables() {
    let dialect = kind_to_dialect(&DialectKind::Redshift, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "CREATE FOREIGN TABLE t (id INT) SERVER s;",
        "CREATE FOREIGN TABLE t (id INT, doubled INT GENERATED ALWAYS AS (id * 2) STORED) SERVER s;",
        "CREATE FOREIGN TABLE t (id INT, doubled INT GENERATED ALWAYS AS (id * 2) VIRTUAL) SERVER s;",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn redshift_rejects_postgres_merge_extensions() {
    let dialect = kind_to_dialect(&DialectKind::Redshift, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN DO NOTHING;",
        "MERGE INTO t USING s ON t.id = s.id WHEN NOT MATCHED THEN DO NOTHING;",
        "MERGE INTO t USING s ON t.id = s.id WHEN NOT MATCHED BY TARGET THEN INSERT VALUES (s.id);",
        "MERGE INTO t USING s ON t.id = s.id WHEN NOT MATCHED BY SOURCE THEN DELETE;",
        "MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN DELETE RETURNING *;",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn redshift_rejects_comma_before_select_exclude() {
    let dialect = kind_to_dialect(&DialectKind::Redshift, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    // A comma before `SELECT ... EXCLUDE` must not parse as a select item.
    for sql in [
        "SELECT *, a, EXCLUDE x FROM tbl;",
        "SELECT col1, EXCLUDE col2 FROM tbl;",
        "SELECT col1, EXCLUDE (col2) FROM tbl;",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn sqlite_targetless_upsert_must_be_last() {
    let dialect = kind_to_dialect(&DialectKind::Sqlite, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    // Only the last ON CONFLICT clause may omit its conflict target.
    for source in ["VALUES (1, 2)", "SELECT 1, 2 WHERE true"] {
        for clauses in [
            "ON CONFLICT DO NOTHING ON CONFLICT (a) DO NOTHING",
            "ON CONFLICT DO UPDATE SET b = excluded.b ON CONFLICT (a) DO NOTHING",
            "ON CONFLICT (a) DO NOTHING ON CONFLICT DO NOTHING ON CONFLICT (b) DO NOTHING",
        ] {
            let sql = format!("INSERT INTO t1 (a, b) {source} {clauses};");
            let (tokens, lex_errors) = lexer.lex(&tables, sql.as_str());
            assert!(lex_errors.is_empty(), "{sql}");
            let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
            assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
        }
    }
}

#[test]
fn mariadb_delete_history_rejects_delete_modifiers() {
    let dialect = kind_to_dialect(&DialectKind::Mariadb, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "DELETE LOW_PRIORITY HISTORY FROM t BEFORE SYSTEM_TIME '2020-01-01';",
        "DELETE QUICK HISTORY FROM t BEFORE SYSTEM_TIME '2020-01-01';",
        "DELETE IGNORE HISTORY FROM t BEFORE SYSTEM_TIME '2020-01-01';",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn mariadb_sequence_value_for_requires_for_and_sequence_name() {
    let dialect = kind_to_dialect(&DialectKind::Mariadb, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in ["SELECT NEXT VALUE OF s;", "SELECT NEXT VALUE FOR;"] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn snowflake_restricts_task_state_to_define() {
    let dialect = kind_to_dialect(&DialectKind::Snowflake, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "CREATE TASK t STARTED AS SELECT 1;",
        "CREATE TASK t SUSPENDED AS SELECT 1;",
        "DEFINE TASK t STARTED SUSPENDED AS SELECT 1;",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn snowflake_materialized_view_rejects_invalid_cluster_and_unset_tag() {
    let dialect = kind_to_dialect(&DialectKind::Snowflake, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "CREATE MATERIALIZED VIEW mv CLUSTER BY a AS SELECT a FROM t;",
        "ALTER MATERIALIZED VIEW mv UNSET TAG my_tag = 'old value';",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(!check_no_unparsable_segments(&tree).is_empty(), "{sql}");
    }
}

#[test]
fn snowflake_define_stage_binds_options_to_cloud() {
    let dialect = kind_to_dialect(&DialectKind::Snowflake, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for (sql, valid) in [
        (
            "DEFINE STAGE s URL = 's3://bucket/' DIRECTORY = (ENABLE = TRUE NOTIFICATION_INTEGRATION = notifications);",
            false,
        ),
        (
            "DEFINE STAGE s URL = 'gcs://bucket/' CREDENTIALS = (AWS_ROLE = 'role');",
            false,
        ),
        (
            "DEFINE STAGE s URL = 'azure://account.blob.core.windows.net/container/' CREDENTIALS = (AWS_ROLE = 'role');",
            false,
        ),
        (
            "DEFINE STAGE s URL = $STAGE_URL CREDENTIALS = (AWS_ROLE = 'role');",
            true,
        ),
        (
            "DEFINE STAGE s URL = $STAGE_URL DIRECTORY = (ENABLE = TRUE NOTIFICATION_INTEGRATION = notifications);",
            true,
        ),
        (
            "DEFINE STAGE s URL = $STAGE_URL CREDENTIALS = (AZURE_SAS_TOKEN = 'token');",
            true,
        ),
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert_eq!(
            check_no_unparsable_segments(&tree).is_empty(),
            valid,
            "{sql}"
        );
    }
}

#[test]
fn ansi_partial_greedy_select_preserves_keyword() {
    let dialect = kind_to_dialect(&DialectKind::Ansi, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);
    let (tokens, lex_errors) = lexer.lex(&tables, "SELECT CASE");

    assert!(lex_errors.is_empty());

    let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
    let segments = tree.recursive_crawl_all(false);
    assert!(segments.iter().any(|segment| {
        segment.raw().eq_ignore_ascii_case("SELECT") && segment.is_type(SyntaxKind::Keyword)
    }));
    assert!(
        segments
            .iter()
            .any(|segment| segment.is_type(SyntaxKind::Unparsable))
    );
}

#[test]
fn stray_closing_bracket_aborts_greedy_terminator_search() {
    for (dialect_kind, sql, terminator) in [
        (DialectKind::Ansi, "SELECT 1) FROM t", "FROM"),
        (
            DialectKind::Ansi,
            "SELECT a FROM t) UNION SELECT c",
            "UNION",
        ),
        (DialectKind::Snowflake, "SELECT 1 -} FROM t", "FROM"),
    ] {
        let dialect = kind_to_dialect(&dialect_kind, None).unwrap();
        let tables = Tables::default();
        let lexer = Lexer::from(&dialect);
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");

        let mut context = ParseContext::new(&dialect, IndentationConfig::default());
        let term = StringParser::new(terminator, SyntaxKind::Keyword).to_matchable();
        let stop = trim_to_terminator(&tokens, 0, &[term], &mut context).unwrap();
        assert_eq!(
            stop,
            skip_stop_index_backward_to_code(&tokens, tokens.len() as u32, 0),
            "{sql}"
        );
    }

    let dialect = kind_to_dialect(&DialectKind::Ansi, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let (tokens, lex_errors) = lexer.lex(&tables, "SELECT (1) FROM t");
    assert!(lex_errors.is_empty());
    let mut context = ParseContext::new(&dialect, IndentationConfig::default());
    let from = StringParser::new("FROM", SyntaxKind::Keyword).to_matchable();
    let stop = trim_to_terminator(&tokens, 0, &[from], &mut context).unwrap();
    let next_code = skip_start_index_forward_to_code(&tokens, stop, tokens.len() as u32);
    assert_eq!(tokens[next_code as usize].raw(), "FROM");
}

#[test]
fn greedy_bracketed_unparsable_excludes_trailing_trivia() {
    let dialect = kind_to_dialect(&DialectKind::Ansi, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "SELECT a FROM t WHERE a IN (1, )",
        "SELECT a FROM t WHERE a IN (1, -- trailing comment\n)",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        let unparsable = tree
            .recursive_crawl_all(false)
            .into_iter()
            .find(|segment| segment.is_type(SyntaxKind::Unparsable))
            .unwrap_or_else(|| panic!("expected an unparsable segment: {sql}"));
        assert!(unparsable.raw().contains(','), "{sql}");
        assert_eq!(unparsable.raw().trim_end(), unparsable.raw(), "{sql}");
        assert!(!unparsable.raw().contains("--"), "{sql}");
    }
}

#[test]
fn ansi_mismatched_bracket_reports_unexpected_closer() {
    let dialect = kind_to_dialect(&DialectKind::Ansi, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);
    let (tokens, lex_errors) = lexer.lex(&tables, "SELECT a[)");
    assert!(lex_errors.is_empty());

    let error = parser.parse(&tables, &tokens).unwrap_err();
    assert!(
        error.description.contains("Found unexpected end bracket"),
        "{error}"
    );
    assert_eq!(error.segment.unwrap().raw(), ")");

    let (tokens, lex_errors) = lexer.lex(&tables, "SELECT a[");
    assert!(lex_errors.is_empty());
    let error = parser.parse(&tables, &tokens).unwrap_err();
    assert!(
        error.description.contains("Couldn't find closing bracket"),
        "{error}"
    );
}

#[test]
fn ansi_and_hive_reject_trailing_comma_after_final_cte() {
    for dialect_kind in [DialectKind::Ansi, DialectKind::Hive] {
        let dialect = kind_to_dialect(&dialect_kind, None).unwrap();
        let tables = Tables::default();
        let lexer = Lexer::from(&dialect);
        let parser = Parser::from(&dialect);
        let (tokens, lex_errors) =
            lexer.lex(&tables, "WITH cte AS (SELECT 1 AS x),\nSELECT x FROM cte;");

        assert!(lex_errors.is_empty());

        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(
            !check_no_unparsable_segments(&tree).is_empty(),
            "{} must reject a trailing comma after the final CTE",
            dialect_kind.as_ref(),
        );
    }
}

#[test]
fn mysql_family_rejects_schema_qualified_dual() {
    for dialect_kind in [DialectKind::Mysql, DialectKind::Mariadb] {
        let dialect = kind_to_dialect(&dialect_kind, None).unwrap();
        let tables = Tables::default();
        let lexer = Lexer::from(&dialect);
        let parser = Parser::from(&dialect);
        let (tokens, lex_errors) = lexer.lex(&tables, "SELECT 1 FROM schema.DUAL");

        assert!(lex_errors.is_empty());

        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(
            !check_no_unparsable_segments(&tree).is_empty(),
            "{} must not accept schema-qualified DUAL",
            dialect_kind.as_ref(),
        );
    }
}

#[test]
fn tsql_cursor_rejects_disallowed_select_clauses() {
    let dialect = kind_to_dialect(&DialectKind::Tsql, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "DECLARE cur_into CURSOR FOR SELECT 1 INTO dbo.t;",
        "DECLARE cur_browse CURSOR FOR SELECT 1 FOR BROWSE;",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(
            !check_no_unparsable_segments(&tree).is_empty(),
            "cursor must reject disallowed SELECT clause: {sql}",
        );
    }
}

#[test]
fn tsql_cursor_accepts_json_and_xml_for_clauses() {
    let dialect = kind_to_dialect(&DialectKind::Tsql, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "DECLARE cur_json CURSOR FOR SELECT 1 FOR JSON AUTO;",
        "DECLARE cur_xml CURSOR FOR SELECT 1 FOR XML AUTO;",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");
        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(
            check_no_unparsable_segments(&tree).is_empty(),
            "cursor should accept a SELECT with FOR JSON/XML: {sql}",
        );
    }
}

#[test]
fn oracle_rejects_duplicate_physical_attributes() {
    let dialect = kind_to_dialect(&DialectKind::Oracle, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        "CREATE TABLE t (c NUMBER) PCTFREE 10 PCTFREE 20;",
        "CREATE TABLE t (c NUMBER) PCTUSED 40 PCTUSED 60;",
        "CREATE TABLE t (c NUMBER) INITRANS 2 INITRANS 4;",
        "CREATE TABLE t (c NUMBER) MAXTRANS 255 MAXTRANS 100;",
        "CREATE TABLE t (c NUMBER) LOGGING NOLOGGING;",
        "CREATE TABLE t (c NUMBER) MONITORING NOMONITORING;",
        "CREATE TABLE t (c NUMBER) ROWDEPENDENCIES NOROWDEPENDENCIES;",
        "CREATE TABLE t (c NUMBER) CACHE NOCACHE;",
        "CREATE TABLE t (c NUMBER) STORAGE (INITIAL 256K INITIAL 512K);",
        "CREATE TABLE t (c NUMBER) STORAGE (NEXT 64K NEXT 128K);",
        "CREATE TABLE t (c NUMBER) STORAGE (MAXEXTENTS 100 MAXEXTENTS 200);",
        "CREATE TABLE t (c NUMBER) STORAGE (PCTINCREASE 0 PCTINCREASE 10);",
        "CREATE TABLE t (c NUMBER) STORAGE (BUFFER_POOL DEFAULT BUFFER_POOL KEEP);",
        "CREATE TABLE t (c NUMBER) INMEMORY PRIORITY LOW PRIORITY HIGH;",
        "CREATE INDEX i ON t (c) PCTFREE 10 PCTFREE 20;",
        "CREATE INDEX i ON t (c) LOGGING NOLOGGING;",
        "CREATE INDEX i ON t (c) NOSORT REVERSE;",
        "CREATE INDEX i ON t (c) VISIBLE INVISIBLE;",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");

        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(
            !check_no_unparsable_segments(&tree).is_empty(),
            "expected duplicate or mutually exclusive Oracle attributes to be rejected: {sql}",
        );
    }
}

#[test]
fn oracle_merge_clauses_require_mandatory_subclauses() {
    let dialect = kind_to_dialect(&DialectKind::Oracle, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for sql in [
        // INSERT clause cannot omit VALUES before WHERE.
        "MERGE INTO target t USING source s ON (t.id = s.id) \
         WHEN NOT MATCHED THEN INSERT (id) WHERE s.id > 0;",
        // DELETE clause cannot omit WHERE.
        "MERGE INTO target t USING source s ON (t.id = s.id) \
         WHEN MATCHED THEN UPDATE SET t.value = s.value DELETE;",
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");

        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert!(
            !check_no_unparsable_segments(&tree).is_empty(),
            "expected Oracle MERGE clause missing a mandatory subclause to be rejected: {sql}",
        );
    }
}

#[test]
fn oracle_sqlplus_set_requires_integer_operands() {
    let dialect = kind_to_dialect(&DialectKind::Oracle, None).unwrap();
    let tables = Tables::default();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);

    for (sql, valid) in [
        ("SET LONG 42", true),
        ("SET LONG 10.5", false),
        ("SET LONG", false),
        ("SET PAGESIZE -1", false),
    ] {
        let (tokens, lex_errors) = lexer.lex(&tables, sql);
        assert!(lex_errors.is_empty(), "{sql}");

        let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
        assert_eq!(
            check_no_unparsable_segments(&tree).is_empty(),
            valid,
            "unexpected parse result for {sql}",
        );
    }
}

#[test]
fn trino_show_catalog_operands_are_single_identifiers() {
    let dialect = kind_to_dialect(&DialectKind::Trino, None).unwrap();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);
    for command in ["ROLES", "CURRENT ROLES", "ROLE GRANTS", "SCHEMAS"] {
        for preposition in ["FROM", "IN"] {
            for (catalog, valid) in [
                ("hive", true),
                ("\"hive.sales\"", true),
                ("hive.sales", false),
                ("\"hive\".\"sales\"", false),
            ] {
                let sql = format!("SHOW {command} {preposition} {catalog};");
                let tables = Tables::default();
                let (tokens, errors) = lexer.lex(&tables, sql.as_str());
                assert!(errors.is_empty(), "{sql}");
                let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
                assert_eq!(
                    check_no_unparsable_segments(&tree).is_empty(),
                    valid,
                    "{sql}"
                );
            }
        }
    }
}

#[test]
fn snowflake_workload_identity_requires_a_known_provider() {
    let dialect = kind_to_dialect(&DialectKind::Snowflake, None).unwrap();
    let lexer = Lexer::from(&dialect);
    let parser = Parser::from(&dialect);
    for prefix in ["CREATE USER svc", "ALTER USER svc SET"] {
        for (properties, valid) in [
            ("TYPE = AWS", true),
            ("TYPE = AZURE", true),
            ("TYPE = GCP", true),
            ("TYPE = OIDC", true),
            ("", false),
            ("SUBJECT = 'service'", false),
            ("TYPE = CUSTOM", false),
            ("TYPE = GCP TYPE = AWS", false),
            ("TYPE = GCP SUBJECT = 'a' SUBJECT = 'b'", false),
            ("TYPE = OIDC OIDC_AUDIENCE_LIST = ()", false),
        ] {
            let sql = format!("{prefix} WORKLOAD_IDENTITY = ({properties});");
            let tables = Tables::default();
            let (tokens, errors) = lexer.lex(&tables, sql.as_str());
            assert!(errors.is_empty(), "{sql}");
            let tree = parser.parse(&tables, &tokens).unwrap().unwrap();
            assert_eq!(
                check_no_unparsable_segments(&tree).is_empty(),
                valid,
                "{sql}",
            );
        }
    }
}

#[test]
fn bracketed_matching_modes() {
    use sqruff_lib_core::helpers::ToMatchable;
    use sqruff_lib_core::parser::context::ParseContext;
    use sqruff_lib_core::parser::grammar::sequence::Bracketed;
    use sqruff_lib_core::parser::matchable::MatchableTrait;
    use sqruff_lib_core::parser::parsers::StringParser;
    use sqruff_lib_core::parser::types::ParseMode;

    let dialect = kind_to_dialect(&DialectKind::Ansi, None).unwrap();
    for (sql, mode, gaps, content, expected) in [
        ("(a", ParseMode::Strict, true, true, 0),
        ("(a", ParseMode::Greedy, true, true, -1),
        ("( )", ParseMode::Greedy, false, false, -1),
        ("( )", ParseMode::Strict, false, false, 0),
        ("(a)", ParseMode::Strict, true, true, 1),
        ("( a )", ParseMode::Strict, true, true, 1),
        ("(a b)", ParseMode::Strict, true, true, 0),
        ("(a b)", ParseMode::Greedy, true, true, 1),
        // Empty brackets shouldn't match if the content grammar contains
        // required elements. The same applies in GREEDY mode: by not
        // matching, we allow any other grammars which *can* match empty
        // brackets to be tried, or the surrounding grammar to mark the
        // section as unparsable.
        // https://github.com/sqlfluff/sqlfluff/issues/8368
        ("()", ParseMode::Strict, true, true, 0),
        ("( )", ParseMode::Strict, true, true, 0),
        ("()", ParseMode::Greedy, true, true, 0),
        ("( )", ParseMode::Greedy, true, true, 0),
    ] {
        let tables = Tables::default();
        let (segments, errors) = Lexer::from(&dialect).lex(&tables, sql);
        assert!(errors.is_empty());
        let elements = if content {
            vec![StringParser::new("a", SyntaxKind::Keyword).to_matchable()]
        } else {
            vec![]
        };
        let mut grammar = Bracketed::new(elements).allow_gaps(gaps);
        grammar.parse_mode(mode);
        let mut context = ParseContext::new(&dialect, Default::default());
        let result = grammar.match_segments(&segments, 0, &mut context);
        match expected {
            -1 => assert!(result.is_err(), "{sql}: {result:?}"),
            0 => assert!(!result.unwrap().has_match(), "{sql}"),
            _ => {
                let result = result.unwrap();
                assert!(result.has_match(), "{sql}");
                assert_eq!(result.span.end, segments.len() as u32 - 1, "{sql}");
            }
        }
    }
}
