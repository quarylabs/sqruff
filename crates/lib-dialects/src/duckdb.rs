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
use sqruff_lib_core::parser::grammar::{Nothing, Ref};
use sqruff_lib_core::parser::lexer::Matcher;
use sqruff_lib_core::parser::matchable::MatchableTrait;
use sqruff_lib_core::parser::node_matcher::NodeMatcher;
use sqruff_lib_core::parser::parsers::{RegexParser, StringParser, TypedParser};
use sqruff_lib_core::parser::segments::meta::MetaSegment;
use sqruff_lib_core::parser::types::ParseMode;

use crate::{ansi, postgres};
use sqruff_lib_core::dialects::init::DialectConfig;
use sqruff_lib_core::value::Value;

sqruff_lib_core::dialect_config!(DuckDBDialectConfig {});

pub fn dialect(config: Option<&Value>) -> Dialect {
    // Parse and validate dialect configuration, falling back to defaults on failure
    let _dialect_config: DuckDBDialectConfig = config
        .map(DuckDBDialectConfig::from_value)
        .unwrap_or_default();

    raw_dialect().config(|dialect| dialect.expand())
}

pub fn raw_dialect() -> Dialect {
    let ansi_dialect = ansi::raw_dialect();
    let postgres_dialect = postgres::raw_dialect();
    let postgres_non_set_selectable = postgres_dialect.grammar("NonSetSelectableGrammar");
    let postgres_arithmetic_binary_operator =
        postgres_dialect.grammar("ArithmeticBinaryOperatorGrammar");
    let postgres_expression_a_unary_operator =
        postgres_dialect.grammar("Expression_A_Unary_Operator_Grammar");
    let postgres_expression_c = postgres_dialect.grammar("Expression_C_Grammar");
    let mut duckdb_dialect = postgres_dialect;
    duckdb_dialect.name = DialectKind::Duckdb;

    duckdb_dialect.sets_mut("datetime_units").extend([
        "DAYS",
        "HOURS",
        "MICROSECOND",
        "MINUTES",
        "MONTHS",
        "QUARTERS",
        "SECONDS",
        "WEEKS",
        "YEARS",
    ]);

    duckdb_dialect.add_keyword_to_set("reserved_keywords", "SUMMARIZE");
    duckdb_dialect.add_keyword_to_set("reserved_keywords", "LAMBDA");
    duckdb_dialect.add_keyword_to_set("reserved_keywords", "PIVOT");
    duckdb_dialect.add_keyword_to_set("reserved_keywords", "PIVOT_LONGER");
    duckdb_dialect.add_keyword_to_set("reserved_keywords", "PIVOT_WIDER");
    duckdb_dialect.add_keyword_to_set("reserved_keywords", "UNPIVOT");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "ANTI");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "APPEND");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "ASOF");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "COMPRESSION");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "COMPRESSION_LEVEL");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "DATABASES");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "DATEFORMAT");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "DELIM");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "DRIVER");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "GLOB");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "INSTALL");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "LAYER_NAME");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "MACRO");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "MAP");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "NEW_LINE");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "NULLSTR");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "OVERWRITE");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "OVERWRITE_OR_IGNORE");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "PARQUET_VERSION");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "PARTITION_BY");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "PERCENT");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "POSITIONAL");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "PREFIX");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "PROGRAM");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "RESERVOIR");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "ROW_GROUP_SIZE");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "ROW_GROUP_SIZE_BYTES");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "SAMPLE");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "SEMI");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "SEP");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "STRUCT");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "SUFFIX");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "TIMESTAMPFORMAT");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "VARIABLES");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "VIRTUAL");
    duckdb_dialect.add_keyword_to_set("unreserved_keywords", "WRITE_PARTITION_COLUMNS");

    duckdb_dialect.add([
        (
            "DollarLiteralSegment".into(),
            TypedParser::new(SyntaxKind::DollarLiteral, SyntaxKind::DollarLiteral)
                .to_matchable()
                .into(),
        ),
        (
            "EqualsSegment_a".into(),
            StringParser::new("==", SyntaxKind::ComparisonOperator)
                .to_matchable()
                .into(),
        ),
        (
            "PowerOperatorSegment".into(),
            TypedParser::new(SyntaxKind::PowerOperator, SyntaxKind::BinaryOperator)
                .to_matchable()
                .into(),
        ),
        (
            "AbsoluteValueOperatorSegment".into(),
            TypedParser::new(SyntaxKind::At, SyntaxKind::SignIndicator)
                .to_matchable()
                .into(),
        ),
        (
            "FactorialOperatorSegment".into(),
            StringParser::new("!", SyntaxKind::FactorialOperator)
                .to_matchable()
                .into(),
        ),
        (
            "LambdaArrowSegment".into(),
            StringParser::new("->", SyntaxKind::LambdaArrow)
                .to_matchable()
                .into(),
        ),
        (
            "OrIgnoreGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("OR").to_matchable(),
                Ref::keyword("IGNORE").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "SamplePercentageGrammar".into(),
            Sequence::new(vec![
                Ref::new("NumericLiteralSegment").to_matchable(),
                one_of(vec![
                    Ref::new("ModuloSegment").to_matchable(),
                    Ref::keyword("PERCENT").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "SampleRowCountGrammar".into(),
            Sequence::new(vec![
                Ref::new("NumericLiteralSegment").to_matchable(),
                Ref::keyword("ROWS").optional().to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "SampleExpressionGrammar".into(),
            Sequence::new(vec![
                one_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("RESERVOIR").to_matchable(),
                        Bracketed::new(vec![
                            one_of(vec![
                                Ref::new("SamplePercentageGrammar").to_matchable(),
                                Ref::new("SampleRowCountGrammar").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("BERNOULLI").to_matchable(),
                            Ref::keyword("SYSTEM").to_matchable(),
                        ])
                        .to_matchable(),
                        Bracketed::new(vec![Ref::new("SamplePercentageGrammar").to_matchable()])
                            .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::new("SamplePercentageGrammar").to_matchable(),
                        Bracketed::new(vec![
                            one_of(vec![
                                Ref::keyword("RESERVOIR").to_matchable(),
                                Ref::keyword("BERNOULLI").to_matchable(),
                                Ref::keyword("SYSTEM").to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::new("CommaSegment").to_matchable(),
                                Ref::new("NumericLiteralSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::new("SampleRowCountGrammar").to_matchable(),
                        Bracketed::new(vec![
                            Ref::keyword("RESERVOIR").to_matchable(),
                            Sequence::new(vec![
                                Ref::new("CommaSegment").to_matchable(),
                                Ref::new("NumericLiteralSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("REPEATABLE").to_matchable(),
                    Bracketed::new(vec![Ref::new("NumericLiteralSegment").to_matchable()])
                        .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "UsingSampleClauseSegment".into(),
            NodeMatcher::new(SyntaxKind::SampleExpression, |_| {
                Sequence::new(vec![
                    Ref::keyword("USING").to_matchable(),
                    Ref::keyword("SAMPLE").to_matchable(),
                    Ref::new("SampleExpressionGrammar").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SingleIdentifierGrammar".into(),
            one_of(vec![
                Ref::new("NakedIdentifierSegment").to_matchable(),
                Ref::new("QuotedIdentifierSegment").to_matchable(),
                Ref::new("SingleQuotedIdentifierSegment").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "DivideSegment".into(),
            one_of(vec![
                StringParser::new("//", SyntaxKind::BinaryOperator).to_matchable(),
                StringParser::new("/", SyntaxKind::BinaryOperator).to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "CreateTableAsStatementSegment".into(),
            Nothing::new().to_matchable().into(),
        ),
        (
            "UnionGrammar".into(),
            ansi_dialect
                .grammar("UnionGrammar")
                .copy(
                    Some(vec![
                        Sequence::new(vec![
                            Ref::keyword("BY").to_matchable(),
                            Ref::keyword("NAME").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ]),
                    None,
                    None,
                    None,
                    Vec::new(),
                    false,
                )
                .into(),
        ),
        (
            "LoadStatementSegment".into(),
            Sequence::new(vec![
                Ref::keyword("LOAD").to_matchable(),
                one_of(vec![
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "CheckpointStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::CheckpointStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("FORCE").optional().to_matchable(),
                    Ref::keyword("CHECKPOINT").to_matchable(),
                    Ref::new("SingleIdentifierGrammar")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "InstallStatementSegment".into(),
            Sequence::new(vec![
                Ref::keyword("FORCE").optional().to_matchable(),
                Ref::keyword("INSTALL").to_matchable(),
                one_of(vec![
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("FROM").to_matchable(),
                    one_of(vec![
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "SummarizeStatementSegment".into(),
            Sequence::new(vec![
                Ref::keyword("SUMMARIZE").to_matchable(),
                one_of(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("SelectStatementSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            // What follows `DESCRIBE`, `DESC` or `SHOW`, which DuckDB treats as
            // the same statement. `TABLES`, `DATABASES`, `SCHEMAS` and
            // `VARIABLES` list catalog objects; any other name is a table to
            // describe.
            // https://duckdb.org/docs/stable/guides/meta/describe
            // https://duckdb.org/docs/stable/guides/meta/list_tables
            "DescribeTargetGrammar".into(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("ALL").to_matchable(),
                    Ref::keyword("TABLES").optional().to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("TABLES").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("FROM").to_matchable(),
                        Ref::new("SchemaReferenceSegment").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("DATABASES").to_matchable(),
                Ref::keyword("SCHEMAS").to_matchable(),
                Ref::keyword("VARIABLES").to_matchable(),
                Ref::new("DescribeSelectableGrammar").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("TABLE").optional().to_matchable(),
                    Ref::new("TableReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "DescribeStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::DescribeStatement, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("DESCRIBE").to_matchable(),
                        Ref::keyword("DESC").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("DescribeTargetGrammar").optional().to_matchable(),
                ])
                .config(|this| this.parse_mode(ParseMode::GreedyOnceStarted))
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ShowStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ShowStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("SHOW").to_matchable(),
                    Ref::new("DescribeTargetGrammar").optional().to_matchable(),
                ])
                .config(|this| this.parse_mode(ParseMode::GreedyOnceStarted))
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SchemaReferenceSegment".into(),
            NodeMatcher::new(SyntaxKind::SchemaReference, |dialect| {
                dialect
                    .grammar("ObjectReferenceSegment")
                    .match_grammar(dialect)
                    .unwrap()
                    .clone()
            })
            .to_matchable()
            .into(),
        ),
        (
            "DescribeSelectableGrammar".into(),
            one_of(vec![
                optionally_bracketed(vec![
                    Ref::new("DescribeWithCompoundStatementSegment").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("DescribeNonWithSelectableGrammar").to_matchable(),
                Bracketed::new(vec![Ref::new("DescribeSelectableGrammar").to_matchable()])
                    .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "DescribeWithCompoundStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::WithCompoundStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("WITH").to_matchable(),
                    Ref::keyword("RECURSIVE").optional().to_matchable(),
                    Conditional::new(MetaSegment::indent())
                        .indented_ctes()
                        .to_matchable(),
                    Delimited::new(vec![Ref::new("CTEDefinitionSegment").to_matchable()])
                        .config(|this| {
                            this.terminators = vec![Ref::keyword("SELECT").to_matchable()];
                        })
                        .to_matchable(),
                    Conditional::new(MetaSegment::dedent())
                        .indented_ctes()
                        .to_matchable(),
                    Ref::new("DescribeNonWithSelectableGrammar").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "DescribeNonWithSelectableGrammar".into(),
            one_of(vec![
                Ref::new("DescribeSetExpressionSegment").to_matchable(),
                optionally_bracketed(vec![Ref::new("SelectStatementSegment").to_matchable()])
                    .to_matchable(),
                Ref::new("DescribeNonSetSelectableGrammar").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "DescribeSetExpressionSegment".into(),
            NodeMatcher::new(SyntaxKind::SetExpression, |_| {
                Sequence::new(vec![
                    Ref::new("DescribeNonSetSelectableGrammar").to_matchable(),
                    AnyNumberOf::new(vec![
                        Sequence::new(vec![
                            Ref::new("SetOperatorSegment").to_matchable(),
                            Ref::new("DescribeNonSetSelectableGrammar").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.min_times(1))
                    .to_matchable(),
                    Ref::new("OrderByClauseSegment").optional().to_matchable(),
                    Ref::new("LimitClauseSegment").optional().to_matchable(),
                    Ref::new("NamedWindowSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "DescribeBracketedSetExpressionGrammar".into(),
            Bracketed::new(vec![
                Ref::new("DescribeSetExpressionSegment").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "DescribeNonSetSelectableGrammar".into(),
            one_of(vec![
                Ref::new("ValuesClauseSegment").to_matchable(),
                Ref::new("UnorderedSelectStatementSegment").to_matchable(),
                Bracketed::new(vec![Ref::new("SelectStatementSegment").to_matchable()])
                    .to_matchable(),
                Bracketed::new(vec![
                    Ref::new("DescribeWithCompoundStatementSegment").to_matchable(),
                ])
                .to_matchable(),
                Bracketed::new(vec![
                    Ref::new("DescribeNonSetSelectableGrammar").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("DescribeBracketedSetExpressionGrammar").to_matchable(),
                Ref::new("SimplifiedPivotExpressionSegment").to_matchable(),
                Ref::new("SimplifiedUnpivotExpressionSegment").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "QualifyClauseSegment".into(),
            NodeMatcher::new(SyntaxKind::QualifyClause, |_| {
                Sequence::new(vec![
                    Ref::keyword("QUALIFY").to_matchable(),
                    MetaSegment::implicit_indent().to_matchable(),
                    optionally_bracketed(vec![Ref::new("ExpressionSegment").to_matchable()])
                        .to_matchable(),
                    MetaSegment::dedent().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "StructTypeSchemaSegment".into(),
            NodeMatcher::new(SyntaxKind::StructTypeSchema, |_| {
                Bracketed::new(vec![
                    Delimited::new(vec![
                        one_of(vec![
                            Ref::new("DatatypeSegment").to_matchable(),
                            Sequence::new(vec![
                                Ref::new("ParameterNameSegment").to_matchable(),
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
        (
            "MapTypeSegment".into(),
            NodeMatcher::new(SyntaxKind::MapType, |_| {
                Sequence::new(vec![
                    Ref::keyword("MAP").to_matchable(),
                    Ref::new("MapTypeSchemaSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "MapTypeSchemaSegment".into(),
            NodeMatcher::new(SyntaxKind::MapTypeSchema, |_| {
                Bracketed::new(vec![
                    Delimited::new(vec![Ref::new("DatatypeSegment").to_matchable()]).to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "MapLiteralElementSegment".into(),
            NodeMatcher::new(SyntaxKind::MapLiteralElement, |_| {
                Sequence::new(vec![
                    Ref::new("BaseExpressionElementGrammar").to_matchable(),
                    Ref::new("ColonSegment").to_matchable(),
                    Ref::new("BaseExpressionElementGrammar").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "MapLiteralSegment".into(),
            NodeMatcher::new(SyntaxKind::MapLiteral, |_| {
                Sequence::new(vec![
                    Ref::keyword("MAP").to_matchable(),
                    Bracketed::new(vec![
                        Delimited::new(vec![Ref::new("MapLiteralElementSegment").to_matchable()])
                            .config(|this| {
                                this.optional();
                                this.allow_trailing();
                            })
                            .to_matchable(),
                    ])
                    .config(|this| this.bracket_type("curly"))
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
    ]);

    duckdb_dialect.replace_grammar(
        "FunctionNameIdentifierSegment",
        RegexParser::new(r"[A-Z_][A-Z0-9_$]*", SyntaxKind::FunctionNameIdentifier)
            .anti_template("^(STRUCT|UNION|ENUM)$")
            .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "SetStatementSegment",
        Sequence::new(vec![
            Ref::keyword("SET").to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("VARIABLE").to_matchable(),
                    Ref::new("NakedIdentifierSegment").to_matchable(),
                    one_of(vec![
                        Ref::keyword("TO").to_matchable(),
                        Ref::new("EqualsSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("ExpressionSegment").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("SESSION").to_matchable(),
                        Ref::keyword("LOCAL").to_matchable(),
                        Ref::keyword("GLOBAL").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Ref::new("ParameterNameSegment").to_matchable(),
                    one_of(vec![
                        Ref::keyword("TO").to_matchable(),
                        Ref::new("EqualsSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    one_of(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
                        Delimited::new(vec![
                            Ref::new("LiteralGrammar").to_matchable(),
                            Ref::new("NakedIdentifierSegment").to_matchable(),
                            Ref::new("QuotedIdentifierSegment").to_matchable(),
                            Ref::new("OnKeywordAsIdentifierSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "ValuesClauseSegment",
        Sequence::new(vec![
            Ref::keyword("VALUES").to_matchable(),
            Delimited::new(vec![
                Bracketed::new(vec![
                    Delimited::new(vec![
                        Ref::new("ExpressionSegment").to_matchable(),
                        Ref::keyword("DEFAULT").to_matchable(),
                    ])
                    .config(|this| this.allow_trailing())
                    .to_matchable(),
                ])
                .config(|this| this.parse_mode(ParseMode::Greedy))
                .to_matchable(),
            ])
            .config(|this| this.allow_trailing())
            .to_matchable(),
            Ref::new("AliasExpressionSegment").optional().to_matchable(),
            Ref::new("OrderByClauseSegment").optional().to_matchable(),
            Ref::new("LimitClauseSegment").optional().to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "StructTypeSegment",
        Sequence::new(vec![
            Ref::keyword("STRUCT").to_matchable(),
            Ref::new("StructTypeSchemaSegment")
                .optional()
                .to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "IntervalExpressionSegment",
        NodeMatcher::new(SyntaxKind::IntervalExpression, |_| {
            Sequence::new(vec![
                Ref::keyword("INTERVAL").to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        Ref::new("NumericLiteralSegment").to_matchable(),
                        one_of(vec![
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                            Ref::new("DatetimeUnitSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                        one_of(vec![
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                            Ref::new("DatetimeUnitSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::new("ExpressionSegment").to_matchable(),
                        Ref::new("DatetimeUnitSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "InsertStatementSegment",
        Sequence::new(vec![
            Ref::keyword("INSERT").to_matchable(),
            one_of(vec![
                Ref::new("OrReplaceGrammar").to_matchable(),
                Ref::new("OrIgnoreGrammar").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Ref::keyword("INTO").to_matchable(),
            Ref::new("TableReferenceSegment").to_matchable(),
            Ref::new("AsAliasExpressionSegment")
                .optional()
                .to_matchable(),
            one_of(vec![
                Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("BY").to_matchable(),
                    Ref::keyword("POSITION").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("BY").to_matchable(),
                    Ref::keyword("NAME").to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("DEFAULT").to_matchable(),
                    Ref::keyword("VALUES").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("SelectableGrammar").to_matchable(),
                Sequence::new(vec![
                    Ref::new("BracketedColumnReferenceListGrammar")
                        .optional()
                        .to_matchable(),
                    one_of(vec![
                        Ref::new("ValuesClauseSegment").to_matchable(),
                        optionally_bracketed(vec![Ref::new("SelectableGrammar").to_matchable()])
                            .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("ON").to_matchable(),
                Ref::keyword("CONFLICT").to_matchable(),
                Ref::new("ConflictTargetSegment").optional().to_matchable(),
                Ref::new("ConflictActionSegment").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("RETURNING").to_matchable(),
                one_of(vec![
                    Ref::new("StarSegment").to_matchable(),
                    Delimited::new(vec![
                        Sequence::new(vec![
                            Ref::new("ExpressionSegment").to_matchable(),
                            Ref::new("AsAliasExpressionSegment")
                                .optional()
                                .to_matchable(),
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
    );

    duckdb_dialect.replace_grammar(
        "CreateFunctionStatementSegment",
        Sequence::new(vec![
            Ref::keyword("CREATE").to_matchable(),
            Ref::new("OrReplaceGrammar").optional().to_matchable(),
            Ref::new("TemporaryGrammar").optional().to_matchable(),
            one_of(vec![
                Ref::keyword("MACRO").to_matchable(),
                Ref::keyword("FUNCTION").to_matchable(),
            ])
            .to_matchable(),
            Ref::new("IfNotExistsGrammar").optional().to_matchable(),
            Ref::new("FunctionNameSegment").to_matchable(),
            Ref::new("FunctionParameterListGrammar").to_matchable(),
            Ref::keyword("AS").to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("TABLE").to_matchable(),
                    MetaSegment::indent().to_matchable(),
                    Ref::new("SelectableGrammar").to_matchable(),
                    MetaSegment::dedent().to_matchable(),
                ])
                .to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "DropFunctionStatementSegment",
        Sequence::new(vec![
            Ref::keyword("DROP").to_matchable(),
            one_of(vec![
                Ref::keyword("MACRO").to_matchable(),
                Ref::keyword("FUNCTION").to_matchable(),
            ])
            .to_matchable(),
            Ref::keyword("TABLE").optional().to_matchable(),
            Ref::new("IfExistsGrammar").optional().to_matchable(),
            Ref::new("FunctionNameSegment").to_matchable(),
            Ref::new("DropBehaviorGrammar").optional().to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "CreateTypeStatementSegment",
        Sequence::new(vec![
            Ref::keyword("CREATE").to_matchable(),
            Ref::new("OrReplaceGrammar").optional().to_matchable(),
            Ref::keyword("TYPE").to_matchable(),
            Ref::new("DatatypeSegment").to_matchable(),
            Ref::keyword("AS").to_matchable(),
            one_of(vec![
                Ref::new("DatatypeSegment").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ENUM").to_matchable(),
                    Bracketed::new(vec![
                        Delimited::new(vec![Ref::new("QuotedLiteralSegment").to_matchable()])
                            .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::new("StructTypeSegment").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("UNION").to_matchable(),
                    Ref::new("StructTypeSchemaSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "ArithmeticBinaryOperatorGrammar",
        postgres_arithmetic_binary_operator.copy(
            Some(vec![Ref::new("PowerOperatorSegment").to_matchable()]),
            None,
            None,
            None,
            Vec::new(),
            false,
        ),
    );
    duckdb_dialect.replace_grammar(
        "Expression_A_Unary_Operator_Grammar",
        postgres_expression_a_unary_operator.copy(
            Some(vec![
                Ref::new("AbsoluteValueOperatorSegment").to_matchable(),
            ]),
            None,
            None,
            None,
            Vec::new(),
            false,
        ),
    );
    duckdb_dialect.replace_grammar(
        "Expression_C_Grammar",
        Sequence::new(vec![
            postgres_expression_c,
            Ref::new("FactorialOperatorSegment")
                .exclude(Ref::new("NotEqualToSegment"))
                .optional()
                .to_matchable(),
        ])
        .to_matchable(),
    );
    duckdb_dialect.replace_grammar(
        "ComparisonOperatorGrammar",
        ansi_dialect.grammar("ComparisonOperatorGrammar").copy(
            Some(vec![
                Ref::new("EqualsSegment_a").to_matchable(),
                Ref::new("GlobOperatorSegment").to_matchable(),
            ]),
            None,
            None,
            None,
            Vec::new(),
            false,
        ),
    );
    duckdb_dialect.replace_grammar(
        "LikeGrammar",
        duckdb_dialect.grammar("LikeGrammar").copy(
            Some(vec![Ref::keyword("GLOB").to_matchable()]),
            None,
            None,
            None,
            Vec::new(),
            false,
        ),
    );
    duckdb_dialect.replace_grammar(
        "FilterClauseGrammar",
        Sequence::new(vec![
            Ref::keyword("FILTER").to_matchable(),
            Bracketed::new(vec![
                Sequence::new(vec![
                    Ref::keyword("WHERE").optional().to_matchable(),
                    Ref::new("ExpressionSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );
    duckdb_dialect.add([
        (
            "UnpackingOperatorSegment".into(),
            TypedParser::new(SyntaxKind::Star, SyntaxKind::UnpackingOperator)
                .to_matchable()
                .into(),
        ),
        (
            "ColumnIndexSegment".into(),
            NodeMatcher::new(SyntaxKind::ColumnIndex, |_| {
                TypedParser::new(SyntaxKind::RawColumnIndex, SyntaxKind::ColumnIndex).to_matchable()
            })
            .to_matchable()
            .into(),
        ),
    ]);
    // Keep dollar-quoted strings ahead of named bind parameters, and retain
    // PostgreSQL's separate numeric parameter matcher for $1, $2, etc.
    duckdb_dialect.insert_lexer_matchers(
        vec![Matcher::regex(
            "dollar_literal",
            r"\$[\p{L}_][\p{L}\p{N}_]*",
            SyntaxKind::DollarLiteral,
        )],
        "dollar_numeric_literal",
    );

    duckdb_dialect.replace_grammar(
        "LiteralGrammar",
        duckdb_dialect.grammar("LiteralGrammar").copy(
            Some(vec![Ref::new("DollarLiteralSegment").to_matchable()]),
            None,
            None,
            None,
            Vec::new(),
            false,
        ),
    );

    duckdb_dialect.patch_lexer_matchers(vec![
        Matcher::regex("equals", "==?", SyntaxKind::RawComparisonOperator),
        Matcher::regex(
            "postgis_operator",
            r#"&&&|&<\||<<\||\|&>|\|>>|~=|<->|\|=\||<#>|<<->>|<<#>>"#,
            SyntaxKind::PostgisOperator,
        ),
        Matcher::regex("double_quote", r#""([^"]|"")*""#, SyntaxKind::DoubleQuote),
    ]);

    duckdb_dialect.insert_lexer_matchers(
        vec![Matcher::string(
            "power_operator",
            "**",
            SyntaxKind::PowerOperator,
        )],
        "star",
    );

    duckdb_dialect.insert_lexer_matchers(
        vec![
            Matcher::string("double_divide", "//", SyntaxKind::DoubleDivide),
            Matcher::regex("column_index", r"#[0-9]+", SyntaxKind::RawColumnIndex),
        ],
        "divide",
    );

    duckdb_dialect.replace_grammar(
        "JoinLikeClauseGrammar",
        Sequence::new(vec![
            AnyNumberOf::new(vec![
                Ref::new("FromPivotExpressionSegment").to_matchable(),
                Ref::new("FromUnpivotExpressionSegment").to_matchable(),
            ])
            .config(|this| this.min_times = 1)
            .to_matchable(),
            Ref::new("AliasExpressionSegment").optional().to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "NonSetSelectableGrammar",
        postgres_non_set_selectable.copy(
            Some(vec![
                Ref::new("SimplifiedPivotExpressionSegment").to_matchable(),
                Ref::new("SimplifiedUnpivotExpressionSegment").to_matchable(),
            ]),
            None,
            None,
            None,
            Vec::new(),
            false,
        ),
    );

    duckdb_dialect.replace_grammar(
        "NonStandardJoinTypeKeywordsGrammar",
        one_of(vec![
            Ref::keyword("ANTI").to_matchable(),
            Ref::keyword("SEMI").to_matchable(),
            Sequence::new(vec![
                Ref::keyword("ASOF").to_matchable(),
                one_of(vec![
                    Ref::new("JoinTypeKeywordsGrammar").to_matchable(),
                    Ref::keyword("ANTI").to_matchable(),
                    Ref::keyword("SEMI").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "HorizontalJoinKeywordsGrammar",
        Ref::keyword("POSITIONAL").to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "FunctionContentsExpressionGrammar",
        one_of(vec![
            Ref::new("LambdaExpressionSegment").to_matchable(),
            Ref::new("NamedArgumentSegment").to_matchable(),
            Ref::new("MapLiteralSegment").to_matchable(),
            Ref::new("ExpressionSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "ColumnsExpressionNameGrammar",
        Sequence::new(vec![
            Ref::new("UnpackingOperatorSegment")
                .optional()
                .to_matchable(),
            Ref::keyword("COLUMNS").to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "ColumnsExpressionGrammar",
        Sequence::new(vec![
            Ref::new("ColumnsExpressionFunctionNameSegment").to_matchable(),
            Ref::new("ColumnsExpressionFunctionContentsSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "ListComprehensionGrammar",
        Ref::new("ListComprehensionExpressionSegment").to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "InOperatorGrammar",
        Sequence::new(vec![
            Ref::keyword("NOT").optional().to_matchable(),
            Ref::keyword("IN").to_matchable(),
            one_of(vec![
                Bracketed::new(vec![
                    one_of(vec![
                        Delimited::new(vec![Ref::new("Expression_A_Grammar").to_matchable()])
                            .config(|this| this.allow_trailing())
                            .to_matchable(),
                        Ref::new("SelectableGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.parse_mode(ParseMode::Greedy))
                .to_matchable(),
                Ref::new("FunctionSegment").to_matchable(),
                Ref::new("ArrayLiteralSegment").to_matchable(),
                Ref::new("MapLiteralSegment").to_matchable(),
                Ref::new("QuotedLiteralSegment").to_matchable(),
                Ref::new("ColumnReferenceSegment").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "ArrayLiteralSegment",
        Bracketed::new(vec![
            Delimited::new(vec![
                Ref::new("BaseExpressionElementGrammar").to_matchable(),
            ])
            .config(|this| {
                this.optional();
                this.allow_trailing();
            })
            .to_matchable(),
        ])
        .config(|this| {
            this.bracket_type("square");
            this.parse_mode(ParseMode::Greedy);
        })
        .to_matchable(),
    );

    let base_expression = duckdb_dialect.grammar("BaseExpressionElementGrammar");
    duckdb_dialect.replace_grammar(
        "BaseExpressionElementGrammar",
        base_expression.copy(
            Some(vec![
                Ref::new("MapLiteralSegment").to_matchable(),
                Ref::new("ListComprehensionGrammar").to_matchable(),
                Ref::new("ColumnIndexSegment").to_matchable(),
            ]),
            Some(0),
            None,
            None,
            Vec::new(),
            false,
        ),
    );

    duckdb_dialect.replace_grammar(
        "ColumnConstraintSegment",
        Sequence::new(vec![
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
                    Ref::keyword("DEFAULT").to_matchable(),
                    one_of(vec![
                        Ref::new("LiteralGrammar").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("UNIQUE").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("PRIMARY").to_matchable(),
                    Ref::keyword("KEY").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("ReferenceDefinitionGrammar").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("COLLATE").to_matchable(),
                    Ref::new("CollationReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "CreateTableStatementSegment",
        Sequence::new(vec![
            Ref::keyword("CREATE").to_matchable(),
            Ref::new("OrReplaceGrammar").optional().to_matchable(),
            Ref::new("TemporaryGrammar").optional().to_matchable(),
            Ref::keyword("TABLE").to_matchable(),
            Ref::new("IfNotExistsGrammar").optional().to_matchable(),
            Ref::new("TableReferenceSegment").to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("AS").to_matchable(),
                    optionally_bracketed(vec![Ref::new("SelectableGrammar").to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable(),
                Bracketed::new(vec![
                    Delimited::new(vec![
                        one_of(vec![
                            Sequence::new(vec![
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                                one_of(vec![
                                    Sequence::new(vec![
                                        Ref::new("DatatypeSegment").to_matchable(),
                                        AnyNumberOf::new(vec![
                                            Ref::new("ColumnConstraintSegment").to_matchable(),
                                        ])
                                        .to_matchable(),
                                    ])
                                    .to_matchable(),
                                    Sequence::new(vec![
                                        Ref::new("DatatypeSegment")
                                            .exclude(Ref::keyword("AS"))
                                            .optional()
                                            .to_matchable(),
                                        Sequence::new(vec![
                                            Ref::keyword("GENERATED").to_matchable(),
                                            Ref::keyword("ALWAYS").to_matchable(),
                                        ])
                                        .config(|this| this.optional())
                                        .to_matchable(),
                                        Ref::keyword("AS").to_matchable(),
                                        Bracketed::new(vec![
                                            Ref::new("ExpressionSegment").to_matchable(),
                                        ])
                                        .to_matchable(),
                                        one_of(vec![
                                            Ref::keyword("STORED").to_matchable(),
                                            Ref::keyword("VIRTUAL").to_matchable(),
                                        ])
                                        .config(|this| this.optional())
                                        .to_matchable(),
                                    ])
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("TableConstraintSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.add([
        (
            "WildcardExcludeExpressionSegment".into(),
            NodeMatcher::new(SyntaxKind::WildcardExclude, |_| {
                Sequence::new(vec![
                    Ref::keyword("EXCLUDE").to_matchable(),
                    one_of(vec![
                        Ref::new("ColumnReferenceSegment").to_matchable(),
                        Bracketed::new(vec![
                            Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()])
                                .config(|this| this.allow_trailing())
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
            "WildcardReplaceExpressionSegment".into(),
            NodeMatcher::new(SyntaxKind::WildcardReplace, |_| {
                Sequence::new(vec![
                    Ref::keyword("REPLACE").to_matchable(),
                    one_of(vec![
                        Bracketed::new(vec![
                            Delimited::new(vec![
                                Sequence::new(vec![
                                    Ref::new("BaseExpressionElementGrammar").to_matchable(),
                                    Ref::new("AliasExpressionSegment").optional().to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .config(|this| this.allow_trailing())
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::new("BaseExpressionElementGrammar").to_matchable(),
                            Ref::new("AliasExpressionSegment").optional().to_matchable(),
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
            "WildcardRenameExpressionSegment".into(),
            NodeMatcher::new(SyntaxKind::WildcardRename, |_| {
                Sequence::new(vec![
                    Ref::keyword("RENAME").to_matchable(),
                    one_of(vec![
                        Bracketed::new(vec![
                            Delimited::new(vec![
                                Sequence::new(vec![
                                    Ref::new("BaseExpressionElementGrammar").to_matchable(),
                                    Ref::new("AliasExpressionSegment").optional().to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .config(|this| this.allow_trailing())
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::new("BaseExpressionElementGrammar").to_matchable(),
                            Ref::new("AliasExpressionSegment").optional().to_matchable(),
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
            "WildcardPatternMatchingSegment".into(),
            NodeMatcher::new(SyntaxKind::WildcardPatternMatching, |_| {
                one_of(vec![
                    Ref::new("LikeExpressionGrammar").to_matchable(),
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::new("LikeOperatorSegment").to_matchable(),
                            Ref::new("GlobOperatorSegment").to_matchable(),
                        ])
                        .to_matchable(),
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
            "WildcardExpressionSegment".into(),
            NodeMatcher::new(SyntaxKind::WildcardExpression, |_| {
                Sequence::new(vec![
                    Ref::new("WildcardIdentifierSegment").to_matchable(),
                    Ref::new("WildcardExcludeExpressionSegment")
                        .optional()
                        .to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::new("WildcardReplaceExpressionSegment")
                                .optional()
                                .to_matchable(),
                            Ref::new("WildcardRenameExpressionSegment")
                                .optional()
                                .to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("WildcardPatternMatchingSegment").to_matchable(),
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
            "ColumnsExpressionFunctionContentsSegment".into(),
            NodeMatcher::new(SyntaxKind::FunctionContents, |_| {
                Bracketed::new(vec![
                    one_of(vec![
                        Ref::new("WildcardExpressionSegment").to_matchable(),
                        Ref::new("LambdaExpressionSegment").to_matchable(),
                        Ref::new("BaseExpressionElementGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "LambdaExpressionSegment".into(),
            NodeMatcher::new(SyntaxKind::LambdaFunction, |_| {
                one_of(vec![
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::new("ParameterNameSegment").to_matchable(),
                            Bracketed::new(vec![
                                Delimited::new(vec![
                                    Ref::new("ParameterNameSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("LambdaArrowSegment").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("LAMBDA").to_matchable(),
                        one_of(vec![
                            Ref::new("ParameterNameSegment").to_matchable(),
                            Bracketed::new(vec![
                                Delimited::new(vec![
                                    Ref::new("ParameterNameSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("ColonSegment").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ListComprehensionExpressionSegment".into(),
            NodeMatcher::new(SyntaxKind::ListComprehension, |_| {
                Bracketed::new(vec![
                    one_of(vec![Ref::new("ExpressionSegment").to_matchable()])
                        .config(|this| {
                            this.terminators = vec![Ref::keyword("FOR").to_matchable()];
                        })
                        .to_matchable(),
                    Ref::keyword("FOR").to_matchable(),
                    Ref::new("ParameterNameSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::new("CommaSegment").to_matchable(),
                        Ref::new("ParameterNameSegment").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Ref::keyword("IN").to_matchable(),
                    one_of(vec![Ref::new("ExpressionSegment").to_matchable()])
                        .config(|this| {
                            this.terminators = vec![Ref::keyword("IF").to_matchable()];
                        })
                        .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("IF").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .config(|this| this.bracket_type("square"))
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "FromPivotExpressionSegment".into(),
            NodeMatcher::new(SyntaxKind::FromPivotExpression, |_| {
                Sequence::new(vec![
                    Ref::keyword("PIVOT").to_matchable(),
                    Bracketed::new(vec![
                        Delimited::new(vec![
                            Sequence::new(vec![
                                Ref::new("FunctionSegment").to_matchable(),
                                Ref::new("AliasExpressionSegment").optional().to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .config(|this| this.allow_trailing())
                        .to_matchable(),
                        Ref::keyword("FOR").to_matchable(),
                        AnyNumberOf::new(vec![
                            Sequence::new(vec![
                                Ref::new("SingleIdentifierGrammar").to_matchable(),
                                Ref::keyword("IN").to_matchable(),
                                Bracketed::new(vec![
                                    Delimited::new(vec![Ref::new("LiteralGrammar").to_matchable()])
                                        .config(|this| this.allow_trailing())
                                        .to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("GroupByClauseSegment").optional().to_matchable(),
                        Ref::new("OrderByClauseSegment").optional().to_matchable(),
                        Ref::new("LimitClauseSegment").optional().to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "SimplifiedPivotExpressionSegment".into(),
            NodeMatcher::new(SyntaxKind::SimplifiedPivot, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("PIVOT").to_matchable(),
                        Ref::keyword("PIVOT_WIDER").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("TableExpressionSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("ON").to_matchable(),
                        Delimited::new(vec![
                            one_of(vec![
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("IN").to_matchable(),
                                Bracketed::new(vec![
                                    Delimited::new(vec![Ref::new("LiteralGrammar").to_matchable()])
                                        .config(|this| this.allow_trailing())
                                        .to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .config(|this| this.allow_trailing())
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("USING").to_matchable(),
                        Delimited::new(vec![
                            Sequence::new(vec![
                                Ref::new("FunctionSegment").to_matchable(),
                                Ref::new("AliasExpressionSegment").optional().to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .config(|this| this.allow_trailing())
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Ref::new("GroupByClauseSegment").optional().to_matchable(),
                    Ref::new("OrderByClauseSegment").optional().to_matchable(),
                    Ref::new("LimitClauseSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "FromUnpivotExpressionSegment".into(),
            NodeMatcher::new(SyntaxKind::FromUnpivotExpression, |_| {
                Sequence::new(vec![
                    Ref::keyword("UNPIVOT").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("INCLUDE").to_matchable(),
                        Ref::keyword("NULLS").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Bracketed::new(vec![
                        one_of(vec![
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            Bracketed::new(vec![
                                Delimited::new(vec![
                                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                                ])
                                .config(|this| this.allow_trailing())
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::keyword("FOR").to_matchable(),
                        AnyNumberOf::new(vec![
                            Sequence::new(vec![
                                Ref::new("SingleIdentifierGrammar").to_matchable(),
                                Ref::keyword("IN").to_matchable(),
                                Bracketed::new(vec![
                                    Delimited::new(vec![
                                        Sequence::new(vec![
                                            optionally_bracketed(vec![
                                                Delimited::new(vec![
                                                    Ref::new("SingleIdentifierGrammar")
                                                        .to_matchable(),
                                                ])
                                                .config(|this| this.allow_trailing())
                                                .to_matchable(),
                                            ])
                                            .to_matchable(),
                                            Ref::new("AliasExpressionSegment")
                                                .optional()
                                                .to_matchable(),
                                        ])
                                        .to_matchable(),
                                        Ref::new("ColumnsExpressionGrammar").to_matchable(),
                                    ])
                                    .config(|this| this.allow_trailing())
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .config(|this| this.min_times = 1)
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
            "SimplifiedUnpivotExpressionSegment".into(),
            NodeMatcher::new(SyntaxKind::SimplifiedUnpivot, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("UNPIVOT").to_matchable(),
                        Ref::keyword("PIVOT_LONGER").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("TableExpressionSegment").to_matchable(),
                    Ref::keyword("ON").to_matchable(),
                    Delimited::new(vec![
                        Sequence::new(vec![
                            one_of(vec![
                                Bracketed::new(vec![
                                    Delimited::new(vec![
                                        Ref::new("ExpressionSegment").to_matchable(),
                                    ])
                                    .config(|this| this.allow_trailing())
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("AliasExpressionSegment").optional().to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.allow_trailing())
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("INTO").to_matchable(),
                        Ref::keyword("NAME").to_matchable(),
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                        Ref::keyword("VALUE").to_matchable(),
                        Delimited::new(vec![Ref::new("SingleIdentifierGrammar").to_matchable()])
                            .config(|this| this.allow_trailing())
                            .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Ref::new("OrderByClauseSegment").optional().to_matchable(),
                    Ref::new("LimitClauseSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            // A `CREATE VIEW` statement.
            // https://duckdb.org/docs/sql/statements/create_view.html
            "CreateViewStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::CreateViewStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("CREATE").to_matchable(),
                    Ref::new("OrReplaceGrammar").optional().to_matchable(),
                    Ref::new("TemporaryGrammar").optional().to_matchable(),
                    Ref::keyword("VIEW").to_matchable(),
                    Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                    Ref::new("TableReferenceSegment").to_matchable(),
                    Ref::new("BracketedColumnReferenceListGrammar")
                        .optional()
                        .to_matchable(),
                    Ref::keyword("AS").to_matchable(),
                    one_of(vec![
                        optionally_bracketed(vec![Ref::new("SelectableGrammar").to_matchable()])
                            .to_matchable(),
                        Ref::new("ValuesClauseSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
    ]);

    duckdb_dialect.replace_grammar(
        "SamplingExpressionSegment",
        NodeMatcher::new(SyntaxKind::SampleExpression, |_| {
            Sequence::new(vec![
                Ref::keyword("TABLESAMPLE").to_matchable(),
                Ref::new("SampleExpressionGrammar").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "SelectClauseElementSegment",
        one_of(vec![
            Ref::new("WildcardExpressionSegment").to_matchable(),
            Sequence::new(vec![
                Ref::new("BaseExpressionElementGrammar").to_matchable(),
                Ref::new("AliasExpressionSegment").optional().to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "UnorderedSelectStatementSegment",
        Sequence::new(vec![
            one_of(vec![
                Sequence::new(vec![
                    Ref::new("SelectClauseSegment").to_matchable(),
                    Ref::new("FromClauseSegment").optional().to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::new("FromClauseSegment").to_matchable(),
                    Ref::new("SelectClauseSegment").optional().to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
            Ref::new("WhereClauseSegment").optional().to_matchable(),
            Ref::new("GroupByClauseSegment").optional().to_matchable(),
            Ref::new("HavingClauseSegment").optional().to_matchable(),
            Ref::new("NamedWindowSegment").optional().to_matchable(),
            Ref::new("QualifyClauseSegment").optional().to_matchable(),
            Ref::new("UsingSampleClauseSegment")
                .optional()
                .to_matchable(),
        ])
        .terminators(vec![
            Ref::new("SetOperatorSegment").to_matchable(),
            Ref::new("OrderByClauseSegment").to_matchable(),
            Ref::new("LimitClauseSegment").to_matchable(),
            Sequence::new(vec![
                Ref::keyword("ON").to_matchable(),
                Ref::keyword("CONFLICT").to_matchable(),
            ])
            .to_matchable(),
            Ref::keyword("RETURNING").to_matchable(),
        ])
        .config(|this| this.parse_mode(ParseMode::GreedyOnceStarted))
        .to_matchable(),
    );

    // Extend DuckDB's SELECT/FROM alternatives rather than ANSI's SELECT-only
    // grammar, so ORDER BY and LIMIT also work with FROM-first queries.
    duckdb_dialect.replace_grammar(
        "SelectStatementSegment",
        duckdb_dialect
            .grammar("UnorderedSelectStatementSegment")
            .match_grammar(&duckdb_dialect)
            .unwrap()
            .copy(
                Some(vec![
                    Ref::new("OrderByClauseSegment").optional().to_matchable(),
                    Ref::new("OffsetClauseSegment").optional().to_matchable(),
                    Ref::new("FetchClauseSegment").optional().to_matchable(),
                    Ref::new("LimitClauseSegment").optional().to_matchable(),
                    Ref::new("NamedWindowSegment").optional().to_matchable(),
                    Ref::new("UsingSampleClauseSegment")
                        .optional()
                        .to_matchable(),
                ]),
                None,
                None,
                None,
                vec![
                    Ref::new("SetOperatorSegment").to_matchable(),
                    Ref::new("WithNoSchemaBindingClauseSegment").to_matchable(),
                    Ref::new("WithDataClauseSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("ON").to_matchable(),
                        Ref::keyword("CONFLICT").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("RETURNING").to_matchable(),
                    Ref::new("WithCheckOptionSegment").to_matchable(),
                    Ref::new("MetaCommandQueryBufferSegment").to_matchable(),
                ],
                true,
            ),
    );

    duckdb_dialect.replace_grammar(
        "OrderByClauseSegment",
        Sequence::new(vec![
            Ref::keyword("ORDER").to_matchable(),
            Ref::keyword("BY").to_matchable(),
            MetaSegment::indent().to_matchable(),
            Delimited::new(vec![
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("ALL").to_matchable(),
                        Ref::new("ColumnReferenceSegment").to_matchable(),
                        Ref::new("NumericLiteralSegment").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    one_of(vec![
                        Ref::keyword("ASC").to_matchable(),
                        Ref::keyword("DESC").to_matchable(),
                    ])
                    .config(|config| {
                        config.optional();
                    })
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("NULLS").to_matchable(),
                        one_of(vec![
                            Ref::keyword("FIRST").to_matchable(),
                            Ref::keyword("LAST").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|config| {
                        config.optional();
                    })
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|config| {
                config.allow_trailing = true;
                config.terminators = vec![Ref::new("OrderByClauseTerminators").to_matchable()];
            })
            .to_matchable(),
            MetaSegment::dedent().to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "GroupByClauseSegment",
        Sequence::new(vec![
            Ref::keyword("GROUP").to_matchable(),
            Ref::keyword("BY").to_matchable(),
            MetaSegment::indent().to_matchable(),
            Delimited::new(vec![
                one_of(vec![
                    Ref::keyword("ALL").to_matchable(),
                    Ref::new("ColumnReferenceSegment").to_matchable(),
                    Ref::new("NumericLiteralSegment").to_matchable(),
                    Ref::new("CubeRollupClauseSegment").to_matchable(),
                    Ref::new("GroupingSetsClauseSegment").to_matchable(),
                    Ref::new("ExpressionSegment").to_matchable(),
                    // Empty grouping set: `GROUP BY ()`
                    Bracketed::new(vec![]).to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|config| {
                config.allow_trailing = true;
                config.terminators =
                    vec![Ref::new("GroupByClauseTerminatorGrammar").to_matchable()];
            })
            .to_matchable(),
            MetaSegment::dedent().to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar(
        "ObjectLiteralElementSegment",
        Sequence::new(vec![
            one_of(vec![
                Ref::new("NakedIdentifierSegment").to_matchable(),
                Ref::new("QuotedIdentifierSegment").to_matchable(),
                Ref::new("QuotedLiteralSegment").to_matchable(),
            ])
            .to_matchable(),
            Ref::new("ColonSegment").to_matchable(),
            Ref::new("BaseExpressionElementGrammar").to_matchable(),
        ])
        .to_matchable(),
    );

    // DuckDB allows trailing commas in function argument lists, e.g.
    // `list_value(1, 2, 3,)`. Mirror the ansi `FunctionContentsGrammar`
    // but enable `allow_trailing` on the inner argument `Delimited`.
    duckdb_dialect.replace_grammar(
        "FunctionContentsGrammar",
        AnyNumberOf::new(vec![
            Ref::new("ExpressionSegment").to_matchable(),
            Sequence::new(vec![
                Ref::new("ExpressionSegment").to_matchable(),
                Ref::keyword("AS").to_matchable(),
                Ref::new("DatatypeSegment").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::new("TrimParametersGrammar").to_matchable(),
                Ref::new("ExpressionSegment")
                    .optional()
                    .exclude(Ref::keyword("FROM"))
                    .to_matchable(),
                Ref::keyword("FROM").to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                one_of(vec![
                    Ref::new("DatetimeUnitSegment").to_matchable(),
                    Ref::new("ExpressionSegment").to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("FROM").to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("DISTINCT").optional().to_matchable(),
                one_of(vec![
                    Ref::new("StarSegment").to_matchable(),
                    Delimited::new(vec![
                        Ref::new("FunctionContentsExpressionGrammar").to_matchable(),
                    ])
                    .config(|config| {
                        config.allow_trailing = true;
                    })
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
            Ref::new("AggregateOrderByClause").to_matchable(),
            Sequence::new(vec![
                Ref::keyword("SEPARATOR").to_matchable(),
                Ref::new("LiteralGrammar").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                one_of(vec![
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("ColumnReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("IN").to_matchable(),
                one_of(vec![
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("ColumnReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
            Ref::new("IgnoreRespectNullsGrammar").to_matchable(),
            Ref::new("IndexColumnDefinitionSegment").to_matchable(),
            Ref::new("EmptyStructLiteralSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    duckdb_dialect.replace_grammar("CopyStatementSegment", {
        let table_definition = Sequence::new(vec![
            Ref::new("TableReferenceSegment").to_matchable(),
            Bracketed::new(vec![
                Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()])
                    .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
        ]);

        let copy_to_option = Sequence::new(vec![
            Ref::keyword("WITH").optional().to_matchable(),
            Bracketed::new(vec![
                Delimited::new(vec![
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("FORMAT").to_matchable(),
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("HEADER").to_matchable(),
                            one_of(vec![
                                Ref::new("BooleanLiteralGrammar").to_matchable(),
                                Ref::new("NumericLiteralSegment").to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("DATEFORMAT").to_matchable(),
                                Ref::keyword("DELIMITER").to_matchable(),
                                Ref::keyword("DELIM").to_matchable(),
                                Ref::keyword("SEP").to_matchable(),
                                Ref::keyword("NULL").to_matchable(),
                                Ref::keyword("NULLSTR").to_matchable(),
                                Ref::keyword("QUOTE").to_matchable(),
                                Ref::keyword("ESCAPE").to_matchable(),
                                Ref::keyword("NEW_LINE").to_matchable(),
                                Ref::keyword("PREFIX").to_matchable(),
                                Ref::keyword("SUFFIX").to_matchable(),
                                Ref::keyword("TIMESTAMPFORMAT").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("FORCE_QUOTE").to_matchable(),
                            one_of(vec![
                                Bracketed::new(vec![
                                    Delimited::new(vec![
                                        Ref::new("ColumnReferenceSegment").to_matchable(),
                                    ])
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                                Ref::new("StarSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("OVERWRITE_OR_IGNORE").to_matchable(),
                            Ref::new("BooleanLiteralGrammar").optional().to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("OVERWRITE").to_matchable(),
                            Ref::new("BooleanLiteralGrammar").optional().to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("APPEND").to_matchable(),
                            Ref::new("BooleanLiteralGrammar").optional().to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("PARTITION_BY").to_matchable(),
                            one_of(vec![
                                Bracketed::new(vec![
                                    Delimited::new(vec![
                                        Ref::new("ColumnReferenceSegment").to_matchable(),
                                    ])
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("WRITE_PARTITION_COLUMNS").to_matchable(),
                            Ref::new("BooleanLiteralGrammar").optional().to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("COMPRESSION").to_matchable(),
                            one_of(vec![
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                                Ref::new("SingleIdentifierGrammar").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("COMPRESSION_LEVEL").to_matchable(),
                            Ref::new("NumericLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("ROW_GROUP_SIZE_BYTES").to_matchable(),
                            one_of(vec![
                                Ref::new("NumericLiteralSegment").to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("ROW_GROUP_SIZE").to_matchable(),
                            Ref::new("NumericLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("PARQUET_VERSION").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("DRIVER").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("LAYER_NAME").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .config(|this| this.optional());

        let copy_from_option = Sequence::new(vec![
            Ref::keyword("WITH").optional().to_matchable(),
            Bracketed::new(vec![
                Delimited::new(vec![
                    any_set_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("FORMAT").to_matchable(),
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("FREEZE").to_matchable(),
                            Ref::new("BooleanLiteralGrammar").optional().to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("DELIMITER").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("NULL").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("HEADER").to_matchable(),
                            Ref::new("BooleanLiteralGrammar").optional().to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("QUOTE").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("ESCAPE").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("FORCE_QUOTE").to_matchable(),
                            one_of(vec![
                                Bracketed::new(vec![
                                    Delimited::new(vec![
                                        Ref::new("ColumnReferenceSegment").to_matchable(),
                                    ])
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                                Ref::new("StarSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("FORCE_NOT_NULL").to_matchable(),
                            Bracketed::new(vec![
                                Delimited::new(vec![
                                    Ref::new("ColumnReferenceSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("FORCE_NULL").to_matchable(),
                            Bracketed::new(vec![
                                Delimited::new(vec![
                                    Ref::new("ColumnReferenceSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("ENCODING").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .config(|this| this.optional());

        Sequence::new(vec![
            Ref::keyword("COPY").to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    one_of(vec![
                        table_definition.clone().to_matchable(),
                        Bracketed::new(vec![Ref::new("SelectableGrammar").to_matchable()])
                            .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("TO").to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    copy_to_option.to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    table_definition.to_matchable(),
                    Ref::keyword("FROM").to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    copy_from_option.to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable()
    });

    duckdb_dialect.replace_grammar(
        "StatementSegment",
        postgres::statement_segment().copy(
            Some(vec![
                Ref::new("SimplifiedPivotExpressionSegment").to_matchable(),
                Ref::new("SimplifiedUnpivotExpressionSegment").to_matchable(),
                Ref::new("LoadStatementSegment").to_matchable(),
                Ref::new("InstallStatementSegment").to_matchable(),
                Ref::new("CheckpointStatementSegment").to_matchable(),
                Ref::new("SummarizeStatementSegment").to_matchable(),
                Ref::new("DescribeStatementSegment").to_matchable(),
            ]),
            None,
            None,
            None,
            vec![],
            false,
        ),
    );

    duckdb_dialect
}
