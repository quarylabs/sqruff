use sqruff_lib_core::dialects::Dialect;
use sqruff_lib_core::dialects::init::DialectKind;
use sqruff_lib_core::dialects::syntax::SyntaxKind;
use sqruff_lib_core::helpers::{Config, ToMatchable};
use sqruff_lib_core::parser::grammar::anyof::{
    AnyNumberOf, any_set_of, one_of, optionally_bracketed,
};
use sqruff_lib_core::parser::grammar::conditional::Conditional;
use sqruff_lib_core::parser::grammar::delimited::Delimited;
use sqruff_lib_core::parser::grammar::sequence::{Bracketed, Sequence};
use sqruff_lib_core::parser::grammar::{Anything, Ref};
use sqruff_lib_core::parser::lexer::Matcher;
use sqruff_lib_core::parser::matchable::MatchableTrait;
use sqruff_lib_core::parser::node_matcher::NodeMatcher;
use sqruff_lib_core::parser::parsers::{RegexParser, StringParser, TypedParser};
use sqruff_lib_core::parser::segments::generator::SegmentGenerator;
use sqruff_lib_core::parser::segments::meta::MetaSegment;
use sqruff_lib_core::parser::types::ParseMode;

use super::ansi::{self, raw_dialect};
use crate::clickhouse_keywords::UNRESERVED_KEYWORDS;
use sqruff_lib_core::dialects::init::DialectConfig;
use sqruff_lib_core::value::Value;

sqruff_lib_core::dialect_config!(ClickHouseDialectConfig {});

pub fn dialect(config: Option<&Value>) -> Dialect {
    // Parse and validate dialect configuration, falling back to defaults on failure
    let _dialect_config: ClickHouseDialectConfig = config
        .map(ClickHouseDialectConfig::from_value)
        .unwrap_or_default();
    let ansi_dialect = raw_dialect();

    let mut clickhouse_dialect = raw_dialect();
    clickhouse_dialect.name = DialectKind::Clickhouse;
    clickhouse_dialect
        .sets_mut("unreserved_keywords")
        .extend(UNRESERVED_KEYWORDS);

    clickhouse_dialect.sets_mut("datetime_units").clear();
    clickhouse_dialect.sets_mut("datetime_units").extend([
        // https://github.com/ClickHouse/ClickHouse/blob/1cdccd527f0cbf5629b21d29970e28d5156003dc/src/Parsers/parseIntervalKind.cpp#L8
        "NANOSECOND",
        "NANOSECONDS",
        "SQL_TSI_NANOSECOND",
        "NS",
        "MICROSECOND",
        "MICROSECONDS",
        "SQL_TSI_MICROSECOND",
        "MCS",
        "MILLISECOND",
        "MILLISECONDS",
        "SQL_TSI_MILLISECOND",
        "MS",
        "SECOND",
        "SECONDS",
        "SQL_TSI_SECOND",
        "SS",
        "S",
        "MINUTE",
        "MINUTES",
        "SQL_TSI_MINUTE",
        "MI",
        "N",
        "HOUR",
        "HOURS",
        "SQL_TSI_HOUR",
        "HH",
        "H",
        "DAY",
        "DAYS",
        "SQL_TSI_DAY",
        "DD",
        "D",
        "WEEK",
        "WEEKS",
        "SQL_TSI_WEEK",
        "WK",
        "WW",
        "MONTH",
        "MONTHS",
        "SQL_TSI_MONTH",
        "MM",
        "M",
        "QUARTER",
        "QUARTERS",
        "SQL_TSI_QUARTER",
        "QQ",
        "Q",
        "YEAR",
        "YEARS",
        "SQL_TSI_YEAR",
        "YYYY",
        "YY",
    ]);

    // Tuple element access can chain numeric suffixes like `test.1.1.2`.
    // The ANSI numeric matcher rejects `.1.1`, so make ClickHouse split each
    // `.N` suffix before the generic dot matcher sees it. Do not split a
    // numeric prefix off a longer word; `test.12a` should stay invalid.
    clickhouse_dialect.insert_lexer_matchers(
        vec![Matcher::legacy(
            "tuple_index_numeric_literal",
            |s| s.starts_with('.'),
            r"\.[0-9]+(?![0-9A-Za-z_])",
            SyntaxKind::NumericLiteral,
        )],
        "dot",
    );
    clickhouse_dialect.insert_lexer_matchers(
        vec![Matcher::string(
            "double_equals",
            "==",
            SyntaxKind::RawComparisonOperator,
        )],
        "equals",
    );
    clickhouse_dialect.insert_lexer_matchers(
        vec![Matcher::string(
            "is_not_distinct_from",
            "<=>",
            SyntaxKind::RawComparisonOperator,
        )],
        "less_than",
    );
    clickhouse_dialect.insert_lexer_matchers(
        vec![
            // Binary literals require lowercase `b` and digit-separated underscores.
            // Reject a numeric prefix of a longer word or decimal.
            Matcher::legacy(
                "binary_literal",
                |s| s.starts_with("0b"),
                r"0b[01]+(?:_[01]+)*(?![.\w])",
                SyntaxKind::NumericLiteral,
            ),
            // Hexadecimal literals allow a fractional part and a base-two exponent.
            Matcher::legacy(
                "hexadecimal_literal",
                |s| s.starts_with("0x") || s.starts_with("0X"),
                concat!(
                    r"0[xX][a-fA-F\d]+(?:_[a-fA-F\d]+)*",
                    r"(?:\.(?:[a-fA-F\d]+(?:_[a-fA-F\d]+)*)?)?",
                    r"(?:[pP][+-]?\d+(?:_\d+)*)?",
                    r"(?![.\w])",
                ),
                SyntaxKind::NumericLiteral,
            ),
        ],
        "numeric_literal",
    );
    clickhouse_dialect.patch_lexer_matchers(vec![Matcher::legacy(
        "numeric_literal",
        |s| s.starts_with(|ch: char| ch.is_numeric() || ch == '.'),
        concat!(
            r"(?>\d+(_\d+)*\.\d+(_\d+)*",
            r"|\d+(_\d+)*\.(?![.\w])",
            r"|\.\d+(_\d+)*",
            r"|\d+(_\d+)*)",
            r"(\.?[eE][+-]?\d+(_\d+)*)?",
            r"((?<=\.)|(?=\b))",
        ),
        SyntaxKind::NumericLiteral,
    )]);

    clickhouse_dialect.add([
        (
            "PositionalPlacementGrammar".into(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("AFTER").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("FIRST").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "PartitionExpressionGrammar".into(),
            one_of(vec![
                Ref::new("NumericLiteralSegment").to_matchable(),
                Ref::new("QualifiedNumericLiteralSegment").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ID").optional().to_matchable(),
                    Ref::new("SingleQuotedIdentifierSegment").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("BooleanLiteralGrammar").to_matchable(),
                Ref::new("TupleSegment").to_matchable(),
                Ref::new("FunctionSegment").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
    ]);

    clickhouse_dialect.replace_grammar(
        "AccessorGrammar",
        AnyNumberOf::new(vec![
            Ref::new("ArrayAccessorSegment").to_matchable(),
            Ref::new("TupleElementAccessSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "Expression_D_Grammar",
        one_of(vec![
            Sequence::new(vec![
                Ref::new("TrailingCommaTupleGrammar").to_matchable(),
                Ref::new("AccessorGrammar").optional().to_matchable(),
            ])
            .to_matchable(),
            // Prefer postfix tuple access before ClickHouse datatype-literal
            // parsing can consume `.N` as a standalone numeric literal.
            Sequence::new(vec![
                one_of(vec![
                    Ref::new("BareFunctionSegment").to_matchable(),
                    Ref::new("FunctionSegment").to_matchable(),
                    Bracketed::new(vec![
                        one_of(vec![
                            Ref::new("LateralColumnAliasExpressionGrammar").to_matchable(),
                            Ref::new("ExpressionSegment").to_matchable(),
                            Ref::new("SelectableGrammar").to_matchable(),
                            Delimited::new(vec![
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                                Ref::new("FunctionSegment").to_matchable(),
                                Ref::new("LiteralGrammar").to_matchable(),
                                Ref::new("LocalAliasSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.parse_mode(ParseMode::Greedy))
                    .to_matchable(),
                    Ref::new("ColumnReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("TupleElementAccessSegment").to_matchable(),
                Ref::new("AccessorGrammar").optional().to_matchable(),
            ])
            .allow_gaps(false)
            .to_matchable(),
            clickhouse_dialect.grammar("Expression_D_Grammar"),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "LateralColumnAliasExpressionGrammar",
        Sequence::new(vec![
            Ref::new("ExpressionSegment").to_matchable(),
            Ref::new("AliasExpressionSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "Expression_A_Grammar",
        Sequence::new(vec![
            clickhouse_dialect.grammar("Expression_A_Grammar"),
            Sequence::new(vec![
                Ref::new("QuestionMarkSegment").to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
                Ref::new("TernaryColonSegment").to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "LikeGrammar",
        one_of(vec![
            Ref::keyword("LIKE").to_matchable(),
            Ref::keyword("ILIKE").to_matchable(),
            Ref::keyword("REGEXP").to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "LikeExpressionGrammar",
        Sequence::new(vec![
            one_of(vec![
                // LIKE and ILIKE allow NOT and an optional ESCAPE clause.
                Sequence::new(vec![
                    Ref::keyword("NOT").optional().to_matchable(),
                    Ref::new("LikeGrammar")
                        .exclude(Ref::keyword("REGEXP"))
                        .to_matchable(),
                    Ref::new("Expression_A_Grammar").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("ESCAPE").to_matchable(),
                        Ref::new("Tail_Recurse_Expression_A_Grammar").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
                // REGEXP supports neither NOT nor ESCAPE in ClickHouse.
                Sequence::new(vec![
                    Ref::keyword("REGEXP").to_matchable(),
                    Ref::new("Tail_Recurse_Expression_A_Grammar").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "ComparisonOperatorGrammar",
        one_of(vec![
            Ref::new("EqualsSegment").to_matchable(),
            Ref::new("DoubleEqualsSegment").to_matchable(),
            Ref::new("IsNotDistinctFromSegment").to_matchable(),
            Ref::new("GreaterThanSegment").to_matchable(),
            Ref::new("LessThanSegment").to_matchable(),
            Ref::new("GreaterThanOrEqualToSegment").to_matchable(),
            Ref::new("LessThanOrEqualToSegment").to_matchable(),
            Ref::new("NotEqualToSegment").to_matchable(),
            Ref::new("LikeOperatorSegment").to_matchable(),
            Sequence::new(vec![
                Ref::keyword("IS").to_matchable(),
                Ref::keyword("DISTINCT").to_matchable(),
                Ref::keyword("FROM").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("IS").to_matchable(),
                Ref::keyword("NOT").to_matchable(),
                Ref::keyword("DISTINCT").to_matchable(),
                Ref::keyword("FROM").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "AccessPermissionSegment",
        NodeMatcher::new(SyntaxKind::AccessPermission, |_| {
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("SELECT").to_matchable(),
                    Ref::new("BracketedColumnReferenceListGrammar")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("INSERT").to_matchable(),
                    Ref::new("BracketedColumnReferenceListGrammar")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("DELETE").to_matchable(),
                    Ref::new("BracketedColumnReferenceListGrammar")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("UPDATE").to_matchable(),
                    Ref::new("BracketedColumnReferenceListGrammar")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ALTER").to_matchable(),
                    one_of(vec![
                        Ref::keyword("TABLE").to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("ADD").to_matchable(),
                                Ref::keyword("DROP").to_matchable(),
                                Ref::keyword("MODIFY").to_matchable(),
                                Ref::keyword("CLEAR").to_matchable(),
                                Ref::keyword("COMMENT").to_matchable(),
                                Ref::keyword("RENAME").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::keyword("COLUMN").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("ADD").to_matchable(),
                                Ref::keyword("DROP").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::keyword("CONSTRAINT").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("MODIFY").to_matchable(),
                                Ref::keyword("REMOVE").to_matchable(),
                            ])
                            .to_matchable(),
                            one_of(vec![
                                Ref::keyword("TTL").to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("ORDER").to_matchable(),
                                    Ref::keyword("BY").to_matchable(),
                                ])
                                .to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("SAMPLE").to_matchable(),
                                    Ref::keyword("BY").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("MATERIALIZE").to_matchable(),
                            Ref::keyword("TTL").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::keyword("DELETE").to_matchable(),
                        Ref::keyword("UPDATE").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("MOVE").to_matchable(),
                            one_of(vec![
                                Ref::keyword("PARTITION").to_matchable(),
                                Ref::keyword("PART").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("FETCH").to_matchable(),
                            Ref::keyword("PARTITION").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("FREEZE").to_matchable(),
                            Ref::keyword("PARTITION").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("ADD").to_matchable(),
                                Ref::keyword("DROP").to_matchable(),
                                Ref::keyword("MATERIALIZE").to_matchable(),
                                Ref::keyword("CLEAR").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::keyword("INDEX").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("ADD").to_matchable(),
                                Ref::keyword("MODIFY").to_matchable(),
                                Ref::keyword("DROP").to_matchable(),
                                Ref::keyword("MATERIALIZE").to_matchable(),
                                Ref::keyword("CLEAR").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Ref::keyword("PROJECTION").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("VIEW").to_matchable(),
                            one_of(vec![
                                Ref::keyword("REFRESH").to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("MODIFY").to_matchable(),
                                    Ref::keyword("QUERY").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("CREATE").to_matchable(),
                    one_of(vec![
                        Ref::keyword("DATABASE").to_matchable(),
                        Ref::keyword("TABLE").to_matchable(),
                        Ref::keyword("VIEW").to_matchable(),
                        Ref::keyword("DICTIONARY").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("TEMPORARY").to_matchable(),
                            Ref::keyword("TABLE").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    one_of(vec![
                        Ref::keyword("DATABASE").to_matchable(),
                        Ref::keyword("TABLE").to_matchable(),
                        Ref::keyword("VIEW").to_matchable(),
                        Ref::keyword("DICTIONARY").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("TRUNCATE").to_matchable(),
                Ref::keyword("OPTIMIZE").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SHOW").to_matchable(),
                    one_of(vec![
                        Ref::keyword("DATABASES").to_matchable(),
                        Ref::keyword("TABLES").to_matchable(),
                        Ref::keyword("COLUMNS").to_matchable(),
                        Ref::keyword("DICTIONARIES").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("CREATE").to_matchable(),
                        Ref::keyword("ALTER").to_matchable(),
                        Ref::keyword("DROP").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("USER").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("CREATE").to_matchable(),
                        Ref::keyword("ALTER").to_matchable(),
                        Ref::keyword("DROP").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("ROLE").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("CREATE").to_matchable(),
                        Ref::keyword("ALTER").to_matchable(),
                        Ref::keyword("DROP").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("ROW").to_matchable(),
                    Ref::keyword("POLICY").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("CREATE").to_matchable(),
                        Ref::keyword("ALTER").to_matchable(),
                        Ref::keyword("DROP").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("QUOTA").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("CREATE").to_matchable(),
                        Ref::keyword("ALTER").to_matchable(),
                        Ref::keyword("DROP").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("SETTINGS").to_matchable(),
                    Ref::keyword("PROFILE").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SHOW").to_matchable(),
                    Ref::keyword("ACCESS").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ROLE").to_matchable(),
                    Ref::keyword("ADMIN").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ACCESS").to_matchable(),
                    Ref::keyword("MANAGEMENT").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ALL").to_matchable(),
                    Ref::keyword("PRIVILEGES").optional().to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable(),
    );

    clickhouse_dialect.add([(
        "AccessObjectWildcardSegment".into(),
        NodeMatcher::new(SyntaxKind::WildcardIdentifier, |_| {
            one_of(vec![
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("DotSegment").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("StarSegment").to_matchable(),
                ])
                .allow_gaps(false)
                .to_matchable(),
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("StarSegment").to_matchable(),
                    Ref::new("DotSegment").to_matchable(),
                    Ref::new("StarSegment").to_matchable(),
                ])
                .allow_gaps(false)
                .to_matchable(),
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("DotSegment").to_matchable(),
                    Ref::new("StarSegment").to_matchable(),
                ])
                .allow_gaps(false)
                .to_matchable(),
                Sequence::new(vec![
                    Ref::new("StarSegment").to_matchable(),
                    Ref::new("DotSegment").to_matchable(),
                    Ref::new("StarSegment").to_matchable(),
                ])
                .allow_gaps(false)
                .to_matchable(),
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("StarSegment").to_matchable(),
                ])
                .allow_gaps(false)
                .to_matchable(),
                Ref::new("StarSegment").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.replace_grammar(
        "AccessObjectSegment",
        NodeMatcher::new(SyntaxKind::AccessObject, |_| {
            one_of(vec![
                Ref::new("AccessObjectWildcardSegment").to_matchable(),
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("DotSegment").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .allow_gaps(false)
                .to_matchable(),
                Ref::new("SingleIdentifierGrammar").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "AccessTargetSegment",
        NodeMatcher::new(SyntaxKind::AccessTarget, |_| {
            Delimited::new(vec![
                one_of(vec![
                    Ref::keyword("CURRENT_USER").to_matchable(),
                    Ref::new("RoleReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable(),
    );

    // ClickHouse supports CTEs with DML statements (INSERT, UPDATE, DELETE)
    // We add these to NonWithSelectableGrammar so WithCompoundStatementSegment can use them
    clickhouse_dialect.add([(
        "NonWithSelectableGrammar".into(),
        one_of(vec![
            Ref::new("SetExpressionSegment").to_matchable(),
            optionally_bracketed(vec![Ref::new("SelectStatementSegment").to_matchable()])
                .to_matchable(),
            Ref::new("NonSetSelectableGrammar").to_matchable(),
            Ref::new("UpdateStatementSegment").to_matchable(),
            Ref::new("InsertStatementSegment").to_matchable(),
            Ref::new("DeleteStatementSegment").to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.add([
        (
            "SelectClauseTerminatorGrammar".into(),
            clickhouse_dialect
                .grammar("SelectClauseTerminatorGrammar")
                .copy(
                    Some(vec![
                        Ref::keyword("PREWHERE").to_matchable(),
                        Ref::keyword("SETTINGS").to_matchable(),
                        Ref::keyword("INTO").to_matchable(),
                        Ref::keyword("FORMAT").to_matchable(),
                    ]),
                    None,
                    Some(Ref::keyword("WHERE").to_matchable()),
                    None,
                    Vec::new(),
                    false,
                )
                .copy(
                    Some(vec![
                        Sequence::new(vec![
                            Ref::keyword("GROUP").to_matchable(),
                            Ref::keyword("BY").to_matchable(),
                        ])
                        .to_matchable(),
                    ]),
                    None,
                    Some(
                        Sequence::new(vec![
                            Ref::keyword("ORDER").to_matchable(),
                            Ref::keyword("BY").to_matchable(),
                        ])
                        .to_matchable(),
                    ),
                    None,
                    Vec::new(),
                    false,
                )
                .into(),
        ),
        (
            "FromClauseTerminatorGrammar".into(),
            clickhouse_dialect
                .grammar("FromClauseTerminatorGrammar")
                .copy(
                    Some(vec![
                        Ref::keyword("PREWHERE").to_matchable(),
                        Ref::keyword("INTO").to_matchable(),
                        Ref::keyword("FORMAT").to_matchable(),
                    ]),
                    None,
                    Some(Ref::keyword("WHERE").to_matchable()),
                    None,
                    Vec::new(),
                    false,
                )
                .copy(
                    Some(vec![Ref::new("SettingsClauseSegment").to_matchable()]),
                    None,
                    None,
                    None,
                    Vec::new(),
                    false,
                )
                .into(),
        ),
        (
            "DateTimeLiteralGrammar".into(),
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("DATE").to_matchable(),
                    Ref::keyword("TIME").to_matchable(),
                    Ref::keyword("TIMESTAMP").to_matchable(),
                ])
                .to_matchable(),
                TypedParser::new(SyntaxKind::SingleQuote, SyntaxKind::DateConstructorLiteral)
                    .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
    ]);

    // Disambiguate wildcard EXCEPT from set operator EXCEPT.
    // Exclude `EXCEPT ( ... )` from being parsed as a set operator to allow
    // wildcard `* EXCEPT (...)` to bind.
    clickhouse_dialect.replace_grammar(
        "SetOperatorSegment",
        one_of(vec![
            Ref::new("UnionGrammar").to_matchable(),
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("INTERSECT").to_matchable(),
                    Ref::keyword("EXCEPT").to_matchable(),
                ])
                .to_matchable(),
                one_of(vec![
                    Ref::keyword("DISTINCT").to_matchable(),
                    Ref::keyword("ALL").to_matchable(),
                ])
                .config(|config| config.optional())
                .to_matchable(),
            ])
            .to_matchable(),
            Ref::keyword("MINUS").to_matchable(),
        ])
        .config(|config| {
            config.exclude = Some(
                Sequence::new(vec![
                    Ref::keyword("EXCEPT").to_matchable(),
                    Bracketed::new(vec![Anything::new().to_matchable()]).to_matchable(),
                ])
                .to_matchable(),
            );
        })
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "FromExpressionElementSegment",
        Sequence::new(vec![
            Ref::new("PreTableFunctionKeywordsGrammar")
                .optional()
                .to_matchable(),
            optionally_bracketed(vec![Ref::new("TableExpressionSegment").to_matchable()])
                .to_matchable(),
            Ref::new("AliasExpressionSegment")
                .exclude(one_of(vec![
                    Ref::new("FromClauseTerminatorGrammar").to_matchable(),
                    Ref::new("SamplingExpressionSegment").to_matchable(),
                    Ref::new("JoinLikeClauseGrammar").to_matchable(),
                    Ref::keyword("FINAL").to_matchable(),
                    Ref::new("JoinClauseSegment").to_matchable(),
                ]))
                .optional()
                .to_matchable(),
            Ref::keyword("FINAL").optional().to_matchable(),
            Sequence::new(vec![
                Ref::keyword("WITH").to_matchable(),
                Ref::keyword("OFFSET").to_matchable(),
                Ref::new("AliasExpressionSegment").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Ref::new("SamplingExpressionSegment")
                .optional()
                .to_matchable(),
            Ref::new("PostTableExpressionGrammar")
                .optional()
                .to_matchable(),
        ])
        .to_matchable(),
    );

    // ClickHouse's own SAMPLE syntax is a bare numeric factor (or ratio), not
    // ANSI's `TABLESAMPLE (BERNOULLI|SYSTEM) (n)`.
    // https://clickhouse.com/docs/en/sql-reference/statements/select/sample
    clickhouse_dialect.replace_grammar("SamplingExpressionSegment", {
        let coefficient = || {
            Sequence::new(vec![
                Ref::new("NumericLiteralSegment").to_matchable(),
                Sequence::new(vec![
                    Ref::new("DivideSegment").to_matchable(),
                    Ref::new("NumericLiteralSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable()
        };
        Sequence::new(vec![
            Ref::keyword("SAMPLE").to_matchable(),
            coefficient(),
            Sequence::new(vec![Ref::keyword("OFFSET").to_matchable(), coefficient()])
                .config(|this| this.optional())
                .to_matchable(),
        ])
        .to_matchable()
    });

    clickhouse_dialect.replace_grammar(
        "JoinClauseSegment",
        one_of(vec![
            Sequence::new(vec![
                Ref::new("JoinTypeKeywords").optional().to_matchable(),
                Ref::new("JoinKeywordsGrammar").to_matchable(),
                MetaSegment::indent().to_matchable(),
                Ref::new("JoinTargetGrammar").to_matchable(),
                MetaSegment::dedent().to_matchable(),
                Conditional::new(MetaSegment::indent())
                    .indented_using_on()
                    .to_matchable(),
                one_of(vec![
                    Ref::new("JoinOnConditionSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("USING").to_matchable(),
                        Conditional::new(MetaSegment::indent())
                            .indented_using_on()
                            .to_matchable(),
                        Delimited::new(vec![
                            one_of(vec![
                                Bracketed::new(vec![
                                    Delimited::new(vec![
                                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                                    ])
                                    .to_matchable(),
                                ])
                                .config(|this| this.parse_mode(ParseMode::Greedy))
                                .to_matchable(),
                                Delimited::new(vec![
                                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Conditional::new(MetaSegment::dedent())
                            .indented_using_on()
                            .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Conditional::new(MetaSegment::dedent())
                    .indented_using_on()
                    .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "SelectClauseModifierSegment",
        one_of(vec![
            Sequence::new(vec![
                Ref::keyword("DISTINCT").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ON").to_matchable(),
                    Bracketed::new(vec![
                        Delimited::new(vec![Ref::new("ExpressionSegment").to_matchable()])
                            .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable(),
            Ref::keyword("ALL").to_matchable(),
        ])
        .to_matchable(),
    );

    let order_by_sort_key = |with_fill: Option<bool>| {
        let mut elements = vec![
            one_of(vec![
                Ref::new("ColumnReferenceSegment").to_matchable(),
                Ref::new("NumericLiteralSegment").to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
            ])
            .to_matchable(),
            one_of(vec![
                Ref::keyword("ASC").to_matchable(),
                Ref::keyword("DESC").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("NULLS").to_matchable(),
                one_of(vec![
                    Ref::keyword("FIRST").to_matchable(),
                    Ref::keyword("LAST").to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
        ];

        match with_fill {
            Some(true) => elements.push(Ref::new("WithFillSegment").to_matchable()),
            Some(false) => {}
            None => elements.push(Ref::new("WithFillSegment").optional().to_matchable()),
        }

        Sequence::new(elements).to_matchable()
    };

    let interpolate_clause = || {
        Sequence::new(vec![
            Ref::keyword("INTERPOLATE").to_matchable(),
            Bracketed::new(vec![
                Delimited::new(vec![
                    Sequence::new(vec![
                        Ref::new("ColumnReferenceSegment").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("AS").to_matchable(),
                            Ref::new("ExpressionSegment").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
        ])
        .to_matchable()
    };

    clickhouse_dialect.replace_grammar(
        "OrderByClauseSegment",
        Sequence::new(vec![
            Ref::keyword("ORDER").to_matchable(),
            Ref::keyword("BY").to_matchable(),
            MetaSegment::indent().to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Sequence::new(vec![
                        AnyNumberOf::new(vec![
                            Sequence::new(vec![
                                order_by_sort_key(Some(false)),
                                Ref::new("CommaSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        order_by_sort_key(Some(true)),
                        AnyNumberOf::new(vec![
                            Sequence::new(vec![
                                Ref::new("CommaSegment").to_matchable(),
                                order_by_sort_key(None),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    interpolate_clause(),
                ])
                .to_matchable(),
                Delimited::new(vec![order_by_sort_key(None)])
                    .config(|this| {
                        this.terminators = vec![
                            Ref::keyword("LIMIT").to_matchable(),
                            Ref::new("FrameClauseUnitGrammar").to_matchable(),
                        ]
                    })
                    .to_matchable(),
            ])
            .to_matchable(),
            MetaSegment::dedent().to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.add([
        (
            "NakedIdentifierSegment".into(),
            SegmentGenerator::new(|dialect| {
                // Generate the anti template from the set of reserved keywords
                let reserved_keywords = dialect.sets("reserved_keywords");
                let pattern = reserved_keywords.into_iter().collect::<Vec<_>>().join("|");
                let anti_template = format!("^({pattern})$");
                RegexParser::new("[a-zA-Z_][0-9a-zA-Z_]*", SyntaxKind::NakedIdentifier)
                    .anti_template(&anti_template)
                    .to_matchable()
            })
            .into(),
        ),
        (
            "BackQuotedIdentifierSegment".into(),
            TypedParser::new(SyntaxKind::BackQuote, SyntaxKind::QuotedIdentifier)
                .to_matchable()
                .into(),
        ),
        (
            "SingleIdentifierGrammar".into(),
            one_of(vec![
                Ref::new("NakedIdentifierSegment").to_matchable(),
                Ref::new("QuotedIdentifierSegment").to_matchable(),
                Ref::new("SingleQuotedIdentifierSegment").to_matchable(),
                Ref::new("BackQuotedIdentifierSegment").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        // A Clickhouse SELECT EXCEPT clause.
        // https://clickhouse.com/docs/en/sql-reference/statements/select#except
        (
            "ExceptClauseSegment".into(),
            NodeMatcher::new(SyntaxKind::SelectExceptClause, |_| {
                Sequence::new(vec![
                    Ref::keyword("EXCEPT").to_matchable(),
                    one_of(vec![
                        Bracketed::new(vec![
                            Delimited::new(vec![
                                Ref::new("SingleIdentifierGrammar").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        // A Clickhouse SELECT APPLY clause.
        // https://clickhouse.com/docs/en/sql-reference/statements/select#apply-modifier
        (
            "ApplyClauseSegment".into(),
            NodeMatcher::new(SyntaxKind::SelectApplyClause, |_| {
                Sequence::new(vec![
                    Ref::keyword("APPLY").to_matchable(),
                    Bracketed::new(vec![Ref::new("ExpressionSegment").to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "QuotedLiteralSegment".into(),
            one_of(vec![
                TypedParser::new(SyntaxKind::SingleQuote, SyntaxKind::QuotedLiteral).to_matchable(),
                TypedParser::new(SyntaxKind::DollarQuote, SyntaxKind::QuotedLiteral).to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            // Match the final comma explicitly to leave ordinary parenthesized
            // expressions and SELECT subqueries to their existing grammars.
            "TrailingCommaTupleGrammar".into(),
            Bracketed::new(vec![
                Delimited::new(vec![
                    Ref::new("BaseExpressionElementGrammar")
                        .exclude(Ref::keyword("SELECT"))
                        .to_matchable(),
                ])
                .to_matchable(),
                Ref::new("CommaSegment").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "TupleSegment".into(),
            NodeMatcher::new(SyntaxKind::Tuple, |_| {
                one_of(vec![
                    Ref::new("TrailingCommaTupleGrammar").to_matchable(),
                    Bracketed::new(vec![
                        Delimited::new(vec![
                            Ref::new("BaseExpressionElementGrammar").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "TupleElementAccessSegment".into(),
            NodeMatcher::new(SyntaxKind::TupleElementAccess, |_| {
                AnyNumberOf::new(vec![Ref::new("TupleIndexSegment").to_matchable()])
                    .config(|this| {
                        this.min_times(1);
                        this.disallow_gaps();
                    })
                    .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "TupleIndexSegment".into(),
            RegexParser::new(r"\.[0-9]+", SyntaxKind::NumericLiteral)
                .to_matchable()
                .into(),
        ),
    ]);

    clickhouse_dialect.replace_grammar(
        "WildcardExpressionSegment",
        Sequence::new(vec![
            Ref::new("WildcardIdentifierSegment").to_matchable(),
            Ref::new("ExceptClauseSegment").optional().to_matchable(),
            AnyNumberOf::new(vec![Ref::new("ApplyClauseSegment").to_matchable()]).to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.add([(
        "SettingsClauseSegment".into(),
        NodeMatcher::new(SyntaxKind::SettingsClause, |_| {
            Sequence::new(vec![
                Ref::keyword("SETTINGS").to_matchable(),
                Delimited::new(vec![
                    Sequence::new(vec![
                        Ref::new("NakedIdentifierSegment").to_matchable(),
                        Ref::new("EqualsSegment").to_matchable(),
                        one_of(vec![
                            Ref::new("NakedIdentifierSegment").to_matchable(),
                            Ref::new("NumericLiteralSegment").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                            Ref::new("BooleanLiteralGrammar").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.add([
        (
            // https://clickhouse.com/docs/interfaces/formats
            "FormatValueSegment".into(),
            RegexParser::new("[a-zA-Z]*", SyntaxKind::Word)
                .to_matchable()
                .into(),
        ),
        (
            "IntoOutfileClauseSegment".into(),
            Sequence::new(vec![
                Ref::keyword("INTO").to_matchable(),
                Ref::keyword("OUTFILE").to_matchable(),
                Ref::new("QuotedLiteralSegment").to_matchable(),
                Ref::new("FormatClauseSegment").optional().to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "FormatClauseSegment".into(),
            Sequence::new(vec![
                Ref::keyword("FORMAT").to_matchable(),
                Ref::new("FormatValueSegment").to_matchable(),
                Ref::new("SettingsClauseSegment").optional().to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "MergeTreesOrderByClauseSegment".into(),
            NodeMatcher::new(SyntaxKind::MergeTreeOrderByClause, |_| {
                Sequence::new(vec![
                    Ref::keyword("ORDER").to_matchable(),
                    Ref::keyword("BY").to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("TUPLE").to_matchable(),
                            Bracketed::new(vec![]).to_matchable(),
                        ])
                        .to_matchable(),
                        Bracketed::new(vec![
                            Delimited::new(vec![
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            // The brackets might be empty i.e. `ORDER BY ()`.
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("ColumnReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
    ]);

    clickhouse_dialect.insert_lexer_matchers(
        vec![Matcher::string("lambda", "->", SyntaxKind::Lambda)],
        "newline",
    );

    clickhouse_dialect.add([(
        "QuestionMarkSegment".into(),
        StringParser::new("?", SyntaxKind::Question)
            .to_matchable()
            .into(),
    )]);

    clickhouse_dialect.add([(
        "TernaryColonSegment".into(),
        StringParser::new(":", SyntaxKind::TernaryColon)
            .to_matchable()
            .into(),
    )]);

    clickhouse_dialect.add(vec![
        (
            "JoinTypeKeywords".into(),
            Sequence::new(vec![
                Ref::keyword("GLOBAL").optional().to_matchable(),
                one_of(vec![
                    // This case INNER [ANY,ALL] JOIN
                    Sequence::new(vec![
                        Ref::keyword("INNER").to_matchable(),
                        one_of(vec![
                            Ref::keyword("ALL").to_matchable(),
                            Ref::keyword("ANY").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    // This case [ANY,ALL] INNER JOIN
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("ALL").to_matchable(),
                            Ref::keyword("ANY").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Ref::keyword("INNER").to_matchable(),
                    ])
                    .to_matchable(),
                    // This case FULL ALL OUTER JOIN
                    Sequence::new(vec![
                        Ref::keyword("FULL").to_matchable(),
                        Ref::keyword("ALL").optional().to_matchable(),
                        Ref::keyword("OUTER").optional().to_matchable(),
                    ])
                    .to_matchable(),
                    // This case ALL FULL OUTER JOIN
                    Sequence::new(vec![
                        Ref::keyword("ALL").optional().to_matchable(),
                        Ref::keyword("FULL").to_matchable(),
                        Ref::keyword("OUTER").optional().to_matchable(),
                    ])
                    .to_matchable(),
                    // This case LEFT [OUTER,ANTI,SEMI,ANY,ASOF] JOIN
                    Sequence::new(vec![
                        Ref::keyword("LEFT").to_matchable(),
                        one_of(vec![
                            Ref::keyword("ANTI").to_matchable(),
                            Ref::keyword("SEMI").to_matchable(),
                            one_of(vec![
                                Ref::keyword("ANY").to_matchable(),
                                Ref::keyword("ALL").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Ref::keyword("ASOF").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Ref::keyword("OUTER").optional().to_matchable(),
                    ])
                    .to_matchable(),
                    // This case [ANTI,SEMI,ANY,ASOF] LEFT JOIN
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("ANTI").to_matchable(),
                            Ref::keyword("SEMI").to_matchable(),
                            one_of(vec![
                                Ref::keyword("ANY").to_matchable(),
                                Ref::keyword("ALL").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Ref::keyword("ASOF").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::keyword("LEFT").to_matchable(),
                    ])
                    .to_matchable(),
                    // This case RIGHT [OUTER,ANTI,SEMI,ANY,ASOF] JOIN
                    Sequence::new(vec![
                        Ref::keyword("RIGHT").to_matchable(),
                        one_of(vec![
                            Ref::keyword("OUTER").to_matchable(),
                            Ref::keyword("ANTI").to_matchable(),
                            Ref::keyword("SEMI").to_matchable(),
                            one_of(vec![
                                Ref::keyword("ANY").to_matchable(),
                                Ref::keyword("ALL").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Ref::keyword("OUTER").optional().to_matchable(),
                    ])
                    .to_matchable(),
                    // This case [OUTER,ANTI,SEMI,ANY] RIGHT JOIN
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("ANTI").to_matchable(),
                            Ref::keyword("SEMI").to_matchable(),
                            one_of(vec![
                                Ref::keyword("ANY").to_matchable(),
                                Ref::keyword("ALL").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::keyword("RIGHT").to_matchable(),
                    ])
                    .to_matchable(),
                    // This case CROSS JOIN
                    Ref::keyword("CROSS").to_matchable(),
                    // This case PASTE JOIN
                    Ref::keyword("PASTE").to_matchable(),
                    // This case ASOF JOIN
                    Ref::keyword("ASOF").to_matchable(),
                    // This case ANY JOIN
                    Ref::keyword("ANY").to_matchable(),
                    // This case ALL JOIN
                    Ref::keyword("ALL").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "LambdaFunctionSegment".into(),
            TypedParser::new(SyntaxKind::Lambda, SyntaxKind::Lambda)
                .to_matchable()
                .into(),
        ),
        (
            "RawDoubleEqualsSegment".into(),
            StringParser::new("==", SyntaxKind::RawComparisonOperator)
                .to_matchable()
                .into(),
        ),
        (
            "RawIsNotDistinctFromSegment".into(),
            StringParser::new("<=>", SyntaxKind::RawComparisonOperator)
                .to_matchable()
                .into(),
        ),
        (
            "IsNotDistinctFromSegment".into(),
            NodeMatcher::new(SyntaxKind::ComparisonOperator, |_| {
                Ref::new("RawIsNotDistinctFromSegment").to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "DoubleEqualsSegment".into(),
            NodeMatcher::new(SyntaxKind::ComparisonOperator, |_| {
                Ref::new("RawDoubleEqualsSegment").to_matchable()
            })
            .to_matchable()
            .into(),
        ),
    ]);

    clickhouse_dialect.add(vec![(
        "BinaryOperatorGrammar".into(),
        one_of(vec![
            Ref::new("ArithmeticBinaryOperatorGrammar").to_matchable(),
            Ref::new("StringBinaryOperatorGrammar").to_matchable(),
            Ref::new("BooleanBinaryOperatorGrammar").to_matchable(),
            Ref::new("ComparisonOperatorGrammar").to_matchable(),
            // Add Lambda Function
            Ref::new("LambdaFunctionSegment").to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.add([
        (
            "JoinLikeClauseGrammar".into(),
            AnyNumberOf::new(vec![Ref::new("ArrayJoinClauseSegment").to_matchable()])
                .config(|this| this.min_times(1))
                .to_matchable()
                .into(),
        ),
        (
            "ArrayJoinClauseTerminatorGrammar".into(),
            one_of(vec![
                Ref::keyword("WHERE").to_matchable(),
                Ref::new("FromClauseTerminatorGrammar").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("LEFT").optional().to_matchable(),
                    Ref::keyword("ARRAY").to_matchable(),
                    Ref::new("JoinKeywordsGrammar").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "InOperatorGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("GLOBAL").optional().to_matchable(),
                Ref::keyword("NOT").optional().to_matchable(),
                Ref::keyword("IN").to_matchable(),
                one_of(vec![
                    Ref::new("FunctionSegment").to_matchable(), // IN tuple(1, 2)
                    Ref::new("ArrayLiteralSegment").to_matchable(), // IN [1, 2]
                    Ref::new("TupleSegment").to_matchable(),    // IN (1, 2)
                    Ref::new("SingleIdentifierGrammar").to_matchable(), // IN TABLE, IN CTE
                    Bracketed::new(vec![
                        Delimited::new(vec![Ref::new("Expression_A_Grammar").to_matchable()])
                            .to_matchable(),
                        Ref::new("SelectableGrammar").to_matchable(),
                    ])
                    .config(|this| this.parse_mode(ParseMode::Greedy))
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
    ]);

    clickhouse_dialect.add([(
        "QualifyClauseSegment".into(),
        NodeMatcher::new(SyntaxKind::QualifyClause, |_| {
            Sequence::new(vec![
                Ref::keyword("QUALIFY").to_matchable(),
                MetaSegment::indent().to_matchable(),
                optionally_bracketed(vec![Ref::new("ExpressionSegment").to_matchable()])
                    .to_matchable(),
                MetaSegment::dedent().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.add([(
        "PreWhereClauseSegment".into(),
        NodeMatcher::new(SyntaxKind::PreWhereClause, |_| {
            Sequence::new(vec![
                Ref::keyword("PREWHERE").to_matchable(),
                // NOTE: The indent here is implicit to allow
                // constructions like:
                //
                //    PREWHERE a
                //        AND b
                //
                // to be valid without forcing an indent between
                // "PREWHERE" and "a".
                MetaSegment::implicit_indent().to_matchable(),
                optionally_bracketed(vec![Ref::new("ExpressionSegment").to_matchable()])
                    .to_matchable(),
                MetaSegment::dedent().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // We need to replace the UnorderedSelectStatementSegment to include PREWHERE
    clickhouse_dialect.replace_grammar(
        "UnorderedSelectStatementSegment",
        ansi_dialect
            .grammar("UnorderedSelectStatementSegment")
            .match_grammar(&ansi_dialect)
            .unwrap()
            .copy(
                Some(vec![
                    Ref::new("PreWhereClauseSegment").optional().to_matchable(),
                ]),
                None,
                Some(Ref::new("WhereClauseSegment").optional().to_matchable()),
                None,
                vec![
                    Ref::new("FormatClauseSegment").to_matchable(),
                    Ref::new("IntoOutfileClauseSegment").to_matchable(),
                    Ref::new("SettingsClauseSegment").to_matchable(),
                ],
                false,
            ),
    );

    clickhouse_dialect.replace_grammar(
        "SetExpressionSegment",
        Sequence::new(vec![
            Ref::new("NonSetSelectableGrammar").to_matchable(),
            AnyNumberOf::new(vec![
                Sequence::new(vec![
                    Ref::new("OrderByClauseSegment").optional().to_matchable(),
                    Ref::new("LimitClauseSegment").optional().to_matchable(),
                    Ref::new("SettingsClauseSegment").optional().to_matchable(),
                    Ref::new("SetOperatorSegment").to_matchable(),
                    Ref::new("NonSetSelectableGrammar").to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.min_times(1))
            .to_matchable(),
            Ref::new("OrderByClauseSegment").optional().to_matchable(),
            Ref::new("LimitClauseSegment").optional().to_matchable(),
            Ref::new("NamedWindowSegment").optional().to_matchable(),
            Ref::new("FormatClauseSegment").optional().to_matchable(),
            Ref::new("SettingsClauseSegment").optional().to_matchable(),
            Ref::new("IntoOutfileClauseSegment")
                .optional()
                .to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "SelectStatementSegment",
        ansi::select_statement()
            .copy(
                Some(vec![
                    Ref::new("PreWhereClauseSegment").optional().to_matchable(),
                ]),
                None,
                Some(Ref::new("WhereClauseSegment").optional().to_matchable()),
                None,
                Vec::new(),
                false,
            )
            .copy(
                Some(vec![
                    Ref::new("FormatClauseSegment").optional().to_matchable(),
                    Ref::new("IntoOutfileClauseSegment")
                        .optional()
                        .to_matchable(),
                    Ref::new("SettingsClauseSegment").optional().to_matchable(),
                ]),
                None,
                None,
                None,
                Vec::new(),
                false,
            )
            .copy(
                Some(vec![
                    Ref::new("QualifyClauseSegment").optional().to_matchable(),
                ]),
                None,
                Some(Ref::new("OrderByClauseSegment").optional().to_matchable()),
                None,
                Vec::new(),
                false,
            ),
    );

    clickhouse_dialect.replace_grammar(
        "GroupByClauseSegment",
        Sequence::new(vec![
            Ref::keyword("GROUP").to_matchable(),
            Ref::keyword("BY").to_matchable(),
            MetaSegment::indent().to_matchable(),
            one_of(vec![
                Ref::keyword("ALL").to_matchable(),
                Ref::new("GroupingSetsClauseSegment").to_matchable(),
                Ref::new("CubeRollupClauseSegment").to_matchable(),
                Delimited::new(vec![
                    one_of(vec![
                        Ref::new("ColumnReferenceSegment").to_matchable(),
                        Ref::new("NumericLiteralSegment").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| {
                    this.terminators =
                        vec![Ref::new("GroupByClauseTerminatorGrammar").to_matchable()];
                })
                .to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("WITH").to_matchable(),
                one_of(vec![
                    Ref::keyword("ROLLUP").to_matchable(),
                    Ref::keyword("CUBE").to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("WITH").to_matchable(),
                Ref::keyword("TOTALS").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            MetaSegment::dedent().to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.add([(
        "WithFillSegment".into(),
        Sequence::new(vec![
            Ref::keyword("WITH").to_matchable(),
            Ref::keyword("FILL").to_matchable(),
            Sequence::new(vec![
                Ref::keyword("FROM").to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("TO").to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("STEP").to_matchable(),
                one_of(vec![
                    Ref::new("NumericLiteralSegment").to_matchable(),
                    Ref::new("IntervalExpressionSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.add([
        (
            "DateTime64ArgumentsSegment".into(),
            NodeMatcher::new(SyntaxKind::BracketedArguments, |_| {
                Bracketed::new(vec![
                    Sequence::new(vec![
                        Ref::new("NumericLiteralSegment").to_matchable(),
                        Sequence::new(vec![
                            Ref::new("CommaSegment").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "DateTimeArgumentsSegment".into(),
            NodeMatcher::new(SyntaxKind::BracketedArguments, |_| {
                Bracketed::new(vec![Ref::new("QuotedLiteralSegment").to_matchable()]).to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "NumericArgumentsSegment".into(),
            NodeMatcher::new(SyntaxKind::BracketedArguments, |_| {
                Bracketed::new(vec![Ref::new("NumericLiteralSegment").to_matchable()])
                    .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "DecimalArgumentsSegment".into(),
            NodeMatcher::new(SyntaxKind::BracketedArguments, |_| {
                Bracketed::new(vec![
                    Sequence::new(vec![
                        Ref::new("NumericLiteralSegment").to_matchable(),
                        Sequence::new(vec![
                            Ref::new("CommaSegment").to_matchable(),
                            Ref::new("NumericLiteralSegment").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "NestedArgumentsSegment".into(),
            NodeMatcher::new(SyntaxKind::BracketedArguments, |_| {
                Bracketed::new(vec![
                    Delimited::new(vec![
                        Sequence::new(vec![
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            Ref::new("DatatypeSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "EnumArgumentsSegment".into(),
            NodeMatcher::new(SyntaxKind::BracketedArguments, |_| {
                Bracketed::new(vec![
                    Delimited::new(vec![
                        Sequence::new(vec![
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                            Ref::new("EqualsSegment").to_matchable(),
                            Ref::new("NumericLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "JSONPathSegment".into(),
            NodeMatcher::new(SyntaxKind::JsonPath, |_| {
                Delimited::new(vec![Ref::new("SingleIdentifierGrammar").to_matchable()])
                    .config(|config| {
                        config.delimiter(Ref::new("DotSegment"));
                        config.allow_gaps = false;
                    })
                    .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "JSONArgumentsSegment".into(),
            NodeMatcher::new(SyntaxKind::BracketedArguments, |_| {
                Bracketed::new(vec![
                    Delimited::new(vec![
                        one_of(vec![
                            Sequence::new(vec![
                                Ref::new("ParameterNameSegment").to_matchable(),
                                Ref::new("EqualsSegment").to_matchable(),
                                Ref::new("NumericLiteralSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("SKIP").to_matchable(),
                                one_of(vec![
                                    Sequence::new(vec![
                                        Ref::keyword("REGEXP").to_matchable(),
                                        Ref::new("QuotedLiteralSegment").to_matchable(),
                                    ])
                                    .to_matchable(),
                                    Ref::new("JSONPathSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::new("JSONPathSegment").to_matchable(),
                                Ref::new("DatatypeSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
    ]);

    clickhouse_dialect.replace_grammar(
        "DatatypeSegment",
        one_of(vec![
            // Nullable(Type)
            Sequence::new(vec![
                StringParser::new("NULLABLE", SyntaxKind::DataTypeIdentifier).to_matchable(),
                Ref::new("BracketedArguments").to_matchable(),
            ])
            .to_matchable(),
            // LowCardinality(Type)
            Sequence::new(vec![
                StringParser::new("LOWCARDINALITY", SyntaxKind::DataTypeIdentifier).to_matchable(),
                Ref::new("BracketedArguments").to_matchable(),
            ])
            .to_matchable(),
            // DateTime64(precision, 'timezone')
            Sequence::new(vec![
                StringParser::new("DATETIME64", SyntaxKind::DataTypeIdentifier).to_matchable(),
                Ref::new("DateTime64ArgumentsSegment")
                    .optional()
                    .to_matchable(),
            ])
            .to_matchable(),
            // DateTime('timezone')
            Sequence::new(vec![
                StringParser::new("DATETIME", SyntaxKind::DataTypeIdentifier).to_matchable(),
                Ref::new("DateTimeArgumentsSegment")
                    .optional()
                    .to_matchable(),
            ])
            .to_matchable(),
            // Time64(precision)
            Sequence::new(vec![
                StringParser::new("TIME64", SyntaxKind::DataTypeIdentifier).to_matchable(),
                Ref::new("NumericArgumentsSegment").to_matchable(),
            ])
            .to_matchable(),
            // FixedString(length)
            Sequence::new(vec![
                StringParser::new("FIXEDSTRING", SyntaxKind::DataTypeIdentifier).to_matchable(),
                Ref::new("NumericArgumentsSegment").to_matchable(),
            ])
            .to_matchable(),
            // Array(Type)
            Sequence::new(vec![
                StringParser::new("ARRAY", SyntaxKind::DataTypeIdentifier).to_matchable(),
                Ref::new("BracketedArguments").to_matchable(),
            ])
            .to_matchable(),
            // Map(KeyType, ValueType)
            Sequence::new(vec![
                StringParser::new("MAP", SyntaxKind::DataTypeIdentifier).to_matchable(),
                Ref::new("BracketedArguments").to_matchable(),
            ])
            .to_matchable(),
            // Nested(name1 Type1, name2 Type2)
            Sequence::new(vec![
                StringParser::new("NESTED", SyntaxKind::DataTypeIdentifier).to_matchable(),
                Ref::new("NestedArgumentsSegment").to_matchable(),
            ])
            .to_matchable(),
            // JSON(max_dynamic_paths=N, path Type, SKIP ...)
            Sequence::new(vec![
                StringParser::new("JSON", SyntaxKind::DataTypeIdentifier).to_matchable(),
                Ref::new("JSONArgumentsSegment").optional().to_matchable(),
            ])
            .to_matchable(),
            // Enum8('val1' = 1, 'val2' = 2)
            Sequence::new(vec![
                one_of(vec![
                    StringParser::new("ENUM8", SyntaxKind::DataTypeIdentifier).to_matchable(),
                    StringParser::new("ENUM16", SyntaxKind::DataTypeIdentifier).to_matchable(),
                ])
                .to_matchable(),
                Ref::new("EnumArgumentsSegment").to_matchable(),
            ])
            .to_matchable(),
            // double args
            Sequence::new(vec![
                one_of(vec![
                    StringParser::new("DECIMAL", SyntaxKind::DataTypeIdentifier).to_matchable(),
                    StringParser::new("NUMERIC", SyntaxKind::DataTypeIdentifier).to_matchable(),
                ])
                .to_matchable(),
                Ref::new("DecimalArgumentsSegment")
                    .optional()
                    .to_matchable(),
            ])
            .to_matchable(),
            // single args
            Sequence::new(vec![
                one_of(vec![
                    StringParser::new("DECIMAL32", SyntaxKind::DataTypeIdentifier).to_matchable(),
                    StringParser::new("DECIMAL64", SyntaxKind::DataTypeIdentifier).to_matchable(),
                    StringParser::new("DECIMAL128", SyntaxKind::DataTypeIdentifier).to_matchable(),
                    StringParser::new("DECIMAL256", SyntaxKind::DataTypeIdentifier).to_matchable(),
                ])
                .to_matchable(),
                Ref::new("NumericArgumentsSegment").to_matchable(),
            ])
            .to_matchable(),
            Ref::new("TupleTypeSegment").to_matchable(),
            Ref::new("DatatypeIdentifierSegment").to_matchable(),
            Ref::new("NumericLiteralSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.add([(
        "TupleTypeSegment".into(),
        NodeMatcher::new(SyntaxKind::StructType, |_| {
            Sequence::new(vec![
                Ref::keyword("TUPLE").to_matchable(),
                Ref::new("TupleTypeSchemaSegment").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.add([(
        "TupleTypeSchemaSegment".into(),
        NodeMatcher::new(SyntaxKind::TupleTypeSchema, |_| {
            Bracketed::new(vec![
                Delimited::new(vec![
                    one_of(vec![
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::new("SingleIdentifierGrammar").to_matchable(),
                                Ref::new("QuotedIdentifierSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("DatatypeSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("DatatypeSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.replace_grammar(
        "BracketedArguments",
        Bracketed::new(vec![
            Delimited::new(vec![Ref::new("DatatypeSegment").to_matchable()])
                .config(|this| this.optional())
                .to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.add([(
        "ArrayJoinClauseElementSegment".into(),
        NodeMatcher::new(SyntaxKind::SelectClauseElement, |_| {
            one_of(vec![
                Ref::new("WildcardExpressionSegment").to_matchable(),
                Sequence::new(vec![
                    Ref::new("BaseExpressionElementGrammar").to_matchable(),
                    Ref::new("AliasExpressionSegment")
                        .exclude(Ref::new("ArrayJoinClauseTerminatorGrammar"))
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.add([(
        "ArrayJoinClauseSegment".into(),
        NodeMatcher::new(SyntaxKind::ArrayJoinClause, |_| {
            Sequence::new(vec![
                Ref::keyword("LEFT").optional().to_matchable(),
                Ref::keyword("ARRAY").to_matchable(),
                Ref::new("JoinKeywordsGrammar").to_matchable(),
                MetaSegment::indent().to_matchable(),
                Delimited::new(vec![
                    Ref::new("ArrayJoinClauseElementSegment").to_matchable(),
                ])
                .to_matchable(),
                MetaSegment::dedent().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.replace_grammar(
        "CTEDefinitionSegment",
        one_of(vec![
            Sequence::new(vec![
                Ref::new("SingleIdentifierGrammar").to_matchable(),
                Ref::new("CTEColumnList").optional().to_matchable(),
                Ref::keyword("AS").to_matchable(),
                Ref::keyword("MATERIALIZED").optional().to_matchable(),
                Bracketed::new(vec![Ref::new("SelectableGrammar").to_matchable()])
                    .config(|this| this.parse_mode(ParseMode::Greedy))
                    .to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::new("ExpressionSegment").to_matchable(),
                Ref::keyword("AS").to_matchable(),
                Ref::new("SingleIdentifierGrammar").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "AliasExpressionSegment",
        Sequence::new(vec![
            MetaSegment::indent().to_matchable(),
            Ref::new("AsAliasOperatorSegment").optional().to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Bracketed::new(vec![Ref::new("SingleIdentifierListSegment").to_matchable()])
                        .config(|this| this.optional())
                        .to_matchable(),
                ])
                .to_matchable(),
                Ref::new("SingleQuotedIdentifierSegment").to_matchable(),
            ])
            .config(|this| {
                this.exclude = one_of(vec![
                    Ref::keyword("LATERAL").to_matchable(),
                    Ref::keyword("WINDOW").to_matchable(),
                    Ref::keyword("KEYS").to_matchable(),
                ])
                .to_matchable()
                .into()
            })
            .to_matchable(),
            MetaSegment::dedent().to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.add([
        (
            "TableEngineFunctionSegment".into(),
            NodeMatcher::new(SyntaxKind::TableEngineFunction, |_| {
                Sequence::new(vec![
                    Ref::new("FunctionNameSegment")
                        .exclude(one_of(vec![
                            Ref::new("DatePartFunctionNameSegment").to_matchable(),
                            Ref::new("ValuesClauseSegment").to_matchable(),
                        ]))
                        .to_matchable(),
                    Ref::new("FunctionContentsSegment")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "OnClusterClauseSegment".into(),
            NodeMatcher::new(SyntaxKind::OnClusterClause, |_| {
                Sequence::new(vec![
                    Ref::keyword("ON").to_matchable(),
                    Ref::keyword("CLUSTER").to_matchable(),
                    one_of(vec![
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                        // Support for placeholders like '{cluster}'
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "TableEngineSegment".into(),
            NodeMatcher::new(SyntaxKind::Engine, |_| {
                Sequence::new(vec![
                    Ref::keyword("ENGINE").to_matchable(),
                    Ref::new("EqualsSegment").optional().to_matchable(),
                    Sequence::new(vec![
                        Ref::new("TableEngineFunctionSegment").to_matchable(),
                        any_set_of(vec![
                            Ref::new("MergeTreesOrderByClauseSegment").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("PARTITION").to_matchable(),
                                Ref::keyword("BY").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("PRIMARY").to_matchable(),
                                Ref::keyword("KEY").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("SAMPLE").to_matchable(),
                                Ref::keyword("BY").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("SettingsClauseSegment").optional().to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "DatabaseEngineFunctionSegment".into(),
            NodeMatcher::new(SyntaxKind::EngineFunction, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("ATOMIC").to_matchable(),
                        Ref::keyword("MYSQL").to_matchable(),
                        Ref::keyword("MATERIALIZEDMYSQL").to_matchable(),
                        Ref::keyword("LAZY").to_matchable(),
                        Ref::keyword("POSTGRESQL").to_matchable(),
                        Ref::keyword("MATERIALIZEDPOSTGRESQL").to_matchable(),
                        Ref::keyword("REPLICATED").to_matchable(),
                        Ref::keyword("SQLITE").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("FunctionContentsSegment")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "DatabaseEngineSegment".into(),
            NodeMatcher::new(SyntaxKind::DatabaseEngine, |_| {
                Sequence::new(vec![
                    Ref::keyword("ENGINE").to_matchable(),
                    Ref::new("EqualsSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::new("DatabaseEngineFunctionSegment").to_matchable(),
                        any_set_of(vec![
                            Ref::new("MergeTreesOrderByClauseSegment").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("PARTITION").to_matchable(),
                                Ref::keyword("BY").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("PRIMARY").to_matchable(),
                                Ref::keyword("KEY").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("SAMPLE").to_matchable(),
                                Ref::keyword("BY").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Ref::new("SettingsClauseSegment").optional().to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ColumnTTLSegment".into(),
            NodeMatcher::new(SyntaxKind::ColumnTtlSegment, |_| {
                Sequence::new(vec![
                    Ref::keyword("TTL").to_matchable(),
                    Ref::new("ExpressionSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "TableTTLSegment".into(),
            NodeMatcher::new(SyntaxKind::TableTtlSegment, |_| {
                Sequence::new(vec![
                    Ref::keyword("TTL").to_matchable(),
                    Delimited::new(vec![
                        Sequence::new(vec![
                            Ref::new("ExpressionSegment").to_matchable(),
                            one_of(vec![
                                Ref::keyword("DELETE").to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("TO").to_matchable(),
                                    Ref::keyword("VOLUME").to_matchable(),
                                    Ref::new("QuotedLiteralSegment").to_matchable(),
                                ])
                                .to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("TO").to_matchable(),
                                    Ref::keyword("DISK").to_matchable(),
                                    Ref::new("QuotedLiteralSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Ref::new("WhereClauseSegment").optional().to_matchable(),
                            Ref::new("GroupByClauseSegment").optional().to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ColumnConstraintSegment".into(),
            NodeMatcher::new(SyntaxKind::ColumnConstraintSegment, |_| {
                any_set_of(vec![
                    Sequence::new(vec![
                        Sequence::new(vec![
                            Ref::keyword("CONSTRAINT").to_matchable(),
                            Ref::new("ObjectReferenceSegment").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        one_of(vec![
                            Sequence::new(vec![
                                Ref::keyword("NOT").optional().to_matchable(),
                                Ref::keyword("NULL").to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("CHECK").to_matchable(),
                                Bracketed::new(vec![Ref::new("ExpressionSegment").to_matchable()])
                                    .to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                one_of(vec![
                                    Ref::keyword("DEFAULT").to_matchable(),
                                    Ref::keyword("MATERIALIZED").to_matchable(),
                                    Ref::keyword("ALIAS").to_matchable(),
                                ])
                                .to_matchable(),
                                one_of(vec![
                                    Ref::new("LiteralGrammar").to_matchable(),
                                    Ref::new("FunctionSegment").to_matchable(),
                                    Ref::new("BareFunctionSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("EPHEMERAL").to_matchable(),
                                one_of(vec![
                                    Ref::new("LiteralGrammar").to_matchable(),
                                    Ref::new("FunctionSegment").to_matchable(),
                                    Ref::new("BareFunctionSegment").to_matchable(),
                                ])
                                .config(|this| this.optional())
                                .to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("PrimaryKeyGrammar").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("CODEC").to_matchable(),
                                Ref::new("FunctionContentsGrammar").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Ref::new("ColumnTTLSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
    ]);

    clickhouse_dialect.replace_grammar(
        "CreateDatabaseStatementSegment",
        Sequence::new(vec![
            Ref::keyword("CREATE").to_matchable(),
            Ref::keyword("DATABASE").to_matchable(),
            Ref::new("IfNotExistsGrammar").optional().to_matchable(),
            Ref::new("DatabaseReferenceSegment").to_matchable(),
            any_set_of(vec![
                Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                Ref::new("DatabaseEngineSegment").optional().to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("COMMENT").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable(),
            AnyNumberOf::new(vec![
                Ref::keyword("TABLE").to_matchable(),
                Ref::keyword("OVERRIDE").to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
                Bracketed::new(vec![
                    Delimited::new(vec![
                        Ref::new("TableConstraintSegment").to_matchable(),
                        Ref::new("ColumnDefinitionSegment").to_matchable(),
                        Ref::new("ColumnConstraintSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
        ])
        .to_matchable(),
    );

    // ClickHouse's CONSTRAINT clause only supports CHECK and ASSUME
    // https://clickhouse.com/docs/en/sql-reference/statements/create/table#constraints
    clickhouse_dialect.replace_grammar(
        "TableConstraintSegment",
        Sequence::new(vec![
            Ref::keyword("CONSTRAINT").to_matchable(),
            Ref::new("ObjectReferenceSegment").to_matchable(),
            one_of(vec![
                Ref::keyword("CHECK").to_matchable(),
                Ref::keyword("ASSUME").to_matchable(),
            ])
            .to_matchable(),
            Ref::new("ExpressionSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    // https://clickhouse.com/docs/sql-reference/statements/rename
    clickhouse_dialect.add([(
        "RenameStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::RenameTableStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("RENAME").to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("TABLE").to_matchable(),
                        Delimited::new(vec![
                            Sequence::new(vec![
                                Ref::new("TableReferenceSegment").to_matchable(),
                                Ref::keyword("TO").to_matchable(),
                                Ref::new("TableReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("DATABASE").to_matchable(),
                        Delimited::new(vec![
                            Sequence::new(vec![
                                Ref::new("DatabaseReferenceSegment").to_matchable(),
                                Ref::keyword("TO").to_matchable(),
                                Ref::new("DatabaseReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("DICTIONARY").to_matchable(),
                        Delimited::new(vec![
                            Sequence::new(vec![
                                Ref::new("ObjectReferenceSegment").to_matchable(),
                                Ref::keyword("TO").to_matchable(),
                                Ref::new("ObjectReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::new("OnClusterClauseSegment").optional().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.replace_grammar(
        "CreateTableStatementSegment",
        one_of(vec![
            // Regular CREATE TABLE statement
            Sequence::new(vec![
                one_of(vec![
                    // CREATE [OR REPLACE] TABLE
                    // https://clickhouse.com/docs/reference/statements/create/table/replace-table#syntax
                    Sequence::new(vec![
                        Ref::keyword("CREATE").to_matchable(),
                        Ref::new("OrReplaceGrammar").optional().to_matchable(),
                        Ref::keyword("TABLE").to_matchable(),
                    ])
                    .to_matchable(),
                    // REPLACE TABLE
                    // https://clickhouse.com/docs/reference/statements/create/table/replace-table#syntax
                    Sequence::new(vec![
                        Ref::keyword("REPLACE").to_matchable(),
                        Ref::keyword("TABLE").to_matchable(),
                    ])
                    .to_matchable(),
                    // CREATE TABLE IF NOT EXISTS
                    Sequence::new(vec![
                        Ref::keyword("CREATE").to_matchable(),
                        Ref::keyword("TABLE").to_matchable(),
                        Ref::new("IfNotExistsGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
                Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                one_of(vec![
                    // CREATE TABLE (...):
                    Sequence::new(vec![
                        Bracketed::new(vec![
                            Delimited::new(vec![
                                one_of(vec![
                                    Ref::new("TableConstraintSegment").to_matchable(),
                                    Ref::new("ColumnDefinitionSegment").to_matchable(),
                                    Ref::new("ColumnConstraintSegment").to_matchable(),
                                    Ref::new("ProjectionDefinitionSegment").to_matchable(),
                                    Ref::new("TableIndexDefinitionSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .config(|this| this.allow_trailing())
                            .to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Ref::new("TableEngineSegment").to_matchable(),
                        // CREATE TABLE (...) AS SELECT:
                        Sequence::new(vec![
                            Ref::keyword("AS").to_matchable(),
                            Ref::new("SelectableGrammar").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    // CREATE TABLE AS other_table:
                    Sequence::new(vec![
                        // https://clickhouse.com/docs/reference/statements/create/table#with-a-schema-and-data-cloned-from-another-table
                        Ref::keyword("CLONE").optional().to_matchable(),
                        Ref::keyword("AS").to_matchable(),
                        Ref::new("TableReferenceSegment").to_matchable(),
                        Ref::new("TableEngineSegment").optional().to_matchable(),
                    ])
                    .to_matchable(),
                    // CREATE TABLE AS table_function():
                    Sequence::new(vec![
                        Ref::keyword("AS").to_matchable(),
                        Ref::new("FunctionSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                any_set_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("COMMENT").to_matchable(),
                        one_of(vec![
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            Ref::new("QuotedIdentifierSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("TableTTLSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::new("TableEndClauseSegment").optional().to_matchable(),
            ])
            .to_matchable(),
            // CREATE TEMPORARY TABLE statement
            Sequence::new(vec![
                one_of(vec![
                    // CREATE [OR REPLACE] TEMPORARY TABLE
                    // https://clickhouse.com/docs/reference/statements/create/table/replace-table#syntax
                    Sequence::new(vec![
                        Ref::keyword("CREATE").to_matchable(),
                        Ref::new("OrReplaceGrammar").optional().to_matchable(),
                        Ref::keyword("TEMPORARY").to_matchable(),
                        Ref::keyword("TABLE").to_matchable(),
                    ])
                    .to_matchable(),
                    // REPLACE TEMPORARY TABLE
                    // https://clickhouse.com/docs/reference/statements/create/table/replace-table#syntax
                    Sequence::new(vec![
                        Ref::keyword("REPLACE").to_matchable(),
                        Ref::keyword("TEMPORARY").to_matchable(),
                        Ref::keyword("TABLE").to_matchable(),
                    ])
                    .to_matchable(),
                    // CREATE TEMPORARY TABLE IF NOT EXISTS
                    Sequence::new(vec![
                        Ref::keyword("CREATE").to_matchable(),
                        Ref::keyword("TEMPORARY").to_matchable(),
                        Ref::keyword("TABLE").to_matchable(),
                        Ref::new("IfNotExistsGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
                one_of(vec![
                    // CREATE TEMPORARY TABLE (...):
                    Sequence::new(vec![
                        Bracketed::new(vec![
                            Delimited::new(vec![
                                one_of(vec![
                                    Ref::new("TableConstraintSegment").to_matchable(),
                                    Ref::new("ColumnDefinitionSegment").to_matchable(),
                                    Ref::new("ColumnConstraintSegment").to_matchable(),
                                    Ref::new("ProjectionDefinitionSegment").to_matchable(),
                                    Ref::new("TableIndexDefinitionSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .config(|this| this.allow_trailing())
                            .to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Ref::new("TableEngineSegment").optional().to_matchable(),
                        // CREATE TEMPORARY TABLE (...) AS SELECT:
                        Sequence::new(vec![
                            Ref::keyword("AS").to_matchable(),
                            Ref::new("SelectableGrammar").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    // CREATE TEMPORARY TABLE AS other_table:
                    Sequence::new(vec![
                        // https://clickhouse.com/docs/reference/statements/create/table#with-a-schema-and-data-cloned-from-another-table
                        Ref::keyword("CLONE").optional().to_matchable(),
                        Ref::keyword("AS").to_matchable(),
                        Ref::new("TableReferenceSegment").to_matchable(),
                        Ref::new("TableEngineSegment").optional().to_matchable(),
                    ])
                    .to_matchable(),
                    // CREATE TEMPORARY TABLE AS table_function():
                    Sequence::new(vec![
                        Ref::keyword("AS").to_matchable(),
                        Ref::new("FunctionSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                any_set_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("COMMENT").to_matchable(),
                        one_of(vec![
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            Ref::new("QuotedIdentifierSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("TableTTLSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::new("TableEndClauseSegment").optional().to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "CreateViewStatementSegment",
        NodeMatcher::new(SyntaxKind::CreateViewStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("CREATE").to_matchable(),
                Ref::new("OrReplaceGrammar").optional().to_matchable(),
                Ref::keyword("VIEW").to_matchable(),
                Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
                Bracketed::new(vec![
                    Delimited::new(vec![Ref::new("SingleIdentifierGrammar").to_matchable()])
                        .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("DEFINER").to_matchable(),
                    Ref::new("EqualsSegment").to_matchable(),
                    one_of(vec![
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                        Ref::keyword("CURRENT_USER").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SQL").to_matchable(),
                    Ref::keyword("SECURITY").to_matchable(),
                    // NOTE: "NONE" is deprecated but still accepted by ClickHouse.
                    one_of(vec![
                        Ref::keyword("DEFINER").to_matchable(),
                        Ref::keyword("INVOKER").to_matchable(),
                        Ref::keyword("NONE").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("AS").to_matchable(),
                Ref::new("SelectableGrammar")
                    .terminators(vec![
                        Sequence::new(vec![
                            Ref::keyword("COMMENT").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                Ref::new("CommentClauseSegment").optional().to_matchable(),
                Ref::new("TableEndClauseSegment").optional().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable(),
    );

    clickhouse_dialect.add([(
        "CreateMaterializedViewStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::CreateMaterializedViewStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("CREATE").to_matchable(),
                Ref::keyword("MATERIALIZED").to_matchable(),
                Ref::keyword("VIEW").to_matchable(),
                Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
                Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("TO").to_matchable(),
                        Ref::new("TableReferenceSegment").to_matchable(),
                        // Add support for column list in TO clause
                        Bracketed::new(vec![
                            Delimited::new(vec![
                                Ref::new("SingleIdentifierGrammar").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Ref::new("TableEngineSegment").optional().to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::new("TableEngineSegment").optional().to_matchable(),
                        // Add support for PARTITION BY clause
                        Sequence::new(vec![
                            Ref::keyword("PARTITION").to_matchable(),
                            Ref::keyword("BY").to_matchable(),
                            Ref::new("ExpressionSegment").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        // Add support for ORDER BY clause
                        Ref::new("MergeTreesOrderByClauseSegment")
                            .optional()
                            .to_matchable(),
                        // Add support for TTL clause
                        Ref::new("TableTTLSegment").optional().to_matchable(),
                        // Add support for SETTINGS clause
                        Ref::new("SettingsClauseSegment").optional().to_matchable(),
                        Ref::keyword("POPULATE").optional().to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("DEFINER").to_matchable(),
                    Ref::new("EqualsSegment").to_matchable(),
                    one_of(vec![
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                        Ref::keyword("CURRENT_USER").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SQL").to_matchable(),
                    Ref::keyword("SECURITY").to_matchable(),
                    // NOTE: "NONE" is deprecated but still accepted by ClickHouse.
                    one_of(vec![
                        Ref::keyword("DEFINER").to_matchable(),
                        Ref::keyword("NONE").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("AS").to_matchable(),
                Ref::new("SelectableGrammar")
                    .terminators(vec![
                        Sequence::new(vec![
                            Ref::keyword("COMMENT").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                Ref::new("CommentClauseSegment").optional().to_matchable(),
                Ref::new("TableEndClauseSegment").optional().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // ClickHouse permits TRUNCATE without TABLE, plus IF EXISTS, ON CLUSTER and SYNC.
    clickhouse_dialect.add([(
        "TruncateStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::TruncateTable, |_| {
            Sequence::new(vec![
                Ref::keyword("TRUNCATE").to_matchable(),
                Ref::keyword("TABLE").optional().to_matchable(),
                Ref::new("IfExistsGrammar").optional().to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
                Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                Ref::keyword("SYNC").optional().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.add([(
        "TruncateDatabaseStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::TruncateDatabase, |_| {
            Sequence::new(vec![
                Ref::keyword("TRUNCATE").to_matchable(),
                Ref::keyword("DATABASE").to_matchable(),
                Ref::new("IfExistsGrammar").optional().to_matchable(),
                Ref::new("DatabaseReferenceSegment").to_matchable(),
                Ref::new("OnClusterClauseSegment").optional().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.add([(
        "TruncateTablesStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::TruncateTables, |_| {
            Sequence::new(vec![
                Ref::keyword("TRUNCATE").to_matchable(),
                Ref::keyword("ALL").optional().to_matchable(),
                Ref::keyword("TABLES").to_matchable(),
                Ref::keyword("FROM").to_matchable(),
                Ref::new("IfExistsGrammar").optional().to_matchable(),
                Ref::new("DatabaseReferenceSegment").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("NOT").optional().to_matchable(),
                    Ref::new("LikeGrammar")
                        .exclude(Ref::keyword("REGEXP"))
                        .to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::new("OnClusterClauseSegment").optional().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.add([
        (
            "ExchangeTablesStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ExchangeTablesStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("EXCHANGE").to_matchable(),
                    Ref::keyword("TABLES").to_matchable(),
                    Delimited::new(vec![
                        Sequence::new(vec![
                            Ref::new("TableReferenceSegment").to_matchable(),
                            Ref::keyword("AND").to_matchable(),
                            Ref::new("TableReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ExchangeDictionariesStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ExchangeDictionariesStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("EXCHANGE").to_matchable(),
                    Ref::keyword("DICTIONARIES").to_matchable(),
                    Delimited::new(vec![
                        Sequence::new(vec![
                            Ref::new("ObjectReferenceSegment").to_matchable(),
                            Ref::keyword("AND").to_matchable(),
                            Ref::new("ObjectReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
    ]);

    clickhouse_dialect.replace_grammar(
        "DropTableStatementSegment",
        Sequence::new(vec![
            Ref::keyword("DROP").to_matchable(),
            Ref::keyword("TEMPORARY").optional().to_matchable(),
            Ref::keyword("TABLE").to_matchable(),
            Ref::new("IfExistsGrammar").optional().to_matchable(),
            Ref::new("TableReferenceSegment").to_matchable(),
            Ref::new("OnClusterClauseSegment").optional().to_matchable(),
            Ref::keyword("SYNC").optional().to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "DropDatabaseStatementSegment",
        Sequence::new(vec![
            Ref::keyword("DROP").to_matchable(),
            Ref::keyword("DATABASE").to_matchable(),
            Ref::new("IfExistsGrammar").optional().to_matchable(),
            Ref::new("DatabaseReferenceSegment").to_matchable(),
            Ref::new("OnClusterClauseSegment").optional().to_matchable(),
            Ref::keyword("SYNC").optional().to_matchable(),
        ])
        .to_matchable(),
    );

    // Support ClickHouse parametric aggregate functions, which use a
    // double-parentheses syntax: `func(params)(args)`.
    // https://clickhouse.com/docs/sql-reference/aggregate-functions/parametric-functions
    clickhouse_dialect.replace_grammar(
        "FunctionContentsSegment",
        one_of(vec![
            // Double parentheses pattern: func(params)(args)
            Sequence::new(vec![
                // The parameter brackets might be empty
                // i.e. `studentTTestOneSample()(...)`.
                Bracketed::new(vec![
                    Ref::new("FunctionContentsGrammar")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable(),
                Bracketed::new(vec![
                    Ref::new("FunctionContentsGrammar")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
            // Standard ANSI single parentheses
            Sequence::new(vec![
                Bracketed::new(vec![
                    Ref::new("FunctionContentsGrammar")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.add([(
        "CreateDictionaryStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::CreateDictionaryStatement, |_| {
            let dictionary_parameters = || {
                Bracketed::new(vec![
                    AnyNumberOf::new(vec![
                        Sequence::new(vec![
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            one_of(vec![
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                                Ref::new("NumericLiteralSegment").to_matchable(),
                                Ref::new("BooleanLiteralGrammar").to_matchable(),
                                Ref::new("NakedIdentifierSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| {
                        this.min_times(1);
                        this.optional();
                    })
                    .to_matchable(),
                ])
                .to_matchable()
            };
            let dictionary_function = || {
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    dictionary_parameters(),
                ])
                .to_matchable()
            };
            let source_clause = Sequence::new(vec![
                Ref::keyword("SOURCE").to_matchable(),
                Bracketed::new(vec![
                    one_of(vec![
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                        Ref::keyword("NULL").to_matchable(),
                    ])
                    .to_matchable(),
                    dictionary_parameters(),
                ])
                .to_matchable(),
            ])
            .to_matchable();
            let layout_clause = Sequence::new(vec![
                Ref::keyword("LAYOUT").to_matchable(),
                Bracketed::new(vec![dictionary_function()]).to_matchable(),
            ])
            .to_matchable();
            let lifetime_clause = Sequence::new(vec![
                Ref::keyword("LIFETIME").to_matchable(),
                Bracketed::new(vec![
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("MIN").to_matchable(),
                            Ref::new("NumericLiteralSegment").to_matchable(),
                            Ref::keyword("MAX").to_matchable(),
                            Ref::new("NumericLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("NumericLiteralSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable();
            let range_clause = Sequence::new(vec![
                Ref::keyword("RANGE").to_matchable(),
                Bracketed::new(vec![
                    Ref::keyword("MIN").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::keyword("MAX").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable();
            let settings_clause = Sequence::new(vec![
                Ref::keyword("SETTINGS").to_matchable(),
                Bracketed::new(vec![
                    Delimited::new(vec![
                        Sequence::new(vec![
                            Ref::new("NakedIdentifierSegment").to_matchable(),
                            Ref::new("EqualsSegment").to_matchable(),
                            one_of(vec![
                                Ref::new("NakedIdentifierSegment").to_matchable(),
                                Ref::new("NumericLiteralSegment").to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                                Ref::new("BooleanLiteralGrammar").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable();
            let dictionary_clauses = |with_range: bool, with_settings: bool| {
                let mut clauses = vec![
                    source_clause.clone(),
                    layout_clause.clone(),
                    lifetime_clause.clone(),
                ];
                if with_range {
                    clauses.push(range_clause.clone());
                }
                if with_settings {
                    clauses.push(settings_clause.clone());
                }
                let count = clauses.len();
                any_set_of(clauses)
                    .config(|this| this.min_times(count))
                    .to_matchable()
            };
            Sequence::new(vec![
                Ref::keyword("CREATE").to_matchable(),
                Ref::new("OrReplaceGrammar").optional().to_matchable(),
                Ref::keyword("DICTIONARY").to_matchable(),
                Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
                Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                Bracketed::new(vec![
                    Delimited::new(vec![
                        Sequence::new(vec![
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            Ref::new("DatatypeSegment").to_matchable(),
                            Sequence::new(vec![
                                one_of(vec![
                                    Ref::keyword("DEFAULT").to_matchable(),
                                    Ref::keyword("EXPRESSION").to_matchable(),
                                ])
                                .to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            any_set_of(vec![
                                Ref::keyword("IS_OBJECT_ID").to_matchable(),
                                Ref::keyword("HIERARCHICAL").to_matchable(),
                                Ref::keyword("INJECTIVE").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("PRIMARY").to_matchable(),
                Ref::keyword("KEY").to_matchable(),
                optionally_bracketed(vec![
                    Delimited::new(vec![Ref::new("SingleIdentifierGrammar").to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable(),
                one_of(vec![
                    dictionary_clauses(false, false),
                    dictionary_clauses(true, false),
                    dictionary_clauses(false, true),
                    dictionary_clauses(true, true),
                ])
                .to_matchable(),
                Ref::new("CommentClauseSegment").optional().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.add([(
        "DropDictionaryStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::DropDictionaryStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("DROP").to_matchable(),
                Ref::keyword("DICTIONARY").to_matchable(),
                Ref::new("IfExistsGrammar").optional().to_matchable(),
                Ref::new("SingleIdentifierGrammar").to_matchable(),
                Ref::keyword("SYNC").optional().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.replace_grammar(
        "DropUserStatementSegment",
        Sequence::new(vec![
            Ref::keyword("DROP").to_matchable(),
            Ref::keyword("USER").to_matchable(),
            Ref::new("IfExistsGrammar").optional().to_matchable(),
            Ref::new("SingleIdentifierGrammar").to_matchable(),
            Ref::new("OnClusterClauseSegment").optional().to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "CreateUserStatementSegment",
        Sequence::new(vec![
            Ref::keyword("CREATE").to_matchable(),
            Ref::keyword("USER").to_matchable(),
            Ref::new("IfNotExistsGrammar").optional().to_matchable(),
            Ref::new("SingleIdentifierGrammar").to_matchable(),
            Ref::new("OnClusterClauseSegment").optional().to_matchable(),
            Sequence::new(vec![
                Ref::keyword("IDENTIFIED").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("WITH").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("BY").to_matchable(),
                Ref::new("QuotedLiteralSegment").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "DropRoleStatementSegment",
        Sequence::new(vec![
            Ref::keyword("DROP").to_matchable(),
            Ref::keyword("ROLE").to_matchable(),
            Ref::new("IfExistsGrammar").optional().to_matchable(),
            Ref::new("SingleIdentifierGrammar").to_matchable(),
            Ref::new("OnClusterClauseSegment").optional().to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.add([
        (
            "DropQuotaStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::DropQuotaStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    Ref::keyword("QUOTA").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "DropSettingProfileStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::DropSettingProfileStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    Delimited::new(vec![Ref::new("NakedIdentifierSegment").to_matchable()])
                        .config(|this| this.min_delimiters = 0)
                        .to_matchable(),
                    Ref::keyword("PROFILE").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
    ]);

    clickhouse_dialect.replace_grammar(
        "DropViewStatementSegment",
        Sequence::new(vec![
            Ref::keyword("DROP").to_matchable(),
            Ref::keyword("VIEW").to_matchable(),
            Ref::new("IfExistsGrammar").optional().to_matchable(),
            Ref::new("TableReferenceSegment").to_matchable(),
            Ref::new("OnClusterClauseSegment").optional().to_matchable(),
            Ref::keyword("SYNC").optional().to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "DropFunctionStatementSegment",
        Sequence::new(vec![
            Ref::keyword("DROP").to_matchable(),
            Ref::keyword("FUNCTION").to_matchable(),
            Ref::new("IfExistsGrammar").optional().to_matchable(),
            Ref::new("SingleIdentifierGrammar").to_matchable(),
            Ref::new("OnClusterClauseSegment").optional().to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.add([
        (
            "SystemMergesSegment".into(),
            NodeMatcher::new(SyntaxKind::SystemMergesSegment, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("START").to_matchable(),
                        Ref::keyword("STOP").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("MERGES").to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("ON").to_matchable(),
                            Ref::keyword("VOLUME").to_matchable(),
                            Ref::new("ObjectReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("TableReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SystemTTLMergesSegment".into(),
            NodeMatcher::new(SyntaxKind::SystemTtlMergesSegment, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("START").to_matchable(),
                        Ref::keyword("STOP").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("TTL").to_matchable(),
                    Ref::keyword("MERGES").to_matchable(),
                    Ref::new("TableReferenceSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SystemMovesSegment".into(),
            NodeMatcher::new(SyntaxKind::SystemMovesSegment, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("START").to_matchable(),
                        Ref::keyword("STOP").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("MOVES").to_matchable(),
                    Ref::new("TableReferenceSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SystemReplicaSegment".into(),
            NodeMatcher::new(SyntaxKind::SystemReplicaSegment, |_| {
                one_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("SYNC").to_matchable(),
                        Ref::keyword("REPLICA").to_matchable(),
                        Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                        Ref::new("TableReferenceSegment").to_matchable(),
                        Ref::keyword("STRICT").optional().to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("DROP").to_matchable(),
                        Ref::keyword("REPLICA").to_matchable(),
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("FROM").to_matchable(),
                            one_of(vec![
                                Sequence::new(vec![
                                    Ref::keyword("DATABASE").to_matchable(),
                                    Ref::new("ObjectReferenceSegment").to_matchable(),
                                ])
                                .to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("TABLE").to_matchable(),
                                    Ref::new("TableReferenceSegment").to_matchable(),
                                ])
                                .to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("ZKPATH").to_matchable(),
                                    Ref::new("PathSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("RESTART").to_matchable(),
                        Ref::keyword("REPLICA").to_matchable(),
                        Ref::new("TableReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("RESTORE").to_matchable(),
                        Ref::keyword("REPLICA").to_matchable(),
                        Ref::new("TableReferenceSegment").to_matchable(),
                        Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SystemFilesystemSegment".into(),
            NodeMatcher::new(SyntaxKind::SystemFilesystemSegment, |_| {
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    Ref::keyword("FILESYSTEM").to_matchable(),
                    Ref::keyword("CACHE").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SystemReplicatedSegment".into(),
            NodeMatcher::new(SyntaxKind::SystemReplicatedSegment, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("START").to_matchable(),
                        Ref::keyword("STOP").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("REPLICATED").to_matchable(),
                    Ref::keyword("SENDS").to_matchable(),
                    Ref::new("TableReferenceSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SystemReplicationSegment".into(),
            NodeMatcher::new(SyntaxKind::SystemReplicationSegment, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("START").to_matchable(),
                        Ref::keyword("STOP").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("REPLICATION").to_matchable(),
                    Ref::keyword("QUEUES").to_matchable(),
                    Ref::new("TableReferenceSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SystemFetchesSegment".into(),
            NodeMatcher::new(SyntaxKind::SystemFetchesSegment, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("START").to_matchable(),
                        Ref::keyword("STOP").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("FETCHES").to_matchable(),
                    Ref::new("TableReferenceSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SystemDistributedSegment".into(),
            NodeMatcher::new(SyntaxKind::SystemDistributedSegment, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("START").to_matchable(),
                                Ref::keyword("STOP").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::keyword("DISTRIBUTED").to_matchable(),
                            Ref::keyword("SENDS").to_matchable(),
                            Ref::new("TableReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("FLUSH").to_matchable(),
                            Ref::keyword("DISTRIBUTED").to_matchable(),
                            Ref::new("TableReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SystemModelSegment".into(),
            NodeMatcher::new(SyntaxKind::SystemModelSegment, |_| {
                Sequence::new(vec![
                    Ref::keyword("RELOAD").to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("MODELS").to_matchable(),
                            Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("MODEL").to_matchable(),
                            any_set_of(vec![
                                Ref::new("OnClusterClauseSegment").optional().to_matchable(),
                                Ref::new("PathSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SystemFileSegment".into(),
            NodeMatcher::new(SyntaxKind::SystemFileSegment, |_| {
                Sequence::new(vec![
                    Ref::keyword("SYNC").to_matchable(),
                    Ref::keyword("FILE").to_matchable(),
                    Ref::keyword("CACHE").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SystemUnfreezeSegment".into(),
            NodeMatcher::new(SyntaxKind::SystemUnfreezeSegment, |_| {
                Sequence::new(vec![
                    Ref::keyword("UNFREEZE").to_matchable(),
                    Ref::keyword("WITH").to_matchable(),
                    Ref::keyword("NAME").to_matchable(),
                    Ref::new("ObjectReferenceSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SystemStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::SystemStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("SYSTEM").to_matchable(),
                    one_of(vec![
                        Ref::new("SystemMergesSegment").to_matchable(),
                        Ref::new("SystemTTLMergesSegment").to_matchable(),
                        Ref::new("SystemMovesSegment").to_matchable(),
                        Ref::new("SystemReplicaSegment").to_matchable(),
                        Ref::new("SystemReplicatedSegment").to_matchable(),
                        Ref::new("SystemReplicationSegment").to_matchable(),
                        Ref::new("SystemFetchesSegment").to_matchable(),
                        Ref::new("SystemDistributedSegment").to_matchable(),
                        Ref::new("SystemFileSegment").to_matchable(),
                        Ref::new("SystemFilesystemSegment").to_matchable(),
                        Ref::new("SystemUnfreezeSegment").to_matchable(),
                        Ref::new("SystemModelSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
    ]);

    clickhouse_dialect.add([
        (
            // A projection body, can either be a query or an index.
            "ProjectionBodySegment".into(),
            NodeMatcher::new(SyntaxKind::ProjectionBody, |_| {
                one_of(vec![
                    Bracketed::new(vec![
                        // Projection queries permit common scalar expressions.
                        Sequence::new(vec![
                            Ref::keyword("WITH").to_matchable(),
                            Delimited::new(vec![
                                Sequence::new(vec![
                                    Ref::new("ExpressionSegment").to_matchable(),
                                    Ref::keyword("AS").to_matchable(),
                                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Ref::new("SelectClauseSegment").to_matchable(),
                        Ref::new("WhereClauseSegment").optional().to_matchable(),
                        one_of(vec![
                            Ref::new("OrderByClauseSegment").to_matchable(),
                            Ref::new("GroupByClauseSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("INDEX").to_matchable(),
                        one_of(vec![
                            Ref::new("ColumnReferenceSegment").to_matchable(),
                            Ref::new("ExpressionSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::keyword("TYPE").to_matchable(),
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            // `INDEX name expr TYPE type [GRANULARITY n]`
            "TableIndexDefinitionSegment".into(),
            NodeMatcher::new(SyntaxKind::IndexDefinition, |_| {
                Sequence::new(vec![
                    Ref::keyword("INDEX").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("ExpressionSegment").to_matchable(),
                    Ref::keyword("TYPE").to_matchable(),
                    one_of(vec![
                        Ref::new("FunctionSegment").to_matchable(),
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("GRANULARITY").to_matchable(),
                        RegexParser::new("[0-9]+", SyntaxKind::NumericLiteral).to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "AlterTableAddIndexDefinitionStatement".into(),
            NodeMatcher::new(SyntaxKind::IndexDefinition, |dialect| {
                dialect
                    .grammar("TableIndexDefinitionSegment")
                    .match_grammar(dialect)
                    .unwrap()
                    .copy(
                        Some(vec![
                            Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                        ]),
                        None,
                        Some(Ref::new("SingleIdentifierGrammar").to_matchable()),
                        None,
                        Vec::new(),
                        false,
                    )
                    .copy(
                        Some(vec![
                            Ref::new("PositionalPlacementGrammar")
                                .optional()
                                .to_matchable(),
                        ]),
                        None,
                        None,
                        None,
                        Vec::new(),
                        false,
                    )
            })
            .to_matchable()
            .into(),
        ),
        (
            "ProjectionDefinitionSegment".into(),
            NodeMatcher::new(SyntaxKind::ProjectionDefinition, |_| {
                Sequence::new(vec![
                    Ref::keyword("PROJECTION").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("ProjectionBodySegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("WITH").to_matchable(),
                        Ref::new("ProjectionDefinitionStatementSettingsClauseSegment")
                            .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "AlterTableAddProjectionDefinitionStatement".into(),
            NodeMatcher::new(SyntaxKind::ProjectionDefinition, |dialect| {
                dialect
                    .grammar("ProjectionDefinitionSegment")
                    .match_grammar(dialect)
                    .unwrap()
                    .copy(
                        Some(vec![
                            Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                        ]),
                        None,
                        Some(Ref::new("SingleIdentifierGrammar").to_matchable()),
                        None,
                        Vec::new(),
                        false,
                    )
                    .copy(
                        Some(vec![
                            Ref::new("PositionalPlacementGrammar")
                                .optional()
                                .to_matchable(),
                        ]),
                        None,
                        None,
                        None,
                        Vec::new(),
                        false,
                    )
            })
            .to_matchable()
            .into(),
        ),
        (
            "AlterTableModifyProjectionDefinitionStatement".into(),
            NodeMatcher::new(SyntaxKind::ProjectionDefinition, |dialect| {
                dialect
                    .grammar("ProjectionDefinitionSegment")
                    .match_grammar(dialect)
                    .unwrap()
                    .copy(
                        Some(vec![Ref::new("IfExistsGrammar").optional().to_matchable()]),
                        None,
                        Some(Ref::new("SingleIdentifierGrammar").to_matchable()),
                        None,
                        Vec::new(),
                        false,
                    )
            })
            .to_matchable()
            .into(),
        ),
        (
            "ProjectionDefinitionStatementSettingsClauseSegment".into(),
            NodeMatcher::new(SyntaxKind::SettingsClause, |dialect| {
                Sequence::new(vec![
                    Ref::keyword("SETTINGS").to_matchable(),
                    Bracketed::new(vec![
                        dialect
                            .grammar("SettingsClauseSegment")
                            .match_grammar(dialect)
                            .unwrap()
                            .copy(
                                None,
                                None,
                                None,
                                Some(vec![Ref::keyword("SETTINGS").to_matchable()]),
                                Vec::new(),
                                false,
                            ),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            // A helper projection definition used in CREATE HYPOTHETICAL PROJECTION.
            "ProjectionDefinitionCreateHypotheticalProjectionSegment".into(),
            NodeMatcher::new(SyntaxKind::ProjectionDefinition, |dialect| {
                dialect
                    .grammar("ProjectionDefinitionSegment")
                    .match_grammar(dialect)
                    .unwrap()
                    .copy(
                        Some(vec![
                            Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                        ]),
                        None,
                        Some(Ref::new("SingleIdentifierGrammar").to_matchable()),
                        None,
                        Vec::new(),
                        false,
                    )
                    .copy(
                        Some(vec![
                            Sequence::new(vec![
                                Ref::keyword("ON").to_matchable(),
                                Ref::new("TableReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ]),
                        None,
                        Some(Ref::new("ProjectionBodySegment").to_matchable()),
                        None,
                        Vec::new(),
                        false,
                    )
            })
            .to_matchable()
            .into(),
        ),
        (
            // A `CREATE HYPOTHETICAL PROJECTION` statement for ClickHouse.
            // https://clickhouse.com/docs/reference/statements/hypothetical-projection#create-hypothetical-projection
            "CreateHypotheticalProjectionStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::CreateHypotheticalProjectionStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("CREATE").to_matchable(),
                    Ref::keyword("HYPOTHETICAL").to_matchable(),
                    Ref::new("ProjectionDefinitionCreateHypotheticalProjectionSegment")
                        .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            // A `DROP HYPOTHETICAL PROJECTION` statement for ClickHouse.
            // https://clickhouse.com/docs/reference/statements/hypothetical-projection#drop-hypothetical-projection
            "DropHypotheticalProjectionStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::DropHypotheticalProjectionStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    Ref::keyword("HYPOTHETICAL").to_matchable(),
                    Ref::keyword("PROJECTION").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::keyword("ON").to_matchable(),
                    Ref::new("TableReferenceSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            // A `DROP ALL HYPOTHETICAL PROJECTIONS` statement for ClickHouse.
            // https://clickhouse.com/docs/reference/statements/hypothetical-projection#drop-all-hypothetical-projections
            "DropAllHypotheticalProjectionsStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::DropAllHypotheticalProjectionsStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    Ref::keyword("ALL").to_matchable(),
                    Ref::keyword("HYPOTHETICAL").to_matchable(),
                    Ref::keyword("PROJECTIONS").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
    ]);

    // https://clickhouse.com/docs/sql-reference/statements/alter
    clickhouse_dialect.replace_grammar(
        "AlterTableStatementSegment",
        Sequence::new(vec![
            Ref::keyword("ALTER").to_matchable(),
            Ref::keyword("TABLE").to_matchable(),
            Ref::new("IfExistsGrammar").optional().to_matchable(),
            Ref::new("TableReferenceSegment").to_matchable(),
            Ref::new("OnClusterClauseSegment").optional().to_matchable(),
            one_of(vec![
                // ALTER TABLE ... DROP COLUMN [IF EXISTS] name
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    Ref::keyword("COLUMN").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... ADD COLUMN [IF NOT EXISTS] name [type]
                Sequence::new(vec![
                    Ref::keyword("ADD").to_matchable(),
                    Ref::keyword("COLUMN").to_matchable(),
                    Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    one_of(vec![
                        // Regular column with type
                        Sequence::new(vec![
                            Ref::new("DatatypeSegment").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("DEFAULT").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("MATERIALIZED").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("CODEC").to_matchable(),
                                Bracketed::new(vec![
                                    Delimited::new(vec![
                                        one_of(vec![
                                            Ref::new("FunctionSegment").to_matchable(),
                                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                                        ])
                                        .to_matchable(),
                                    ])
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        // Alias column with type
                        Sequence::new(vec![
                            Ref::new("DatatypeSegment").to_matchable(),
                            Ref::keyword("ALIAS").to_matchable(),
                            Ref::new("ExpressionSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        // Alias column without type
                        Sequence::new(vec![
                            Ref::keyword("ALIAS").to_matchable(),
                            Ref::new("ExpressionSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        // Default could also be used without type
                        Sequence::new(vec![
                            Ref::keyword("DEFAULT").to_matchable(),
                            Ref::new("ExpressionSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        // Materialized could also be used without type
                        Sequence::new(vec![
                            Ref::keyword("MATERIALIZED").to_matchable(),
                            Ref::new("ExpressionSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Ref::new("PositionalPlacementGrammar")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... ADD ALIAS name FOR column_name
                Sequence::new(vec![
                    Ref::keyword("ADD").to_matchable(),
                    Ref::keyword("ALIAS").to_matchable(),
                    Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::keyword("FOR").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... RENAME COLUMN [IF EXISTS] name to new_name
                Sequence::new(vec![
                    Ref::keyword("RENAME").to_matchable(),
                    Ref::keyword("COLUMN").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::keyword("TO").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... COMMENT COLUMN [IF EXISTS] name 'Text comment'
                Sequence::new(vec![
                    Ref::keyword("COMMENT").to_matchable(),
                    Ref::keyword("COLUMN").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... COMMENT 'Text comment'
                Sequence::new(vec![
                    Ref::keyword("COMMENT").to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... MODIFY COMMENT 'Text comment'
                Sequence::new(vec![
                    Ref::keyword("MODIFY").to_matchable(),
                    Ref::keyword("COMMENT").to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... MODIFY COLUMN [IF EXISTS] name [TYPE] [type]
                Sequence::new(vec![
                    Ref::keyword("MODIFY").to_matchable(),
                    Ref::keyword("COLUMN").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    one_of(vec![
                        // Type modification with explicit TYPE keyword
                        Sequence::new(vec![
                            Ref::keyword("TYPE").to_matchable(),
                            Ref::new("DatatypeSegment").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("DEFAULT").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("MATERIALIZED").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("CODEC").to_matchable(),
                                Bracketed::new(vec![
                                    Delimited::new(vec![
                                        one_of(vec![
                                            Ref::new("FunctionSegment").to_matchable(),
                                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                                        ])
                                        .to_matchable(),
                                    ])
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        // Type modification without TYPE keyword
                        Sequence::new(vec![
                            Ref::new("DatatypeSegment").optional().to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("DEFAULT").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("MATERIALIZED").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("ALIAS").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("CODEC").to_matchable(),
                                Bracketed::new(vec![
                                    Delimited::new(vec![
                                        one_of(vec![
                                            Ref::new("FunctionSegment").to_matchable(),
                                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                                        ])
                                        .to_matchable(),
                                    ])
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        // Alias modification
                        Sequence::new(vec![
                            Ref::keyword("ALIAS").to_matchable(),
                            Ref::new("ExpressionSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        // Remove alias
                        Sequence::new(vec![
                            Ref::keyword("REMOVE").to_matchable(),
                            Ref::new("ALIAS").to_matchable(),
                        ])
                        .to_matchable(),
                        // Remove property
                        Sequence::new(vec![
                            Ref::keyword("REMOVE").to_matchable(),
                            one_of(vec![
                                Ref::keyword("ALIAS").to_matchable(),
                                Ref::keyword("DEFAULT").to_matchable(),
                                Ref::keyword("MATERIALIZED").to_matchable(),
                                Ref::keyword("CODEC").to_matchable(),
                                Ref::keyword("COMMENT").to_matchable(),
                                Ref::keyword("TTL").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        // Modify setting
                        Sequence::new(vec![
                            Ref::keyword("MODIFY").to_matchable(),
                            Ref::keyword("SETTING").to_matchable(),
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            Ref::new("EqualsSegment").to_matchable(),
                            Ref::new("LiteralGrammar").to_matchable(),
                        ])
                        .to_matchable(),
                        // Reset setting
                        Sequence::new(vec![
                            Ref::keyword("RESET").to_matchable(),
                            Ref::keyword("SETTING").to_matchable(),
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Ref::new("PositionalPlacementGrammar")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... ALTER COLUMN name [TYPE] [type]
                Sequence::new(vec![
                    Ref::keyword("ALTER").to_matchable(),
                    Ref::keyword("COLUMN").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    one_of(vec![
                        // With TYPE keyword
                        Sequence::new(vec![
                            Ref::keyword("TYPE").to_matchable(),
                            Ref::new("DatatypeSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("DatatypeSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    // Without TYPE keyword
                    Ref::new("PositionalPlacementGrammar")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... REMOVE TTL
                Sequence::new(vec![
                    Ref::keyword("REMOVE").to_matchable(),
                    Ref::keyword("TTL").to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... MODIFY TTL expression
                Sequence::new(vec![
                    Ref::keyword("MODIFY").to_matchable(),
                    Ref::keyword("TTL").to_matchable(),
                    Ref::new("ExpressionSegment").to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... MODIFY QUERY select_statement
                Sequence::new(vec![
                    Ref::keyword("MODIFY").to_matchable(),
                    Ref::keyword("QUERY").to_matchable(),
                    Ref::new("SelectStatementSegment").to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... MATERIALIZE COLUMN col
                Sequence::new(vec![
                    Ref::keyword("MATERIALIZE").to_matchable(),
                    Ref::keyword("COLUMN").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("IN").to_matchable(),
                            Ref::keyword("PARTITION").to_matchable(),
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("IN").to_matchable(),
                            Ref::keyword("PARTITION").to_matchable(),
                            Ref::keyword("ID").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... DROP PARTITION|PART partition_expr
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    one_of(vec![
                        Ref::keyword("PARTITION").to_matchable(),
                        Ref::keyword("PART").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... REPLACE PARTITION partition_expr FROM table1
                Sequence::new(vec![
                    Ref::keyword("REPLACE").to_matchable(),
                    Ref::keyword("PARTITION").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::keyword("FROM").to_matchable(),
                    Ref::new("TableReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... UPDATE column = expr [, column = expr ...] WHERE condition
                Sequence::new(vec![
                    Ref::keyword("UPDATE").to_matchable(),
                    Delimited::new(vec![
                        Sequence::new(vec![
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            Ref::new("EqualsSegment").to_matchable(),
                            Ref::new("ExpressionSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("WhereClauseSegment").to_matchable(),
                ])
                .to_matchable(),
                // ALTER TABLE ... DELETE WHERE condition
                Sequence::new(vec![
                    Ref::keyword("DELETE").to_matchable(),
                    Ref::new("WhereClauseSegment").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ADD").to_matchable(),
                    one_of(vec![
                        Ref::new("AlterTableAddProjectionDefinitionStatement").to_matchable(),
                        Ref::new("AlterTableAddIndexDefinitionStatement").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    Ref::keyword("INDEX").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("MODIFY").to_matchable(),
                    Ref::new("AlterTableModifyProjectionDefinitionStatement").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    Ref::keyword("PROJECTION").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("MATERIALIZE").to_matchable(),
                        Ref::keyword("CLEAR").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("PROJECTION").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("IN").to_matchable(),
                        Ref::keyword("PARTITION").to_matchable(),
                        Ref::new("PartitionExpressionGrammar").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
            Ref::new("SettingsClauseSegment").optional().to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "StatementSegment",
        ansi::statement_segment().copy(
            Some(vec![
                Ref::new("CreateMaterializedViewStatementSegment").to_matchable(),
                Ref::new("CreateDictionaryStatementSegment").to_matchable(),
                Ref::new("DropDictionaryStatementSegment").to_matchable(),
                Ref::new("DropQuotaStatementSegment").to_matchable(),
                Ref::new("DropSettingProfileStatementSegment").to_matchable(),
                Ref::new("SystemStatementSegment").to_matchable(),
                Ref::new("RenameStatementSegment").to_matchable(),
                Ref::new("AlterTableStatementSegment").to_matchable(),
                Ref::new("ExchangeTablesStatementSegment").to_matchable(),
                Ref::new("ExchangeDictionariesStatementSegment").to_matchable(),
                Ref::new("TruncateDatabaseStatementSegment").to_matchable(),
                Ref::new("TruncateTablesStatementSegment").to_matchable(),
                Ref::new("CreateHypotheticalProjectionStatementSegment").to_matchable(),
                Ref::new("DropHypotheticalProjectionStatementSegment").to_matchable(),
                Ref::new("DropAllHypotheticalProjectionsStatementSegment").to_matchable(),
            ]),
            None,
            None,
            None,
            Vec::new(),
            false,
        ),
    );

    clickhouse_dialect.add([(
        "LimitClauseComponentSegment".into(),
        optionally_bracketed(vec![
            one_of(vec![
                Ref::new("NumericLiteralSegment").to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    clickhouse_dialect.replace_grammar(
        "LimitClauseSegment",
        Sequence::new(vec![
            Ref::keyword("LIMIT").to_matchable(),
            MetaSegment::indent().to_matchable(),
            Sequence::new(vec![
                Ref::new("LimitClauseComponentSegment").to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("OFFSET").to_matchable(),
                        Ref::new("LimitClauseComponentSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        // LIMIT 1,2 only accepts constants
                        // and can't be bracketed like that LIMIT (1, 2)
                        // but can be bracketed like that LIMIT (1), (2)
                        Ref::new("CommaSegment").to_matchable(),
                        Ref::new("LimitClauseComponentSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("BY").to_matchable(),
                    one_of(vec![
                        Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                        Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()])
                            .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable(),
            MetaSegment::dedent().to_matchable(),
        ])
        .to_matchable(),
    );

    // https://clickhouse.com/docs/sql-reference/data-types/special-data-types/interval
    // https://clickhouse.com/docs/sql-reference/operators#interval
    clickhouse_dialect.replace_grammar(
        "IntervalExpressionSegment",
        Sequence::new(vec![
            Ref::keyword("INTERVAL").to_matchable(),
            one_of(vec![
                // The Numeric Version
                Sequence::new(vec![
                    Ref::new("NumericLiteralSegment").to_matchable(),
                    Ref::new("DatetimeUnitSegment").to_matchable(),
                ])
                .to_matchable(),
                // The String version
                Ref::new("QuotedLiteralSegment").to_matchable(),
                // Combine version
                Sequence::new(vec![
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    Ref::new("DatetimeUnitSegment").to_matchable(),
                ])
                .to_matchable(),
                // With expression as value
                Sequence::new(vec![
                    Ref::new("ExpressionSegment").to_matchable(),
                    Ref::new("DatetimeUnitSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.replace_grammar(
        "ColumnDefinitionSegment",
        Sequence::new(vec![
            one_of(vec![
                Ref::new("SingleIdentifierGrammar").to_matchable(),
                Ref::new("QuotedIdentifierSegment").to_matchable(),
            ])
            .to_matchable(),
            Ref::new("DatatypeSegment").to_matchable(),
            AnyNumberOf::new(vec![
                one_of(vec![
                    // DEFAULT expression
                    Sequence::new(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
                        one_of(vec![
                            Ref::new("LiteralGrammar").to_matchable(),
                            Ref::new("FunctionSegment").to_matchable(),
                            Ref::new("ExpressionSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    // ALIAS expression
                    Sequence::new(vec![
                        Ref::keyword("ALIAS").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    // MATERIALIZED expression
                    Sequence::new(vec![
                        Ref::keyword("MATERIALIZED").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    // CODEC(...)
                    Sequence::new(vec![
                        Ref::keyword("CODEC").to_matchable(),
                        Bracketed::new(vec![
                            Delimited::new(vec![
                                Ref::new("FunctionSegment").to_matchable(),
                                Ref::new("SingleIdentifierGrammar").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    // COMMENT 'text'
                    Sequence::new(vec![
                        Ref::keyword("COMMENT").to_matchable(),
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    // Column constraint
                    Ref::new("ColumnConstraintSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
        ])
        .to_matchable(),
    );

    clickhouse_dialect.expand();
    clickhouse_dialect
}
