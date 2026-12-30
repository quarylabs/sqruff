use crate::databricks_keywords::{RESERVED_KEYWORDS, UNRESERVED_KEYWORDS};
use crate::sparksql;
use sqruff_lib_core::dialects::init::DialectConfig;
use sqruff_lib_core::dialects::syntax::SyntaxKind;
use sqruff_lib_core::helpers::Config;
use sqruff_lib_core::parser::grammar::anyof::{
    AnyNumberOf, any_set_of, one_of, optionally_bracketed,
};
use sqruff_lib_core::parser::grammar::delimited::Delimited;
use sqruff_lib_core::parser::grammar::sequence::Bracketed;
use sqruff_lib_core::parser::lexer::{Matcher, Pattern};
use sqruff_lib_core::parser::lookahead::LookaheadExclude;
use sqruff_lib_core::parser::matchable::{Matchable, MatchableTrait};
use sqruff_lib_core::parser::node_matcher::NodeMatcher;
use sqruff_lib_core::parser::parsers::{RegexParser, StringParser, TypedParser};
use sqruff_lib_core::parser::segments::meta::MetaSegment;
use sqruff_lib_core::{
    dialects::{Dialect, init::DialectKind},
    helpers::ToMatchable,
    parser::grammar::{Anything, Ref, sequence::Sequence},
    value::Value,
};

sqruff_lib_core::dialect_config!(DatabricksDialectConfig {});

pub fn dialect(config: Option<&Value>) -> Dialect {
    // Parse and validate dialect configuration, falling back to defaults on failure
    let _dialect_config: DatabricksDialectConfig = config
        .map(DatabricksDialectConfig::from_value)
        .unwrap_or_default();
    let raw_sparksql = sparksql::raw_dialect();

    let mut databricks = sparksql::raw_dialect();
    databricks.name = DialectKind::Databricks;

    databricks
        .sets_mut("unreserved_keywords")
        .extend(UNRESERVED_KEYWORDS);
    databricks
        .sets_mut("unreserved_keywords")
        .extend(raw_sparksql.sets("reserved_keywords"));
    databricks
        .sets_mut("unreserved_keywords")
        .retain(|x| !RESERVED_KEYWORDS.contains(x));
    databricks.sets_mut("reserved_keywords").clear();
    databricks
        .sets_mut("reserved_keywords")
        .extend(RESERVED_KEYWORDS);

    databricks
        .sets_mut("date_part_function_name")
        .extend(["TIMEDIFF"]);

    databricks.replace_grammar(
        "AccessSchemaObjectSegment",
        databricks
            .grammar("AccessSchemaObjectSegment")
            .match_grammar(&databricks)
            .unwrap()
            .copy(
                Some(vec![Ref::keyword("VOLUME").to_matchable()]),
                None,
                None,
                None,
                Vec::new(),
                false,
            ),
    );
    databricks.replace_grammar(
        "PrimitiveTypeSegment",
        databricks
            .grammar("PrimitiveTypeSegment")
            .match_grammar(&databricks)
            .unwrap()
            .copy(
                Some(vec![
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("GEOGRAPHY").to_matchable(),
                            Ref::keyword("GEOMETRY").to_matchable(),
                        ])
                        .to_matchable(),
                        Bracketed::new(vec![
                            one_of(vec![
                                Ref::new("NumericLiteralSegment").to_matchable(),
                                Ref::keyword("ANY").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ]),
                None,
                None,
                None,
                Vec::new(),
                false,
            ),
    );

    // Resolve METASTORE before the equally long generic object reference.
    databricks.replace_grammar(
        "AccessObjectSegment",
        databricks
            .grammar("AccessObjectSegment")
            .match_grammar(&databricks)
            .unwrap()
            .copy(
                Some(vec![Ref::keyword("METASTORE").to_matchable()]),
                Some(0),
                None,
                None,
                Vec::new(),
                false,
            ),
    );
    databricks.replace_grammar(
        "AccessPermissionSegment",
        databricks
            .grammar("AccessPermissionSegment")
            .match_grammar(&databricks)
            .unwrap()
            .copy(
                Some(vec![
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("READ").to_matchable(),
                            Ref::keyword("WRITE").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::keyword("VOLUME").to_matchable(),
                    ])
                    .to_matchable(),
                ]),
                None,
                None,
                None,
                Vec::new(),
                false,
            ),
    );

    databricks.insert_lexer_matchers(
        vec![Matcher::string("right_arrow", "=>", SyntaxKind::RightArrow)],
        "equals",
    );

    // Lex ?:: as one operator before the question-mark matcher.
    databricks.insert_lexer_matchers(
        vec![Matcher::string(
            "try_casting_operator",
            "?::",
            SyntaxKind::TryCastingOperator,
        )],
        "question",
    );

    // Databricks Pipeline Parameters:
    // https://docs.databricks.com/en/delta-live-tables/parameters.html
    // Must come before dollar_quote since both start with `$`.
    databricks.insert_lexer_matchers(
        vec![Matcher::regex(
            "pipeline_parameter",
            r"\$\{[A-Za-z_][A-Za-z0-9_]*\}",
            SyntaxKind::PipelineParameter,
        )],
        "dollar_quote",
    );

    // Databricks SQL notebook cell delimiter:
    // https://learn.microsoft.com/en-us/azure/databricks/notebooks/notebook-export-import#sql-1
    databricks.insert_lexer_matchers(
        vec![Matcher::regex(
            "command",
            r"(\r?\n){2}-- COMMAND ----------(\r?\n)",
            SyntaxKind::Command,
        )],
        "newline",
    );

    // Databricks notebook start and language magic cells:
    // https://learn.microsoft.com/en-us/azure/databricks/notebooks/notebooks-code#language-magic
    databricks.insert_lexer_matchers(
        vec![
            Matcher::legacy(
                "notebook_start",
                |s| s.starts_with("-- Databricks notebook source"),
                r"-- Databricks notebook source(?=\r?\n)",
                SyntaxKind::NotebookStart,
            ),
            Matcher::regex(
                "magic_single_line",
                r"-- MAGIC %[^\r\n]{2,} [^%\r\n][^\r\n]*",
                SyntaxKind::MagicSingleLine,
            ),
            Matcher::legacy(
                "magic_line",
                |s| s.starts_with("-- MAGIC"),
                r"-- MAGIC(?! ?%)(?: [^%\r\n][^\r\n]*)?",
                SyntaxKind::MagicLine,
            ),
            Matcher::regex(
                "magic_start",
                r"-- MAGIC %[^\r\n]{2,}",
                SyntaxKind::MagicStart,
            ),
        ],
        "inline_comment",
    );

    let newline_subdivider = || Pattern::search_regex("newline", r"\r\n|\n", SyntaxKind::Newline);
    let notebook_start_trim = || {
        Pattern::string(
            "notebook_start",
            "-- Databricks notebook source",
            SyntaxKind::NotebookStart,
        )
    };
    let command_trim = || Pattern::string("command", "-- COMMAND ----------", SyntaxKind::Command);
    let starts_with_newline = |s: &str| s.starts_with('\n') || s.starts_with("\r\n");

    // Both cell boundaries use the same command list and stop before the next cell.
    macro_rules! bare_magic_cell {
        ($boundary:literal) => {
            concat!(
                r"(?s)",
                $boundary,
                r"(?:%(?:python|scala|r|sh|md|run|fs|pip|conda|tensorboard|",
                r"set_cell_max_output_size_in_mb|skip)\b|%%(?:profile|oprofile)\b|%uv[ \t]+pip\b)",
                r"[^\r\n]*(?:(?!(?:\r?\n){2}-- COMMAND ----------(?:\r?\n)).)*",
                r"(?=(?:\r?\n){2}-- COMMAND ----------(?:\r?\n)|\Z)",
            )
        };
    }

    // A bare magic cell at the start of a notebook must consume the header
    // before the ordinary notebook_start matcher sees it.
    databricks.insert_lexer_matchers(
        vec![
            Matcher::legacy(
                "notebook_start_bare_magic_sql",
                |s| s.starts_with("-- Databricks notebook source"),
                r"-- Databricks notebook source(?:\r?\n)%sql\b[^\r\n]*",
                SyntaxKind::InlineComment,
            )
            .subdivider(newline_subdivider())
            .post_subdivide(notebook_start_trim()),
            Matcher::legacy(
                "notebook_start_bare_magic_cell",
                |s| s.starts_with("-- Databricks notebook source"),
                bare_magic_cell!(r"-- Databricks notebook source(?:\r?\n)"),
                SyntaxKind::BareMagicCell,
            )
            .subdivider(newline_subdivider())
            .post_subdivide(notebook_start_trim()),
        ],
        "notebook_start",
    );

    // Match bare magic only at a cell boundary, so `%` elsewhere remains the
    // modulo operator (including at the start of a later SQL line).
    databricks.insert_lexer_matchers(
        vec![
            Matcher::legacy(
                "bare_magic_sql",
                starts_with_newline,
                r"(\r?\n)+-- COMMAND ----------(\r?\n)+%sql\b[^\r\n]*",
                SyntaxKind::InlineComment,
            )
            .subdivider(newline_subdivider())
            .post_subdivide(command_trim()),
            Matcher::legacy(
                "bare_magic_cell",
                starts_with_newline,
                bare_magic_cell!(r"(\r?\n)+-- COMMAND ----------(\r?\n)+"),
                SyntaxKind::BareMagicCell,
            )
            .subdivider(newline_subdivider())
            .post_subdivide(command_trim()),
        ],
        "inline_comment",
    );

    // Keep command delimiters as their own token while preserving their
    // surrounding newlines as whitespace tokens.
    databricks.patch_lexer_matchers(vec![
        Matcher::legacy(
            "command",
            starts_with_newline,
            r"(\r?\n){2}-- COMMAND ----------(\r?\n)",
            SyntaxKind::Command,
        )
        .subdivider(newline_subdivider())
        .post_subdivide(command_trim()),
    ]);

    databricks.add([
        (
            "CommandCellSegment".into(),
            TypedParser::new(SyntaxKind::Command, SyntaxKind::CommandCell)
                .to_matchable()
                .into(),
        ),
        (
            "NotebookStart".into(),
            TypedParser::new(SyntaxKind::NotebookStart, SyntaxKind::NotebookStart)
                .to_matchable()
                .into(),
        ),
        (
            "MagicSingleLineGrammar".into(),
            TypedParser::new(SyntaxKind::MagicSingleLine, SyntaxKind::MagicSingleLine)
                .to_matchable()
                .into(),
        ),
        (
            "MagicLineGrammar".into(),
            TypedParser::new(SyntaxKind::MagicLine, SyntaxKind::MagicLine)
                .to_matchable()
                .into(),
        ),
        (
            "MagicStartGrammar".into(),
            TypedParser::new(SyntaxKind::MagicStart, SyntaxKind::MagicStart)
                .to_matchable()
                .into(),
        ),
        (
            "BareMagicCellGrammar".into(),
            TypedParser::new(SyntaxKind::BareMagicCell, SyntaxKind::BareMagicCell)
                .to_matchable()
                .into(),
        ),
        (
            "VariableNameIdentifierSegment".into(),
            one_of(vec![
                Ref::new("NakedIdentifierSegment").to_matchable(),
                Ref::new("BackQuotedIdentifierSegment").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "MagicCellStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::MagicCellSegment, |_| {
                Sequence::new(vec![
                    Ref::new("NotebookStart").optional().to_matchable(),
                    one_of(vec![
                        // A line quoting another directive (e.g. %pip in a
                        // %md cell) still belongs to this cell.
                        AnyNumberOf::new(vec![
                            Ref::new("MagicLineGrammar").to_matchable(),
                            Ref::new("MagicSingleLineGrammar").to_matchable(),
                            Ref::new("MagicStartGrammar").to_matchable(),
                        ])
                        .config(|config| config.min_times(1))
                        .to_matchable(),
                        AnyNumberOf::new(vec![Ref::new("BareMagicCellGrammar").to_matchable()])
                            .to_matchable(),
                    ])
                    .config(|config| {
                        config.terminators =
                            vec![Ref::new("CommandCellSegment").optional().to_matchable()];
                        config.reset_terminators = true;
                    })
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "DoubleQuotedUDFBody".into(),
            TypedParser::new(SyntaxKind::DoubleQuote, SyntaxKind::UdfBody)
                .to_matchable()
                .into(),
        ),
        (
            "SingleQuotedUDFBody".into(),
            TypedParser::new(SyntaxKind::SingleQuote, SyntaxKind::UdfBody)
                .to_matchable()
                .into(),
        ),
        (
            "DollarQuotedUDFBody".into(),
            TypedParser::new(SyntaxKind::DollarQuote, SyntaxKind::UdfBody)
                .to_matchable()
                .into(),
        ),
        (
            "PipelineParameterSegment".into(),
            TypedParser::new(SyntaxKind::PipelineParameter, SyntaxKind::PipelineParameter)
                .to_matchable()
                .into(),
        ),
        (
            "RightArrowSegment".into(),
            StringParser::new("=>", SyntaxKind::RightArrow)
                .to_matchable()
                .into(),
        ),
        (
            "TryCastOperatorSegment".into(),
            StringParser::new("?::", SyntaxKind::TryCastingOperator)
                .to_matchable()
                .into(),
        ),
        (
            "NamedArgumentSegment".into(),
            NodeMatcher::new(SyntaxKind::NamedArgument, |_| {
                Sequence::new(vec![
                    Ref::new("VariableNameIdentifierSegment").to_matchable(),
                    Ref::new("RightArrowSegment").to_matchable(),
                    Ref::new("ExpressionSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "DatabricksFunctionDefinitionGrammar".into(),
            NodeMatcher::new(SyntaxKind::FunctionDefinition, |_| {
                Sequence::new(vec![
                    AnyNumberOf::new(vec![
                        Sequence::new(vec![
                            Ref::keyword("LANGUAGE").to_matchable(),
                            one_of(vec![
                                Ref::keyword("SQL").to_matchable(),
                                Ref::keyword("PYTHON").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        one_of(vec![
                            Ref::keyword("DETERMINISTIC").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("NOT").to_matchable(),
                                Ref::keyword("DETERMINISTIC").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("CommentClauseSegment").to_matchable(),
                        one_of(vec![
                            Sequence::new(vec![
                                Ref::keyword("CONTAINS").to_matchable(),
                                Ref::keyword("SQL").to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("READS").to_matchable(),
                                Ref::keyword("SQL").to_matchable(),
                                Ref::keyword("DATA").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("AS").to_matchable(),
                            one_of(vec![
                                Ref::new("DoubleQuotedUDFBody").to_matchable(),
                                Ref::new("SingleQuotedUDFBody").to_matchable(),
                                Ref::new("DollarQuotedUDFBody").to_matchable(),
                                Bracketed::new(vec![
                                    one_of(vec![
                                        Ref::new("SelectStatementSegment").to_matchable(),
                                        Ref::new("ExpressionSegment").to_matchable(),
                                    ])
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("RETURN").to_matchable(),
                            one_of(vec![
                                Ref::new("SetExpressionSegment").to_matchable(),
                                Ref::new("WithCompoundStatementSegment").to_matchable(),
                                Ref::new("SelectStatementSegment").to_matchable(),
                                Ref::new("ExpressionSegment").to_matchable(),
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
            "CreateDatabricksFunctionStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::CreateFunctionStatement, |_| {
                sparksql::sql_function_statement(
                    Ref::new("DatabricksFunctionDefinitionGrammar").to_matchable(),
                )
            })
            .to_matchable()
            .into(),
        ),
        (
            "PrincipalIdentifierSegment".into(),
            one_of(vec![
                Ref::new("NakedIdentifierSegment").to_matchable(),
                Ref::new("BackQuotedIdentifierSegment").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "SetOwnerGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("SET").optional().to_matchable(),
                Ref::keyword("OWNER").to_matchable(),
                Ref::keyword("TO").to_matchable(),
                Ref::new("PrincipalIdentifierSegment").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "PredictiveOptimizationGrammar".into(),
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("ENABLE").to_matchable(),
                    Ref::keyword("DISABLE").to_matchable(),
                    Ref::keyword("INHERIT").to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("PREDICTIVE").to_matchable(),
                Ref::keyword("OPTIMIZATION").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "SetTagOnGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("SET").to_matchable(),
                Ref::keyword("TAG").to_matchable(),
                Ref::keyword("ON").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "UnsetTagOnGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("UNSET").to_matchable(),
                Ref::keyword("TAG").to_matchable(),
                Ref::keyword("ON").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "SetTagsGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("SET").to_matchable(),
                Ref::keyword("TAGS").to_matchable(),
                Ref::new("BracketedPropertyListGrammar").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "UnsetTagsGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("UNSET").to_matchable(),
                Ref::keyword("TAGS").to_matchable(),
                Ref::new("BracketedPropertyNameListGrammar").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "ColumnDefaultGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("DEFAULT").to_matchable(),
                one_of(vec![
                    Ref::new("LiteralGrammar").to_matchable(),
                    Ref::new("FunctionSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "ConstraintOptionGrammar".into(),
            Sequence::new(vec![
                Sequence::new(vec![
                    Ref::keyword("ENABLE").to_matchable(),
                    Ref::keyword("NOVALIDATE").to_matchable(),
                ])
                .config(|config| config.optional())
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("NOT").to_matchable(),
                    Ref::keyword("ENFORCED").to_matchable(),
                ])
                .config(|config| config.optional())
                .to_matchable(),
                Ref::keyword("DEFERRABLE").optional().to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("INITIALLY").to_matchable(),
                    Ref::keyword("DEFERRED").to_matchable(),
                ])
                .config(|config| config.optional())
                .to_matchable(),
                one_of(vec![
                    Ref::keyword("NORELY").to_matchable(),
                    Ref::keyword("RELY").to_matchable(),
                ])
                .config(|config| config.optional())
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "ForeignKeyOptionGrammar".into(),
            Sequence::new(vec![
                Sequence::new(vec![
                    Ref::keyword("MATCH").to_matchable(),
                    Ref::keyword("FULL").to_matchable(),
                ])
                .config(|config| config.optional())
                .to_matchable(),
                any_set_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("ON").to_matchable(),
                        Ref::keyword("UPDATE").to_matchable(),
                        Ref::keyword("NO").to_matchable(),
                        Ref::keyword("ACTION").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("ON").to_matchable(),
                        Ref::keyword("DELETE").to_matchable(),
                        Ref::keyword("NO").to_matchable(),
                        Ref::keyword("ACTION").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "DropConstraintGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("DROP").to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        Ref::new("PrimaryKeyGrammar").to_matchable(),
                        Ref::new("IfExistsGrammar").optional().to_matchable(),
                        one_of(vec![
                            Ref::keyword("RESTRICT").to_matchable(),
                            Ref::keyword("CASCADE").to_matchable(),
                        ])
                        .config(|config| config.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::new("ForeignKeyGrammar").to_matchable(),
                        Ref::new("IfExistsGrammar").optional().to_matchable(),
                        Bracketed::new(vec![
                            Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()])
                                .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("CONSTRAINT").to_matchable(),
                        Ref::new("IfExistsGrammar").optional().to_matchable(),
                        Ref::new("ObjectReferenceSegment").to_matchable(),
                        one_of(vec![
                            Ref::keyword("RESTRICT").to_matchable(),
                            Ref::keyword("CASCADE").to_matchable(),
                        ])
                        .config(|config| config.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "AlterPartitionGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("PARTITION").to_matchable(),
                Bracketed::new(vec![
                    Delimited::new(vec![
                        AnyNumberOf::new(vec![
                            one_of(vec![
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                                Ref::new("SetClauseSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .config(|config| config.min_times = 1)
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "RowFilterClauseGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("ROW").to_matchable(),
                Ref::keyword("FILTER").to_matchable(),
                Ref::new("ObjectReferenceSegment").to_matchable(),
                Ref::keyword("ON").to_matchable(),
                Bracketed::new(vec![
                    Delimited::new(vec![
                        one_of(vec![
                            Ref::new("ColumnReferenceSegment").to_matchable(),
                            Ref::new("LiteralGrammar").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "PropertiesBackTickedIdentifierSegment".into(),
            RegexParser::new("`.+`", SyntaxKind::PropertiesNakedIdentifier)
                .to_matchable()
                .into(),
        ),
        (
            "MaskStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::MaskStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("MASK").to_matchable(),
                    Ref::new("FunctionNameSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("USING").to_matchable(),
                        Ref::keyword("COLUMNS").to_matchable(),
                        Bracketed::new(vec![
                            AnyNumberOf::new(vec![
                                one_of(vec![
                                    Ref::new("ColumnReferenceSegment").to_matchable(),
                                    Ref::new("ExpressionSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        // A reference to a catalog.
        // https://docs.databricks.com/data-governance/unity-catalog/create-catalogs.html
        (
            "CatalogReferenceSegment".into(),
            NodeMatcher::new(SyntaxKind::CatalogReference, |_| {
                one_of(vec![
                    Delimited::new(vec![
                        one_of(vec![
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            Ref::new("IdentifierClauseSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|config| {
                        config.delimiter(Ref::new("ObjectReferenceDelimiterGrammar"));
                        config.terminators =
                            vec![Ref::new("ObjectReferenceTerminatorGrammar").to_matchable()];
                        config.disallow_gaps();
                    })
                    .to_matchable(),
                    Ref::new("ParameterizedSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        // An `ALTER CATALOG` statement.
        // https://docs.databricks.com/sql/language-manual/sql-ref-syntax-ddl-alter-catalog.html
        (
            "AlterCatalogStatementSegment".into(),
            Sequence::new(vec![
                Ref::keyword("ALTER").to_matchable(),
                Ref::keyword("CATALOG").to_matchable(),
                Ref::new("CatalogReferenceSegment").to_matchable(),
                one_of(vec![
                    Ref::new("SetOwnerGrammar").to_matchable(),
                    Ref::new("SetTagsGrammar").to_matchable(),
                    Ref::new("UnsetTagsGrammar").to_matchable(),
                    Ref::new("PredictiveOptimizationGrammar").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        // A `CREATE CATALOG` statement.
        // https://docs.databricks.com/sql/language-manual/sql-ref-syntax-ddl-create-catalog.html
        (
            "CreateCatalogStatementSegment".into(),
            Sequence::new(vec![
                Ref::keyword("CREATE").to_matchable(),
                Ref::keyword("CATALOG").to_matchable(),
                Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                Ref::new("CatalogReferenceSegment").to_matchable(),
                // The managed location and comment clauses may appear in either order.
                any_set_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("MANAGED").to_matchable(),
                        Ref::keyword("LOCATION").to_matchable(),
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("CommentGrammar").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        // A `DROP CATALOG` statement.
        // https://docs.databricks.com/sql/language-manual/sql-ref-syntax-ddl-drop-catalog.html
        (
            "DropCatalogStatementSegment".into(),
            Sequence::new(vec![
                Ref::keyword("DROP").to_matchable(),
                Ref::keyword("CATALOG").to_matchable(),
                Ref::new("IfExistsGrammar").optional().to_matchable(),
                Ref::new("CatalogReferenceSegment").to_matchable(),
                Ref::new("DropBehaviorGrammar").optional().to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        // A `USE CATALOG` statement.
        // https://docs.databricks.com/sql/language-manual/sql-ref-syntax-ddl-use-catalog.html
        (
            "UseCatalogStatementSegment".into(),
            Sequence::new(vec![
                Ref::keyword("USE").to_matchable(),
                Ref::keyword("CATALOG").to_matchable(),
                Ref::new("CatalogReferenceSegment").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        // A `USE DATABASE` statement.
        // https://docs.databricks.com/sql/language-manual/sql-ref-syntax-ddl-usedb.html
        (
            "UseDatabaseStatementSegment".into(),
            Sequence::new(vec![
                Ref::keyword("USE").to_matchable(),
                one_of(vec![
                    Ref::keyword("DATABASE").to_matchable(),
                    Ref::keyword("SCHEMA").to_matchable(),
                ])
                .config(|config| {
                    config.optional();
                })
                .to_matchable(),
                Ref::new("DatabaseReferenceSegment").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        // A `SET TIME ZONE` statement.
        // https://docs.databricks.com/sql/language-manual/sql-ref-syntax-aux-conf-mgmt-set-timezone.html
        (
            "SetTimeZoneStatementSegment".into(),
            Sequence::new(vec![
                Ref::keyword("SET").to_matchable(),
                Ref::keyword("TIME").to_matchable(),
                Ref::keyword("ZONE").to_matchable(),
                one_of(vec![
                    Ref::keyword("LOCAL").to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    Ref::new("IntervalExpressionSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        // An `OPTIMIZE` statement.
        // https://docs.databricks.com/en/sql/language-manual/delta-optimize.html
        (
            "OptimizeTableStatementSegment".into(),
            Sequence::new(vec![
                Ref::keyword("OPTIMIZE").to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("WHERE").to_matchable(),
                    Ref::new("ExpressionSegment").to_matchable(),
                ])
                .config(|config| {
                    config.optional();
                })
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ZORDER").to_matchable(),
                    Ref::keyword("BY").to_matchable(),
                    Bracketed::new(vec![
                        Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()])
                            .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|config| {
                    config.optional();
                })
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            // A reference to a database.
            "DatabaseReferenceSegment".into(),
            Ref::new("ObjectReferenceSegment").to_matchable().into(),
        ),
        (
            // A reference to an table, CTE, subquery or alias.
            "TableReferenceSegment".into(),
            NodeMatcher::new(SyntaxKind::TableReference, |_| {
                Ref::new("ObjectReferenceSegment").to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            // A reference to a schema.
            "SchemaReferenceSegment".into(),
            Ref::new("ObjectReferenceSegment").to_matchable().into(),
        ),
        (
            "WithinGroupClauseSegment".into(),
            NodeMatcher::new(SyntaxKind::WithingroupClause, |_| {
                Sequence::new(vec![
                    Ref::keyword("WITHIN").to_matchable(),
                    Ref::keyword("GROUP").to_matchable(),
                    Bracketed::new(vec![Ref::new("OrderByClauseSegment").to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "IdentifierClauseSegment".into(),
            NodeMatcher::new(SyntaxKind::IdentifierClauseSegment, |_| {
                Sequence::new(vec![
                    Ref::keyword("IDENTIFIER").to_matchable(),
                    Bracketed::new(vec![Ref::new("ExpressionSegment").to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            // Alter Volume Statement.
            // https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-ddl-alter-volume.html
            "AlterVolumeStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::AlterVolumeStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("ALTER").to_matchable(),
                    Ref::keyword("VOLUME").to_matchable(),
                    Ref::new("VolumeReferenceSegment").to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("RENAME").to_matchable(),
                            Ref::keyword("TO").to_matchable(),
                            Ref::new("VolumeReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("SetOwnerGrammar").to_matchable(),
                        Ref::new("SetTagsGrammar").to_matchable(),
                        Ref::new("UnsetTagsGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            // Create Volume Statement.
            // https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-ddl-create-volume.html
            "CreateVolumeStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::CreateVolumeStatement, |_| {
                one_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("CREATE").to_matchable(),
                        Ref::keyword("VOLUME").to_matchable(),
                        Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                        Ref::new("VolumeReferenceSegment").to_matchable(),
                        Ref::new("CommentGrammar").optional().to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("CREATE").to_matchable(),
                        Ref::keyword("EXTERNAL").to_matchable(),
                        Ref::keyword("VOLUME").to_matchable(),
                        Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                        Ref::new("VolumeReferenceSegment").to_matchable(),
                        Ref::new("LocationGrammar").to_matchable(),
                        Ref::new("CommentGrammar").optional().to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            // Drop Volume Statement.
            // https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-ddl-drop-volume.html
            "DropVolumeStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::DropVolumeStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    Ref::keyword("VOLUME").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    Ref::new("VolumeReferenceSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "VolumeReferenceSegment".into(),
            NodeMatcher::new(SyntaxKind::VolumeReference, |_| {
                Ref::new("ObjectReferenceSegment").to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            // https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-aux-describe-volume.html
            "DescribeObjectGrammar".into(),
            sparksql::dialect(None)
                .grammar("DescribeObjectGrammar")
                .copy(
                    Some(vec![
                        Sequence::new(vec![
                            Ref::keyword("VOLUME").to_matchable(),
                            Ref::new("VolumeReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ]),
                    Some(0),
                    None,
                    None,
                    Vec::new(),
                    false,
                )
                .into(),
        ),
        (
            // A `DECLARE [OR REPLACE] VARIABLE` statement.
            // https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-ddl-declare-variable.html
            "DeclareOrReplaceVariableStatementSegment".into(),
            Sequence::new(vec![
                Ref::keyword("DECLARE").to_matchable(),
                Ref::new("OrReplaceGrammar").optional().to_matchable(),
                Ref::keyword("VARIABLE").optional().to_matchable(),
                Delimited::new(vec![Ref::new("SingleIdentifierGrammar").to_matchable()])
                    .to_matchable(),
                Ref::new("DatatypeSegment").optional().to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
                        Ref::new("EqualsSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("ExpressionSegment").to_matchable(),
                ])
                .config(|config| {
                    config.optional();
                })
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "ParameterizedSegment".into(),
            NodeMatcher::new(SyntaxKind::ParameterizedExpression, |_| {
                one_of(vec![
                    Sequence::new(vec![
                        Ref::new("ColonSegment").to_matchable(),
                        Ref::new("NakedIdentifierSegment").to_matchable(),
                    ])
                    .allow_gaps(false)
                    .to_matchable(),
                    Ref::new("PipelineParameterSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            // A `SET VARIABLE` statement used to set session variables.
            // https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-aux-set-variable.html
            "SetVariableStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::SetVariableStatement, |_| {
                let set_kv_pair = Sequence::new(vec![
                    Delimited::new(vec![
                        Ref::new("VariableNameIdentifierSegment").to_matchable(),
                        Ref::new("EqualsSegment").to_matchable(),
                        one_of(vec![
                            Ref::keyword("DEFAULT").to_matchable(),
                            optionally_bracketed(vec![
                                Ref::new("ExpressionSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable();
                let set_bracketed = Sequence::new(vec![
                    Bracketed::new(vec![
                        Ref::new("VariableNameIdentifierSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("EqualsSegment").to_matchable(),
                    Bracketed::new(vec![
                        one_of(vec![
                            Ref::new("SelectStatementSegment").to_matchable(),
                            Ref::new("ValuesClauseSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable();

                Sequence::new(vec![
                    Ref::keyword("SET").to_matchable(),
                    one_of(vec![
                        Ref::keyword("VAR").to_matchable(),
                        Ref::keyword("VARIABLE").to_matchable(),
                    ])
                    .to_matchable(),
                    one_of(vec![set_kv_pair, set_bracketed]).to_matchable(),
                ])
                .allow_gaps(true)
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        // `COMMENT ON` statement.
        // https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-ddl-comment.html
        (
            "CommentOnStatementSegment".into(),
            Sequence::new(vec![
                Ref::keyword("COMMENT").to_matchable(),
                Ref::keyword("ON").to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("CATALOG").to_matchable(),
                        Ref::new("CatalogReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("DATABASE").to_matchable(),
                            Ref::keyword("SCHEMA").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("DatabaseReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("TABLE").to_matchable(),
                        Ref::new("TableReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("VOLUME").to_matchable(),
                        Ref::new("VolumeReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("COLUMN").to_matchable(),
                        Ref::new("ColumnReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    // TODO Split out individual items if they have references
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("CONNECTION").to_matchable(),
                            Ref::keyword("PROVIDER").to_matchable(),
                            Ref::keyword("RECIPIENT").to_matchable(),
                            Ref::keyword("SHARE").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("ObjectReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("IS").to_matchable(),
                one_of(vec![
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    Ref::keyword("NULL").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            // An `UNSET TAG ON` statement.
            // https://docs.databricks.com/aws/en/sql/language-manual/sql-ref-syntax-ddl-set-tag
            "UnsetTagStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::TagStatement, |_| {
                Sequence::new(vec![
                    Ref::new("UnsetTagOnGrammar").to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("CATALOG").to_matchable(),
                            Ref::new("CatalogReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("DATABASE").to_matchable(),
                                Ref::keyword("SCHEMA").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("DatabaseReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("TABLE").to_matchable(),
                                Ref::keyword("VIEW").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("TableReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("VOLUME").to_matchable(),
                            Ref::new("VolumeReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("COLUMN").to_matchable(),
                            Ref::new("ColumnReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    one_of(vec![
                        Ref::new("BackQuotedIdentifierSegment").to_matchable(),
                        Ref::new("NakedIdentifierSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            // A `SET TAG ON` statement.
            // https://docs.databricks.com/aws/en/sql/language-manual/sql-ref-syntax-ddl-set-tag
            "TagStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::TagStatement, |_| {
                Sequence::new(vec![
                    Ref::new("SetTagOnGrammar").to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("CATALOG").to_matchable(),
                            Ref::new("CatalogReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("DATABASE").to_matchable(),
                                Ref::keyword("SCHEMA").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("DatabaseReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("TABLE").to_matchable(),
                                Ref::keyword("VIEW").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("TableReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("VOLUME").to_matchable(),
                            Ref::new("VolumeReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("COLUMN").to_matchable(),
                            Ref::new("ColumnReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    one_of(vec![
                        Ref::new("BackQuotedIdentifierSegment").to_matchable(),
                        Ref::new("NakedIdentifierSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::new("EqualsSegment").to_matchable(),
                        one_of(vec![
                            Ref::new("BackQuotedIdentifierSegment").to_matchable(),
                            Ref::new("NakedIdentifierSegment").to_matchable(),
                        ])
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
            // `CREATE GOVERNED TAG` statement.
            // https://docs.databricks.com/aws/en/sql/language-manual/sql-ref-syntax-ddl-create-governed-tag
            "CreateGovernedTagStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::Statement, |_| {
                Sequence::new(vec![
                    Ref::keyword("CREATE").to_matchable(),
                    Ref::keyword("GOVERNED").to_matchable(),
                    Ref::keyword("TAG").to_matchable(),
                    one_of(vec![
                        Ref::new("BackQuotedIdentifierSegment").to_matchable(),
                        Ref::new("NakedIdentifierSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("VALUES").to_matchable(),
                        Bracketed::new(vec![
                            Delimited::new(vec![Ref::new("QuotedLiteralSegment").to_matchable()])
                                .to_matchable(),
                        ])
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
            // `CREATE POLICY` statement.
            // https://docs.databricks.com/aws/en/sql/language-manual/sql-ref-syntax-ddl-create-policy
            "CreatePolicyStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::Statement, |_| {
                let principal = || {
                    one_of(vec![
                        Ref::new("BackQuotedIdentifierSegment").to_matchable(),
                        Ref::new("NakedIdentifierSegment").to_matchable(),
                    ])
                    .to_matchable()
                };

                let match_column_item = Sequence::new(vec![
                    Ref::new("ExpressionSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("AS").optional().to_matchable(),
                        Ref::new("NakedIdentifierSegment").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable();

                let common_tail = vec![
                    Ref::keyword("TO").to_matchable(),
                    Delimited::new(vec![principal()]).to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("EXCEPT").to_matchable(),
                        Delimited::new(vec![principal()]).to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Ref::keyword("FOR").to_matchable(),
                    Ref::keyword("TABLES").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("WHEN").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("MATCH").to_matchable(),
                        Ref::keyword("COLUMNS").to_matchable(),
                        Delimited::new(vec![match_column_item]).to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ];

                let mut column_mask_seq = vec![
                    Ref::keyword("COLUMN").to_matchable(),
                    Ref::keyword("MASK").to_matchable(),
                    Ref::new("FunctionNameSegment").to_matchable(),
                ];
                column_mask_seq.extend(common_tail.clone());
                column_mask_seq.extend(vec![
                    Ref::keyword("ON").to_matchable(),
                    Ref::keyword("COLUMN").to_matchable(),
                    Ref::new("NakedIdentifierSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("USING").to_matchable(),
                        Ref::keyword("COLUMNS").to_matchable(),
                        Bracketed::new(vec![
                            Delimited::new(vec![Ref::new("ExpressionSegment").to_matchable()])
                                .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ]);

                let mut row_filter_seq = vec![
                    Ref::keyword("ROW").to_matchable(),
                    Ref::keyword("FILTER").to_matchable(),
                    Ref::new("FunctionNameSegment").to_matchable(),
                ];
                row_filter_seq.extend(common_tail);
                row_filter_seq.push(
                    Sequence::new(vec![
                        Ref::keyword("USING").to_matchable(),
                        Ref::keyword("COLUMNS").to_matchable(),
                        Bracketed::new(vec![
                            Delimited::new(vec![Ref::new("ExpressionSegment").to_matchable()])
                                .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                );

                Sequence::new(vec![
                    Ref::keyword("CREATE").to_matchable(),
                    Ref::new("OrReplaceGrammar").optional().to_matchable(),
                    Ref::keyword("POLICY").to_matchable(),
                    Ref::new("ObjectReferenceSegment").to_matchable(),
                    Ref::keyword("ON").to_matchable(),
                    one_of(vec![
                        Ref::keyword("METASTORE").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("CATALOG").to_matchable(),
                            Ref::new("CatalogReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("SCHEMA").to_matchable(),
                            Ref::new("DatabaseReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("TABLE").to_matchable(),
                            Ref::new("TableReferenceSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("CommentGrammar").optional().to_matchable(),
                    one_of(vec![
                        Sequence::new(column_mask_seq).to_matchable(),
                        Sequence::new(row_filter_seq).to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        // https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-aux-show-schemas.html
        // Differences between this and the SparkSQL version:
        // - Support for `FROM`|`IN` at the catalog level
        // - `LIKE` keyword is optional
        (
            "ShowDatabasesSchemasGrammar".into(),
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("DATABASES").to_matchable(),
                    Ref::keyword("SCHEMAS").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("FROM").to_matchable(),
                        Ref::keyword("IN").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("DatabaseReferenceSegment").to_matchable(),
                ])
                .config(|config| {
                    config.optional();
                })
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("LIKE").optional().to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                ])
                .config(|config| {
                    config.optional();
                })
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        // Show Functions Statement
        // https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-aux-show-functions.html
        //
        // Represents the grammar part after the show
        //
        // Differences between this and the SparkSQL version:
        // - Support for `FROM`|`IN` at the schema level
        // - `LIKE` keyword is optional
        (
            "ShowFunctionsGrammar".into(),
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("USER").to_matchable(),
                    Ref::keyword("SYSTEM").to_matchable(),
                    Ref::keyword("ALL").to_matchable(),
                ])
                .config(|config| {
                    config.optional();
                })
                .to_matchable(),
                Ref::keyword("FUNCTIONS").to_matchable(),
                Sequence::new(vec![
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("FROM").to_matchable(),
                            Ref::keyword("IN").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("DatabaseReferenceSegment").to_matchable(),
                    ])
                    .config(|config| {
                        config.optional();
                    })
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("LIKE").optional().to_matchable(),
                        one_of(vec![
                            // qualified function from a database
                            Sequence::new(vec![
                                Ref::new("DatabaseReferenceSegment").to_matchable(),
                                Ref::new("DotSegment").to_matchable(),
                                Ref::new("FunctionNameSegment").to_matchable(),
                            ])
                            .config(|config| {
                                config.disallow_gaps();
                            })
                            .to_matchable(),
                            // non-qualified function
                            Ref::new("FunctionNameSegment").to_matchable(),
                            // Regex/like string
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|config| {
                        config.optional();
                    })
                    .to_matchable(),
                ])
                .config(|config| {
                    config.optional();
                })
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        //     # https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-aux-show-tables.html
        //     # Differences between this and the SparkSQL version:
        //     # - `LIKE` keyword is optional
        (
            "ShowTablesGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("TABLES").to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("FROM").to_matchable(),
                        Ref::keyword("IN").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("DatabaseReferenceSegment").to_matchable(),
                ])
                .config(|config| {
                    config.optional();
                })
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("LIKE").optional().to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                ])
                .config(|config| {
                    config.optional();
                })
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        // https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-aux-show-views.html
        // Only difference between this and the SparkSQL version:
        // - `LIKE` keyword is optional
        (
            "ShowViewsGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("VIEWS").to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("FROM").to_matchable(),
                        Ref::keyword("IN").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("DatabaseReferenceSegment").to_matchable(),
                ])
                .config(|config| {
                    config.optional();
                })
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("LIKE").optional().to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                ])
                .config(|config| {
                    config.optional();
                })
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        // https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-aux-show-volumes.html
        (
            "ShowObjectGrammar".into(),
            sparksql::raw_dialect()
                .grammar("ShowObjectGrammar")
                .copy(
                    Some(vec![
                        Sequence::new(vec![
                            Ref::keyword("VOLUMES").to_matchable(),
                            Sequence::new(vec![
                                one_of(vec![
                                    Ref::keyword("FROM").to_matchable(),
                                    Ref::keyword("IN").to_matchable(),
                                ])
                                .to_matchable(),
                                Ref::new("DatabaseReferenceSegment").to_matchable(),
                            ])
                            .config(|config| {
                                config.optional();
                            })
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("LIKE").optional().to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                            ])
                            .config(|config| {
                                config.optional();
                            })
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("GRANTS").to_matchable(),
                                Ref::keyword("GRANT").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("RoleReferenceSegment").optional().to_matchable(),
                            Ref::keyword("ON").to_matchable(),
                            Ref::new("AccessObjectSegment").to_matchable(),
                        ])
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
            "LocationWithCredentialGrammar".into(),
            Sequence::new(vec![
                Ref::keyword("LOCATION").to_matchable(),
                Ref::new("QuotedLiteralSegment").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("WITH").to_matchable(),
                    Bracketed::new(vec![
                        Ref::keyword("CREDENTIAL").to_matchable(),
                        Ref::new("PrincipalIdentifierSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|config| config.optional())
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
        (
            "CreateTableUsingStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::CreateTableUsingStatement, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Sequence::new(vec![
                            Sequence::new(vec![
                                Ref::keyword("CREATE").to_matchable(),
                                Ref::keyword("OR").optional().to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::keyword("REPLACE").to_matchable(),
                            Ref::keyword("TABLE").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("CREATE").to_matchable(),
                            Ref::keyword("EXTERNAL").optional().to_matchable(),
                            Ref::keyword("TABLE").to_matchable(),
                            Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("TableReferenceSegment").to_matchable(),
                    Ref::new("TableSpecificationSegment")
                        .optional()
                        .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("USING").to_matchable(),
                        Ref::new("DataSourceFormatSegment").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                    AnyNumberOf::new(vec![Ref::new("TableClausesSegment").to_matchable()])
                        .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("AS").to_matchable(),
                        one_of(vec![
                            Ref::new("SelectStatementSegment").to_matchable(),
                            Ref::new("ValuesClauseSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        // https://docs.databricks.com/aws/en/sql/language-manual/delta-clone
        (
            "CreateTableCloneStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::CreateTableCloneStatement, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Sequence::new(vec![
                            Sequence::new(vec![
                                Ref::keyword("CREATE").to_matchable(),
                                Ref::keyword("OR").to_matchable(),
                            ])
                            .config(|config| config.optional())
                            .to_matchable(),
                            Ref::keyword("REPLACE").to_matchable(),
                            Ref::keyword("TABLE").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("CREATE").to_matchable(),
                            Ref::keyword("TABLE").to_matchable(),
                            Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("TableReferenceSegment").to_matchable(),
                    one_of(vec![
                        Ref::keyword("SHALLOW").to_matchable(),
                        Ref::keyword("DEEP").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                    Ref::keyword("CLONE").to_matchable(),
                    Ref::new("TableReferenceSegment").to_matchable(),
                    Ref::new("TablePropertiesGrammar").optional().to_matchable(),
                    Ref::new("LocationGrammar").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "TableSpecificationSegment".into(),
            NodeMatcher::new(SyntaxKind::TableSpecificationSegment, |_| {
                Bracketed::new(vec![
                    Delimited::new(vec![
                        Sequence::new(vec![
                            Ref::new("ColumnReferenceSegment").to_matchable(),
                            Ref::new("DatatypeSegment").to_matchable(),
                            AnyNumberOf::new(vec![
                                Ref::new("ColumnPropertiesSegment").to_matchable(),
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
            "ColumnPropertiesSegment".into(),
            NodeMatcher::new(SyntaxKind::ColumnPropertiesSegment, |_| {
                one_of(vec![
                    Ref::new("NotNullGrammar").to_matchable(),
                    Ref::new("ColumnGeneratedGrammar").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
                        Ref::new("ColumnConstraintDefaultGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("CollateGrammar").to_matchable(),
                    Ref::new("CommentGrammar").to_matchable(),
                    Ref::new("ColumnConstraintSegment").to_matchable(),
                    Ref::new("MaskStatementSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "TableClausesSegment".into(),
            NodeMatcher::new(SyntaxKind::TableClausesSegment, |_| {
                one_of(vec![
                    Ref::new("PartitionClauseSegment").to_matchable(),
                    Ref::new("TableClusterByClauseSegment").to_matchable(),
                    Ref::new("LocationWithCredentialGrammar").to_matchable(),
                    Ref::new("OptionsGrammar").to_matchable(),
                    Ref::new("CommentGrammar").to_matchable(),
                    Ref::new("TablePropertiesGrammar").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("WITH").to_matchable(),
                        Ref::new("RowFilterClauseGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        // https://docs.databricks.com/aws/en/sql/language-manual/sql-ref-syntax-dml-insert-into#insert-using-the-by-name-clause
        (
            "InsertBracketedColumnReferenceListGrammar".into(),
            one_of(vec![
                Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("BY").to_matchable(),
                    Ref::keyword("NAME").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
    ]);

    // Databricks documents an optional MATERIALIZED keyword on DROP VIEW:
    // https://docs.databricks.com/aws/en/sql/language-manual/sql-ref-syntax-ddl-drop-view
    databricks.replace_grammar(
        "DropViewStatementSegment",
        Sequence::new(vec![
            Ref::keyword("DROP").to_matchable(),
            Ref::keyword("MATERIALIZED").optional().to_matchable(),
            Ref::keyword("VIEW").to_matchable(),
            Ref::new("IfExistsGrammar").optional().to_matchable(),
            Ref::new("TableReferenceSegment").to_matchable(),
            Ref::new("DropBehaviorGrammar").optional().to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "CollateGrammar",
        Sequence::new(vec![
            Ref::keyword("COLLATE").to_matchable(),
            Ref::new("CollationReferenceSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "ShorthandCastSegment",
        Sequence::new(vec![
            one_of(vec![
                Ref::new("Expression_D_Grammar").to_matchable(),
                Ref::new("CaseExpressionSegment").to_matchable(),
            ])
            .to_matchable(),
            AnyNumberOf::new(vec![
                Sequence::new(vec![
                    one_of(vec![
                        Ref::new("CastOperatorSegment").to_matchable(),
                        Ref::new("TryCastOperatorSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("DatatypeSegment").to_matchable(),
                    Ref::new("TimeZoneGrammar").optional().to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.min_times(1))
            .to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "PostFunctionGrammar",
        raw_sparksql.grammar("PostFunctionGrammar").copy(
            Some(vec![Ref::new("WithinGroupClauseSegment").to_matchable()]),
            None,
            None,
            None,
            Vec::new(),
            false,
        ),
    );

    databricks.replace_grammar(
        "SingleIdentifierGrammar",
        raw_sparksql.grammar("SingleIdentifierGrammar").copy(
            Some(vec![Ref::new("ParameterizedSegment").to_matchable()]),
            None,
            None,
            None,
            Vec::new(),
            false,
        ),
    );

    databricks.replace_grammar(
        "LiteralGrammar",
        raw_sparksql.grammar("LiteralGrammar").copy(
            Some(vec![Ref::new("ParameterizedSegment").to_matchable()]),
            None,
            None,
            None,
            Vec::new(),
            false,
        ),
    );

    databricks.replace_grammar(
        "LimitClauseSegment",
        Sequence::new(vec![
            Ref::keyword("LIMIT").to_matchable(),
            MetaSegment::indent().to_matchable(),
            one_of(vec![
                Ref::new("NumericLiteralSegment").to_matchable(),
                Ref::keyword("ALL").to_matchable(),
                Ref::new("FunctionSegment").to_matchable(),
                Ref::new("ParameterizedSegment").to_matchable(),
            ])
            .to_matchable(),
            MetaSegment::dedent().to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "MergeInsertClauseSegment",
        Sequence::new(vec![
            Ref::keyword("INSERT").to_matchable(),
            one_of(vec![
                Ref::new("WildcardExpressionSegment").to_matchable(),
                Sequence::new(vec![
                    MetaSegment::indent().to_matchable(),
                    Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                    MetaSegment::dedent().to_matchable(),
                    Ref::keyword("VALUES").to_matchable(),
                    Bracketed::new(vec![
                        Delimited::new(vec![Ref::new("ExpressionSegment").to_matchable()])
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

    databricks.replace_grammar(
        "DelimiterGrammar",
        one_of(vec![
            Ref::new("SemicolonSegment").to_matchable(),
            Ref::new("CommandCellSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    // A Lakeflow pipeline may mark a streaming table PRIVATE, so that it is
    // visible inside the pipeline but not published to the catalog:
    //   CREATE [ OR REFRESH ] [ PRIVATE ] STREAMING TABLE table_name ...
    // Materialized views already accept it; streaming tables are defined by
    // the shared SparkSQL TableDefinitionSegment, so Databricks widens it here
    // rather than adding Databricks-only syntax to SparkSQL.
    //
    // PRIVATE is bound to STREAMING rather than inserted as a separate
    // optional keyword: STREAMING is itself optional, so an independent
    // PRIVATE would also accept `CREATE PRIVATE TABLE`, which is not valid.
    // https://docs.databricks.com/aws/en/ldp/developer/ldp-sql-ref-create-streaming-table
    databricks.replace_grammar(
        "TableDefinitionSegment",
        sparksql::dialect(None)
            .grammar("TableDefinitionSegment")
            .copy(
                Some(vec![
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("PRIVATE").to_matchable(),
                            Ref::keyword("STREAMING").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::keyword("STREAMING").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                ]),
                None,
                Some(Ref::keyword("STREAMING").optional().to_matchable()),
                Some(vec![Ref::keyword("STREAMING").optional().to_matchable()]),
                Vec::new(),
                false,
            ),
    );

    // Only a streaming table can declare an inline pipeline flow.
    databricks.replace_grammar(
        "CreateTableStatementSegment",
        Sequence::new(vec![
            Ref::keyword("CREATE").to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::new("OrRefreshGrammar").optional().to_matchable(),
                    Ref::keyword("PRIVATE").optional().to_matchable(),
                    Ref::keyword("STREAMING").to_matchable(),
                    Ref::new("TableDefinitionSegment").to_matchable(),
                    Ref::new("FlowClauseSegment").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("TableDefinitionSegment").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "NotNullGrammar",
        Sequence::new(vec![
            Ref::keyword("NOT").to_matchable(),
            Ref::keyword("NULL").to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "PreTableFunctionKeywordsGrammar",
        Ref::keyword("STREAM").to_matchable(),
    );

    databricks.replace_grammar(
        "FromExpressionElementSegment",
        Sequence::new(vec![
            Ref::new("PreTableFunctionKeywordsGrammar")
                .optional()
                .to_matchable(),
            optionally_bracketed(vec![Ref::new("TableExpressionSegment").to_matchable()])
                .to_matchable(),
            Ref::new("SamplingExpressionSegment")
                .optional()
                .to_matchable(),
            Ref::new("PostTableExpressionGrammar")
                .optional()
                .to_matchable(),
            Ref::new("AliasExpressionSegment")
                .exclude(one_of(vec![
                    Ref::new("FromClauseTerminatorGrammar").to_matchable(),
                    Ref::new("JoinLikeClauseGrammar").to_matchable(),
                    LookaheadExclude::new("WITH", "(").to_matchable(),
                ]))
                .optional()
                .to_matchable(),
            AnyNumberOf::new(vec![Ref::new("LateralViewClauseSegment").to_matchable()])
                .to_matchable(),
            Ref::new("NamedWindowSegment").optional().to_matchable(),
            Ref::new("PostTableExpressionGrammar")
                .optional()
                .to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "PostTableExpressionGrammar",
        Sequence::new(vec![
            Ref::keyword("WITH").to_matchable(),
            Bracketed::new(vec![
                Delimited::new(vec![
                    Sequence::new(vec![
                        Ref::new("NakedIdentifierSegment").to_matchable(),
                        Sequence::new(vec![
                            Ref::new("EqualsSegment").to_matchable(),
                            one_of(vec![
                                Ref::new("LiteralGrammar").to_matchable(),
                                Ref::new("NakedIdentifierSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .config(|this| this.optional())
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

    databricks.replace_grammar(
        "FunctionNameIdentifierSegment",
        one_of(vec![
            TypedParser::new(SyntaxKind::Word, SyntaxKind::FunctionNameIdentifier).to_matchable(),
            Ref::new("BackQuotedIdentifierSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "FunctionNameSegment",
        Sequence::new(vec![
            AnyNumberOf::new(vec![
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("DotSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|config| config.terminators = vec![Ref::new("BracketedSegment").to_matchable()])
            .to_matchable(),
            Ref::new("FunctionNameIdentifierSegment").to_matchable(),
        ])
        .terminators(vec![Ref::new("BracketedSegment").to_matchable()])
        .allow_gaps(false)
        .to_matchable(),
    );

    databricks.replace_grammar(
        "ColumnConstraintSegment",
        Sequence::new(vec![
            Sequence::new(vec![
                Ref::keyword("CONSTRAINT").to_matchable(),
                Ref::new("ObjectReferenceSegment").to_matchable(),
            ])
            .config(|config| config.optional())
            .to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::new("PrimaryKeyGrammar").to_matchable(),
                    Ref::new("ConstraintOptionGrammar")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::new("ForeignKeyGrammar").optional().to_matchable(),
                    Ref::keyword("REFERENCES").to_matchable(),
                    Ref::new("TableReferenceSegment").to_matchable(),
                    Ref::new("BracketedColumnReferenceListGrammar")
                        .optional()
                        .to_matchable(),
                    one_of(vec![
                        Ref::new("ForeignKeyOptionGrammar").to_matchable(),
                        Ref::new("ConstraintOptionGrammar").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "ColumnFieldDefinitionSegment",
        Sequence::new(vec![
            Ref::new("ColumnReferenceSegment").to_matchable(),
            Ref::new("DatatypeSegment").to_matchable(),
            Bracketed::new(vec![Anything::new().to_matchable()])
                .config(|config| config.optional())
                .to_matchable(),
            AnyNumberOf::new(vec![
                Ref::new("ColumnPropertiesSegment").to_matchable(),
                Ref::new("ColumnConstraintSegment").to_matchable(),
                Ref::new("ColumnDefaultGrammar").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    // https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-ddl-create-table-using.html
    databricks.replace_grammar(
        "ColumnGeneratedGrammar",
        one_of(vec![
            Sequence::new(vec![
                Ref::keyword("GENERATED").to_matchable(),
                Ref::keyword("ALWAYS").to_matchable(),
                Ref::keyword("AS").to_matchable(),
                Bracketed::new(vec![
                    one_of(vec![
                        Ref::new("FunctionSegment").to_matchable(),
                        Ref::new("BareFunctionSegment").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("GENERATED").to_matchable(),
                one_of(vec![
                    Ref::keyword("ALWAYS").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("BY").to_matchable(),
                        Ref::keyword("DEFAULT").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("AS").to_matchable(),
                Ref::keyword("IDENTITY").to_matchable(),
                Bracketed::new(vec![
                    Sequence::new(vec![
                        Ref::keyword("START").to_matchable(),
                        Ref::keyword("WITH").to_matchable(),
                        Ref::new("NumericLiteralSegment").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("INCREMENT").to_matchable(),
                        Ref::keyword("BY").to_matchable(),
                        Ref::new("NumericLiteralSegment").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                ])
                .config(|config| config.optional())
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "TableClusterByClauseSegment",
        Sequence::new(vec![
            Ref::keyword("CLUSTER").to_matchable(),
            Ref::keyword("BY").to_matchable(),
            MetaSegment::indent().to_matchable(),
            one_of(vec![
                Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                Ref::keyword("AUTO").to_matchable(),
                Ref::keyword("NONE").to_matchable(),
            ])
            .to_matchable(),
            MetaSegment::dedent().to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "FunctionContentsExpressionGrammar",
        raw_sparksql
            .grammar("FunctionContentsExpressionGrammar")
            .copy(
                Some(vec![Ref::new("NamedArgumentSegment").to_matchable()]),
                None,
                None,
                None,
                Vec::new(),
                false,
            ),
    );

    databricks.replace_grammar(
        "PropertiesNakedIdentifierSegment",
        RegexParser::new("[A-Z_][A-Z0-9_]*", SyntaxKind::PropertiesNakedIdentifier).to_matchable(),
    );

    databricks.replace_grammar(
        "PropertyNameSegment",
        Sequence::new(vec![
            one_of(vec![
                Delimited::new(vec![
                    one_of(vec![
                        Ref::new("PropertiesNakedIdentifierSegment").to_matchable(),
                        Ref::new("PropertiesBackTickedIdentifierSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|config| {
                    config.delimiter(Ref::new("DotSegment"));
                    config.disallow_gaps();
                })
                .to_matchable(),
                Ref::new("SingleIdentifierGrammar").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "TableConstraintSegment",
        Sequence::new(vec![
            Ref::keyword("CONSTRAINT").to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::new("ObjectReferenceSegment").optional().to_matchable(),
                    Ref::new("PrimaryKeyGrammar").to_matchable(),
                    Bracketed::new(vec![
                        Delimited::new(vec![
                            Ref::new("ColumnReferenceSegment").to_matchable(),
                            Ref::keyword("TIMESERIES").optional().to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("ConstraintOptionGrammar")
                        .optional()
                        .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::new("ObjectReferenceSegment").optional().to_matchable(),
                    MetaSegment::indent().to_matchable(),
                    Ref::new("ForeignKeyGrammar").to_matchable(),
                    Bracketed::new(vec![
                        Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()])
                            .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("REFERENCES").to_matchable(),
                    Ref::new("TableReferenceSegment").to_matchable(),
                    Ref::new("BracketedColumnReferenceListGrammar")
                        .optional()
                        .to_matchable(),
                    one_of(vec![
                        Ref::new("ForeignKeyOptionGrammar").to_matchable(),
                        Ref::new("ConstraintOptionGrammar").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                    MetaSegment::dedent().to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::new("ObjectReferenceSegment").to_matchable(),
                    Ref::keyword("CHECK").to_matchable(),
                    Bracketed::new(vec![Ref::new("ExpressionSegment").to_matchable()])
                        .to_matchable(),
                    Ref::keyword("ENFORCED").optional().to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "AlterDatabaseStatementSegment",
        Sequence::new(vec![
            Ref::keyword("ALTER").to_matchable(),
            one_of(vec![
                Ref::keyword("DATABASE").to_matchable(),
                Ref::keyword("SCHEMA").to_matchable(),
            ])
            .to_matchable(),
            Ref::new("DatabaseReferenceSegment").to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("SET").to_matchable(),
                    Ref::new("DatabasePropertiesGrammar").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("SetOwnerGrammar").to_matchable(),
                Ref::new("SetTagsGrammar").to_matchable(),
                Ref::new("UnsetTagsGrammar").to_matchable(),
                Ref::new("PredictiveOptimizationGrammar").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    // Databricks CREATE SCHEMA permits MANAGED LOCATION in addition to the
    // ordinary LOCATION clause inherited from SparkSQL.
    // https://docs.databricks.com/en/sql/language-manual/sql-ref-syntax-ddl-create-schema.html
    databricks.replace_grammar(
        "CreateDatabaseStatementSegment",
        Sequence::new(vec![
            Ref::keyword("CREATE").to_matchable(),
            one_of(vec![
                Ref::keyword("DATABASE").to_matchable(),
                Ref::keyword("SCHEMA").to_matchable(),
            ])
            .to_matchable(),
            Ref::new("IfNotExistsGrammar").optional().to_matchable(),
            Ref::new("DatabaseReferenceSegment").to_matchable(),
            Ref::new("CommentGrammar").optional().to_matchable(),
            Sequence::new(vec![
                Ref::keyword("MANAGED").optional().to_matchable(),
                Ref::keyword("LOCATION").to_matchable(),
                Ref::new("QuotedLiteralSegment").to_matchable(),
            ])
            .config(|config| config.optional())
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("WITH").to_matchable(),
                Ref::keyword("DBPROPERTIES").to_matchable(),
                Ref::new("BracketedPropertyListGrammar").to_matchable(),
            ])
            .config(|config| config.optional())
            .to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.replace_grammar(
        "AlterTableStatementSegment",
        Sequence::new(vec![
            Ref::keyword("ALTER").to_matchable(),
            Ref::keyword("TABLE").to_matchable(),
            Ref::new("TableReferenceSegment").to_matchable(),
            MetaSegment::indent().to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("RENAME").to_matchable(),
                    Ref::keyword("TO").to_matchable(),
                    Ref::new("TableReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ADD").to_matchable(),
                    one_of(vec![
                        Ref::keyword("COLUMNS").to_matchable(),
                        Ref::keyword("COLUMN").to_matchable(),
                    ])
                    .to_matchable(),
                    MetaSegment::indent().to_matchable(),
                    optionally_bracketed(vec![
                        Delimited::new(vec![
                            Sequence::new(vec![
                                Ref::new("ColumnFieldDefinitionSegment").to_matchable(),
                                Ref::new("ColumnDefaultGrammar").optional().to_matchable(),
                                Ref::new("CommentGrammar").optional().to_matchable(),
                                Ref::new("FirstOrAfterGrammar").optional().to_matchable(),
                                Ref::new("MaskStatementSegment").optional().to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    MetaSegment::dedent().to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("ALTER").to_matchable(),
                        Ref::keyword("CHANGE").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("COLUMN").optional().to_matchable(),
                    Ref::new("ColumnReferenceSegment").to_matchable(),
                    one_of(vec![
                        Ref::new("CommentGrammar").to_matchable(),
                        Ref::new("FirstOrAfterGrammar").to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("SET").to_matchable(),
                                Ref::keyword("DROP").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::keyword("NOT").to_matchable(),
                            Ref::keyword("NULL").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("TYPE").to_matchable(),
                            Ref::new("DatatypeSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("SET").to_matchable(),
                            Ref::new("ColumnDefaultGrammar").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("DROP").to_matchable(),
                            Ref::keyword("DEFAULT").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("SYNC").to_matchable(),
                            Ref::keyword("IDENTITY").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("SET").to_matchable(),
                            Ref::new("MaskStatementSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("DROP").to_matchable(),
                            Ref::keyword("MASK").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("SetTagsGrammar").to_matchable(),
                        Ref::new("UnsetTagsGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    one_of(vec![
                        Ref::keyword("COLUMN").to_matchable(),
                        Ref::keyword("COLUMNS").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    optionally_bracketed(vec![
                        Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()])
                            .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("RENAME").to_matchable(),
                    Ref::keyword("COLUMN").to_matchable(),
                    Ref::new("ColumnReferenceSegment").to_matchable(),
                    Ref::keyword("TO").to_matchable(),
                    Ref::new("ColumnReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ADD").to_matchable(),
                    Ref::new("TableConstraintSegment").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("DropConstraintGrammar").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    Ref::keyword("FEATURE").to_matchable(),
                    Ref::new("ObjectReferenceSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("TRUNCATE").to_matchable(),
                        Ref::keyword("HISTORY").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ADD").to_matchable(),
                    Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                    AnyNumberOf::new(vec![Ref::new("AlterPartitionGrammar").to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    AnyNumberOf::new(vec![Ref::new("AlterPartitionGrammar").to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::new("AlterPartitionGrammar").to_matchable(),
                    Ref::keyword("SET").to_matchable(),
                    Ref::new("LocationGrammar").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::new("AlterPartitionGrammar").to_matchable(),
                    Ref::keyword("RENAME").to_matchable(),
                    Ref::keyword("TO").to_matchable(),
                    Ref::new("AlterPartitionGrammar").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("RECOVER").to_matchable(),
                    Ref::keyword("PARTITIONS").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SET").to_matchable(),
                    Ref::new("RowFilterClauseGrammar").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    Ref::keyword("ROW").to_matchable(),
                    Ref::keyword("FILTER").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SET").to_matchable(),
                    Ref::new("TablePropertiesGrammar").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("UnsetTablePropertiesGrammar").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SET").to_matchable(),
                    Ref::keyword("SERDE").to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("WITH").to_matchable(),
                        Ref::keyword("SERDEPROPERTIES").to_matchable(),
                        Ref::new("BracketedPropertyListGrammar").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SET").to_matchable(),
                    Ref::new("LocationGrammar").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("SetOwnerGrammar").to_matchable(),
                Sequence::new(vec![
                    Sequence::new(vec![
                        Ref::keyword("ALTER").to_matchable(),
                        Ref::keyword("COLUMN").to_matchable(),
                        Ref::new("ColumnReferenceSegment").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                    Ref::new("SetTagsGrammar").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Sequence::new(vec![
                        Ref::keyword("ALTER").to_matchable(),
                        Ref::keyword("COLUMN").to_matchable(),
                        Ref::new("ColumnReferenceSegment").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                    Ref::new("UnsetTagsGrammar").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("TableClusterByClauseSegment").to_matchable(),
                Ref::new("PredictiveOptimizationGrammar").to_matchable(),
            ])
            .to_matchable(),
            MetaSegment::dedent().to_matchable(),
        ])
        .to_matchable(),
    );

    // schema_binding: METRICS | SCHEMA { BINDING | COMPENSATION | [TYPE] EVOLUTION }
    let schema_binding = one_of(vec![
        Ref::keyword("METRICS").to_matchable(),
        Sequence::new(vec![
            Ref::keyword("SCHEMA").to_matchable(),
            one_of(vec![
                Ref::keyword("BINDING").to_matchable(),
                Ref::keyword("COMPENSATION").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("TYPE").optional().to_matchable(),
                    Ref::keyword("EVOLUTION").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    ])
    .to_matchable();

    // with_clause: WITH { schema_binding | METRICS | ( ... ) }. The
    // parenthesised list is the same production in brackets.
    let with_clause = Sequence::new(vec![
        Ref::keyword("WITH").to_matchable(),
        one_of(vec![
            schema_binding.clone(),
            Bracketed::new(vec![
                Delimited::new(vec![schema_binding.clone()]).to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    ])
    .to_matchable();

    let view_clauses = AnyNumberOf::new(vec![
        Ref::new("CommentClauseSegment").to_matchable(),
        Sequence::new(vec![
            Ref::keyword("DEFAULT").to_matchable(),
            Ref::keyword("COLLATION").to_matchable(),
            Ref::new("ObjectReferenceSegment").to_matchable(),
        ])
        .to_matchable(),
        Ref::new("TablePropertiesGrammar").to_matchable(),
        Sequence::new(vec![
            Ref::keyword("LANGUAGE").to_matchable(),
            Ref::keyword("YAML").to_matchable(),
        ])
        .to_matchable(),
        with_clause,
    ])
    .to_matchable();

    let column_list = Bracketed::new(vec![
        Delimited::new(vec![
            Sequence::new(vec![
                Ref::new("ColumnReferenceSegment").to_matchable(),
                Ref::new("CommentClauseSegment").optional().to_matchable(),
            ])
            .to_matchable(),
            Ref::new("MaterializedViewExpectationConstraintSegment").to_matchable(),
        ])
        .to_matchable(),
    ])
    .to_matchable();

    databricks.replace_grammar(
        "CreateViewStatementSegment",
        one_of(vec![
            // The query-backed or metric view.
            Sequence::new(vec![
                Ref::keyword("CREATE").to_matchable(),
                Ref::new("OrReplaceGrammar").optional().to_matchable(),
                Ref::new("TemporaryGrammar").optional().to_matchable(),
                // A pipeline view declared against the legacy LIVE schema.
                // STREAMING is bound to LIVE rather than being independently
                // optional, because there is no `CREATE STREAMING VIEW`.
                Sequence::new(vec![
                    Ref::keyword("STREAMING").optional().to_matchable(),
                    Ref::keyword("LIVE").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("VIEW").to_matchable(),
                Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
                Sequence::new(vec![column_list.clone()])
                    .config(|this| this.optional())
                    .to_matchable(),
                view_clauses,
                Ref::keyword("AS").to_matchable(),
                one_of(vec![
                    optionally_bracketed(vec![Ref::new("SelectableGrammar").to_matchable()])
                        .to_matchable(),
                    // YAML metric view definition: $$ yaml_string $$
                    Ref::new("DollarQuotedUDFBody").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
            // The temporary view backed by a data source. Unlike the query-backed
            // production, TEMPORARY is not bracketed here and there is no AS, so
            // `CREATE VIEW v USING csv` stays rejected.
            Sequence::new(vec![
                Ref::keyword("CREATE").to_matchable(),
                Ref::new("OrReplaceGrammar").optional().to_matchable(),
                Ref::new("TemporaryGrammar").to_matchable(),
                Ref::keyword("VIEW").to_matchable(),
                Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
                Sequence::new(vec![column_list.clone()])
                    .config(|this| this.optional())
                    .to_matchable(),
                Ref::keyword("USING").to_matchable(),
                Ref::new("DataSourceFormatSegment").to_matchable(),
                Ref::new("OptionsGrammar").optional().to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.add([(
        "MaterializedViewExpectationConstraintSegment".into(),
        NodeMatcher::new(SyntaxKind::ConstraintStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("CONSTRAINT").to_matchable(),
                Ref::new("ObjectReferenceSegment").to_matchable(),
                Ref::keyword("EXPECT").to_matchable(),
                Bracketed::new(vec![Ref::new("ExpressionSegment").to_matchable()]).to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ON").to_matchable(),
                    Ref::keyword("VIOLATION").to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("FAIL").to_matchable(),
                            Ref::keyword("UPDATE").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("DROP").to_matchable(),
                            Ref::keyword("ROW").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    databricks.add([(
        "CreateMaterializedViewStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::CreateMaterializedViewStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("CREATE").to_matchable(),
                one_of(vec![
                    Ref::new("OrReplaceGrammar").to_matchable(),
                    Ref::new("OrRefreshGrammar").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("PRIVATE").optional().to_matchable(),
                Ref::keyword("MATERIALIZED").to_matchable(),
                Ref::keyword("VIEW").to_matchable(),
                Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
                Bracketed::new(vec![
                    // The two branches differ only in what may come first, and
                    // their trailing expectation and table-constraint loops must
                    // stay in step. They are written out rather than shared:
                    // referencing one grammar instance from both branches, or
                    // building one per branch from a factory, both stop the
                    // column list parsing at all.
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::new("ColumnFieldDefinitionSegment").to_matchable(),
                            AnyNumberOf::new(vec![
                                Sequence::new(vec![
                                    Ref::new("CommaSegment").to_matchable(),
                                    Ref::new("ColumnFieldDefinitionSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                            AnyNumberOf::new(vec![
                                Sequence::new(vec![
                                    Ref::new("CommaSegment").to_matchable(),
                                    Ref::new("MaterializedViewExpectationConstraintSegment")
                                        .to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                            AnyNumberOf::new(vec![
                                Sequence::new(vec![
                                    Ref::new("CommaSegment").to_matchable(),
                                    Ref::new("TableConstraintSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        // A DLT materialized view may declare no columns at all,
                        // letting their types come from the query, and list only
                        // expectations. The documented syntax writes the column
                        // group as required, but Databricks' own published
                        // pipelines use this form, so the column group is
                        // optional here. The order of the three groups is
                        // otherwise unchanged.
                        Sequence::new(vec![
                            Ref::new("MaterializedViewExpectationConstraintSegment").to_matchable(),
                            AnyNumberOf::new(vec![
                                Sequence::new(vec![
                                    Ref::new("CommaSegment").to_matchable(),
                                    Ref::new("MaterializedViewExpectationConstraintSegment")
                                        .to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                            AnyNumberOf::new(vec![
                                Sequence::new(vec![
                                    Ref::new("CommaSegment").to_matchable(),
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
                .config(|this| this.optional())
                .to_matchable(),
                AnyNumberOf::new(vec![
                    Ref::new("PartitionSpecGrammar").to_matchable(),
                    Ref::new("TableClusterByClauseSegment").to_matchable(),
                    Ref::new("CommentGrammar").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
                        Ref::keyword("COLLATION").to_matchable(),
                        Ref::new("ObjectReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("TablePropertiesGrammar").to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("SCHEDULE").to_matchable(),
                            Ref::keyword("REFRESH").optional().to_matchable(),
                            one_of(vec![
                                Sequence::new(vec![
                                    Ref::keyword("EVERY").to_matchable(),
                                    Ref::new("NumericLiteralSegment").to_matchable(),
                                    one_of(vec![
                                        Ref::keyword("HOUR").to_matchable(),
                                        Ref::keyword("HOURS").to_matchable(),
                                        Ref::keyword("DAY").to_matchable(),
                                        Ref::keyword("DAYS").to_matchable(),
                                        Ref::keyword("WEEK").to_matchable(),
                                        Ref::keyword("WEEKS").to_matchable(),
                                    ])
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("CRON").to_matchable(),
                                    Ref::new("QuotedLiteralSegment").to_matchable(),
                                    Sequence::new(vec![
                                        Ref::keyword("AT").to_matchable(),
                                        Ref::keyword("TIME").to_matchable(),
                                        Ref::keyword("ZONE").to_matchable(),
                                        Ref::new("QuotedLiteralSegment").to_matchable(),
                                    ])
                                    .config(|this| this.optional())
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("TRIGGER").to_matchable(),
                            Ref::keyword("ON").to_matchable(),
                            Ref::keyword("UPDATE").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("AT").to_matchable(),
                                Ref::keyword("MOST").to_matchable(),
                                Ref::keyword("EVERY").to_matchable(),
                                Ref::new("IntervalExpressionSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("WITH").to_matchable(),
                        Ref::new("RowFilterClauseGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("AS").to_matchable(),
                optionally_bracketed(vec![Ref::new("SelectableGrammar").to_matchable()])
                    .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    databricks.replace_grammar(
        "AlterViewStatementSegment",
        Sequence::new(vec![
            Ref::keyword("ALTER").to_matchable(),
            Ref::keyword("MATERIALIZED").optional().to_matchable(),
            Ref::keyword("VIEW").to_matchable(),
            Ref::new("TableReferenceSegment").to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("RENAME").to_matchable(),
                    Ref::keyword("TO").to_matchable(),
                    Ref::new("TableReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SET").to_matchable(),
                    Ref::new("TablePropertiesGrammar").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("UnsetTablePropertiesGrammar").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("AS").to_matchable(),
                    Ref::new("SelectStatementSegment").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("WITH").to_matchable(),
                    Ref::keyword("SCHEMA").to_matchable(),
                    one_of(vec![
                        Ref::keyword("BINDING").to_matchable(),
                        Ref::keyword("COMPENSATION").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("TYPE").optional().to_matchable(),
                            Ref::keyword("EVOLUTION").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::new("SetOwnerGrammar").to_matchable(),
                Ref::new("SetTagsGrammar").to_matchable(),
                Ref::new("UnsetTagsGrammar").to_matchable(),
                Sequence::new(vec![
                    MetaSegment::indent().to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("ADD").to_matchable(),
                                Ref::keyword("ALTER").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::keyword("SCHEDULE").to_matchable(),
                            Ref::keyword("REFRESH").optional().to_matchable(),
                            Ref::keyword("CRON").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("AT").to_matchable(),
                                Ref::keyword("TIME").to_matchable(),
                                Ref::keyword("ZONE").to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                            ])
                            .config(|config| config.optional())
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("DROP").to_matchable(),
                            Ref::keyword("SCHEDULE").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    MetaSegment::dedent().to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    // A reference to an object.
    databricks.replace_grammar(
        "ObjectReferenceSegment",
        Delimited::new(vec![
            one_of(vec![
                Ref::new("SingleIdentifierGrammar").to_matchable(),
                Ref::new("IdentifierClauseSegment").to_matchable(),
            ])
            .to_matchable(),
        ])
        .config(|config| {
            config.delimiter(Ref::new("ObjectReferenceDelimiterGrammar"));
            config.terminators = vec![Ref::new("ObjectReferenceTerminatorGrammar").to_matchable()];
            config.disallow_gaps();
        })
        .to_matchable(),
    );

    // The main table expression e.g. within a FROM clause.
    // Enhance to allow for additional clauses allowed in Spark and Delta Lake.
    databricks.replace_grammar(
        "TableExpressionSegment",
        sparksql::dialect(None)
            .grammar("TableExpressionSegment")
            .match_grammar(&databricks)
            .unwrap()
            .copy(
                Some(vec![Ref::new("IdentifierClauseSegment").to_matchable()]),
                None,
                Some(Ref::new("ValuesClauseSegment").to_matchable()),
                None,
                Vec::new(),
                false,
            ),
    );

    // Databricks allows PIVOT aggregates without aliases, so FOR must not be
    // consumed as an implicit alias before the pivot's FOR clause.
    databricks.replace_grammar(
        "AliasExpressionSegment",
        Sequence::new(vec![
            MetaSegment::indent().to_matchable(),
            Ref::new("AsAliasOperatorSegment").optional().to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar")
                        .optional()
                        .to_matchable(),
                    Bracketed::new(vec![Ref::new("SingleIdentifierListSegment").to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable(),
                Ref::new("SingleIdentifierGrammar").to_matchable(),
            ])
            .config(|config| {
                config.exclude = one_of(vec![
                    Ref::keyword("LATERAL").to_matchable(),
                    Ref::new("JoinTypeKeywords").to_matchable(),
                    Ref::keyword("WINDOW").to_matchable(),
                    Ref::keyword("PIVOT").to_matchable(),
                    Ref::keyword("KEYS").to_matchable(),
                    Ref::keyword("FROM").to_matchable(),
                    Ref::keyword("FOR").to_matchable(),
                ])
                .to_matchable()
                .into();
            })
            .to_matchable(),
            MetaSegment::dedent().to_matchable(),
        ])
        .to_matchable(),
    );

    databricks.add([
        (
            "CDCSpecificationSegment".into(),
            NodeMatcher::new(SyntaxKind::CdcSpecificationSegment, |_| {
                Sequence::new(vec![
                    Ref::new("FromClauseSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("KEYS").to_matchable(),
                        MetaSegment::indent().to_matchable(),
                        Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                        MetaSegment::dedent().to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("IGNORE").to_matchable(),
                        Ref::keyword("NULL").to_matchable(),
                        Ref::keyword("UPDATES").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                    Ref::new("WhereClauseSegment").optional().to_matchable(),
                    AnyNumberOf::new(vec![
                        Sequence::new(vec![
                            Ref::keyword("APPLY").to_matchable(),
                            Ref::keyword("AS").to_matchable(),
                            one_of(vec![
                                Ref::keyword("DELETE").to_matchable(),
                                Ref::keyword("TRUNCATE").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::keyword("WHEN").to_matchable(),
                            Ref::new("ColumnReferenceSegment").to_matchable(),
                            Ref::new("EqualsSegment").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|config| config.max_times = Some(2))
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("SEQUENCE").to_matchable(),
                        Ref::keyword("BY").to_matchable(),
                        Ref::new("ColumnReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("COLUMNS").to_matchable(),
                        one_of(vec![
                            Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()])
                                .to_matchable(),
                            Sequence::new(vec![
                                Ref::new("StarSegment").to_matchable(),
                                Ref::keyword("EXCEPT").to_matchable(),
                                Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("STORED").to_matchable(),
                        Ref::keyword("AS").to_matchable(),
                        Ref::keyword("SCD").to_matchable(),
                        Ref::keyword("TYPE").to_matchable(),
                        Ref::new("NumericLiteralSegment").to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("TRACK").to_matchable(),
                        Ref::keyword("HISTORY").to_matchable(),
                        Ref::keyword("ON").to_matchable(),
                        one_of(vec![
                            Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()])
                                .to_matchable(),
                            Sequence::new(vec![
                                Ref::new("StarSegment").to_matchable(),
                                Ref::keyword("EXCEPT").to_matchable(),
                                Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|config| config.optional())
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ApplyChangesIntoStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ApplyChangesIntoStatement, |_| {
                Sequence::new(vec![
                    Sequence::new(vec![
                        Ref::keyword("APPLY").to_matchable(),
                        Ref::keyword("CHANGES").to_matchable(),
                        Ref::keyword("INTO").to_matchable(),
                    ])
                    .to_matchable(),
                    MetaSegment::indent().to_matchable(),
                    Ref::new("TableExpressionSegment").to_matchable(),
                    MetaSegment::dedent().to_matchable(),
                    Ref::new("CDCSpecificationSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "FlowReferenceSegment".into(),
            NodeMatcher::new(SyntaxKind::FlowReference, |_| {
                Ref::new("ObjectReferenceSegment").to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "FlowClauseSegment".into(),
            NodeMatcher::new(SyntaxKind::FlowClause, |_| {
                let by_name = || {
                    Sequence::new(vec![
                        Ref::keyword("BY").to_matchable(),
                        Ref::keyword("NAME").to_matchable(),
                        Ref::new("SelectableGrammar").to_matchable(),
                    ])
                    .to_matchable()
                };
                Sequence::new(vec![
                    Ref::keyword("FLOW").to_matchable(),
                    MetaSegment::indent().to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("INSERT").to_matchable(),
                            Ref::keyword("ONCE").optional().to_matchable(),
                            by_name(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("AUTO").to_matchable(),
                            Ref::keyword("CDC").to_matchable(),
                            Ref::new("CDCSpecificationSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("REPLACE").to_matchable(),
                            one_of(vec![
                                Sequence::new(vec![
                                    Ref::keyword("WHERE").to_matchable(),
                                    Ref::new("ExpressionSegment").to_matchable(),
                                ])
                                .to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("USING").to_matchable(),
                                    Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                                    Ref::keyword("SEQUENCE").to_matchable(),
                                    Ref::keyword("BY").to_matchable(),
                                    Ref::new("ColumnReferenceSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                            by_name(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    MetaSegment::dedent().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "CreateFlowStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::CreateFlowStatement, |_| {
                Sequence::new(vec![
                    Sequence::new(vec![
                        Ref::keyword("CREATE").to_matchable(),
                        Ref::keyword("FLOW").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("FlowReferenceSegment").to_matchable(),
                    Ref::new("CommentGrammar").optional().to_matchable(),
                    Ref::keyword("AS").to_matchable(),
                    one_of(vec![
                        // AUTO CDC [ONCE] INTO target <cdc spec>
                        Sequence::new(vec![
                            Ref::keyword("AUTO").to_matchable(),
                            Ref::keyword("CDC").to_matchable(),
                            Ref::keyword("ONCE").optional().to_matchable(),
                            Ref::keyword("INTO").to_matchable(),
                            MetaSegment::indent().to_matchable(),
                            Ref::new("TableReferenceSegment").to_matchable(),
                            MetaSegment::dedent().to_matchable(),
                            Ref::new("CDCSpecificationSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        // INSERT [ONCE] INTO [ONCE] target BY NAME
                        // [REPLACE USING (...) SEQUENCE BY col]
                        // query -- an append flow, which
                        // is how a pipeline points several sources at one
                        // streaming table.
                        //
                        // The reference page writes `INSERT [ONCE] INTO`, while
                        // the flow examples and backfill pages write `INSERT
                        // INTO ONCE`. Both spellings are in the Databricks
                        // documentation, so both parse.
                        Sequence::new(vec![
                            Ref::keyword("INSERT").to_matchable(),
                            // The target is spelled out in each alternative
                            // rather than factored out after an optional ONCE.
                            // A table may itself be named `once`, and a
                            // trailing optional keyword would consume it before
                            // the target was tried, making a valid append flow
                            // unparsable.
                            // BY NAME is repeated inside each alternative rather
                            // than factored out after the OneOf. OneOf takes the
                            // longest local match, so for a target named `once`
                            // the INTO ONCE branch would otherwise win by
                            // consuming one token more and then strand the rest
                            // of the statement.
                            one_of(vec![
                                Sequence::new(vec![
                                    Ref::keyword("ONCE").to_matchable(),
                                    Ref::keyword("INTO").to_matchable(),
                                    MetaSegment::indent().to_matchable(),
                                    Ref::new("TableReferenceSegment").to_matchable(),
                                    MetaSegment::dedent().to_matchable(),
                                    Ref::keyword("BY").to_matchable(),
                                    Ref::keyword("NAME").to_matchable(),
                                ])
                                .to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("INTO").to_matchable(),
                                    Ref::keyword("ONCE").to_matchable(),
                                    MetaSegment::indent().to_matchable(),
                                    Ref::new("TableReferenceSegment").to_matchable(),
                                    MetaSegment::dedent().to_matchable(),
                                    Ref::keyword("BY").to_matchable(),
                                    Ref::keyword("NAME").to_matchable(),
                                ])
                                .to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("INTO").to_matchable(),
                                    MetaSegment::indent().to_matchable(),
                                    Ref::new("TableReferenceSegment").to_matchable(),
                                    MetaSegment::dedent().to_matchable(),
                                    Ref::keyword("BY").to_matchable(),
                                    Ref::keyword("NAME").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("REPLACE").to_matchable(),
                                Ref::keyword("USING").to_matchable(),
                                Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                                Ref::keyword("SEQUENCE").to_matchable(),
                                Ref::keyword("BY").to_matchable(),
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                            ])
                            .config(|config| config.optional())
                            .to_matchable(),
                            Ref::new("SelectableGrammar").to_matchable(),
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

    // Override statement segment
    add_scripting_grammars(&mut databricks);
    databricks.replace_grammar(
        "StatementSegment",
        raw_sparksql
            .grammar("StatementSegment")
            .match_grammar(&databricks)
            .unwrap()
            .copy(
                Some(vec![
                    Ref::new("ScriptingBlockStatementSegment").to_matchable(),
                    Ref::new("ScriptingDeclareStatementSegment").to_matchable(),
                    Ref::new("ScriptingIfStatementSegment").to_matchable(),
                    Ref::new("ScriptingCaseStatementSegment").to_matchable(),
                    Ref::new("ScriptingWhileStatementSegment").to_matchable(),
                    Ref::new("ScriptingLoopStatementSegment").to_matchable(),
                    Ref::new("ScriptingRepeatStatementSegment").to_matchable(),
                    Ref::new("ScriptingForStatementSegment").to_matchable(),
                    Ref::new("ScriptingLeaveStatementSegment").to_matchable(),
                    Ref::new("ScriptingIterateStatementSegment").to_matchable(),
                    Ref::new("ScriptingResignalStatementSegment").to_matchable(),
                    Ref::new("ScriptingSignalStatementSegment").to_matchable(),
                    Ref::new("ScriptingGetDiagnosticsStatementSegment").to_matchable(),
                    Ref::new("CreateProcedureStatementSegment").to_matchable(),
                    Ref::new("DropProcedureStatementSegment").to_matchable(),
                    Ref::new("CallStatementSegment").to_matchable(),
                    Ref::new("CreateDatabricksFunctionStatementSegment").to_matchable(),
                    Ref::new("CreateTableCloneStatementSegment").to_matchable(),
                    Ref::new("AlterCatalogStatementSegment").to_matchable(),
                    Ref::new("CreateCatalogStatementSegment").to_matchable(),
                    Ref::new("DropCatalogStatementSegment").to_matchable(),
                    Ref::new("UseCatalogStatementSegment").to_matchable(),
                    Ref::new("AlterVolumeStatementSegment").to_matchable(),
                    Ref::new("CreateVolumeStatementSegment").to_matchable(),
                    Ref::new("DropVolumeStatementSegment").to_matchable(),
                    Ref::new("CreateDatabaseStatementSegment").to_matchable(),
                    Ref::new("SetTimeZoneStatementSegment").to_matchable(),
                    Ref::new("OptimizeTableStatementSegment").to_matchable(),
                    Ref::new("CommentOnStatementSegment").to_matchable(),
                    Ref::new("DeclareOrReplaceVariableStatementSegment").to_matchable(),
                    Ref::new("TagStatementSegment").to_matchable(),
                    Ref::new("CreateGovernedTagStatementSegment").to_matchable(),
                    Ref::new("CreatePolicyStatementSegment").to_matchable(),
                    Ref::new("UnsetTagStatementSegment").to_matchable(),
                    Ref::new("MagicCellStatementSegment").to_matchable(),
                    Ref::new("ApplyChangesIntoStatementSegment").to_matchable(),
                    Ref::new("CreateFlowStatementSegment").to_matchable(),
                    Ref::new("CreateMaterializedViewStatementSegment").to_matchable(),
                ]),
                None,
                None,
                Some(vec![
                    Ref::new("CreateSqlFunctionStatementSegment").to_matchable(),
                ]),
                Vec::new(),
                false,
            ),
    );

    // KEYS follows the source table in APPLY CHANGES INTO and AUTO CDC INTO.
    databricks.replace_grammar(
        "FromClauseTerminatorGrammar",
        raw_sparksql.grammar("FromClauseTerminatorGrammar").copy(
            Some(vec![Ref::keyword("KEYS").to_matchable()]),
            None,
            None,
            None,
            Vec::new(),
            false,
        ),
    );

    databricks.expand();
    databricks
}

/// Alternative to a condition name in handler declarations and SIGNAL.
fn sql_state() -> Matchable {
    Sequence::new(vec![
        Ref::keyword("SQLSTATE").to_matchable(),
        Ref::keyword("VALUE").optional().to_matchable(),
        Ref::new("QuotedLiteralSegment").to_matchable(),
    ])
    .to_matchable()
}

fn script_branch(keyword: &'static str) -> Matchable {
    Sequence::new(vec![
        Ref::keyword(keyword).to_matchable(),
        Ref::new("ExpressionSegment").to_matchable(),
        Ref::keyword("THEN").to_matchable(),
        Ref::new("ScriptingBodyGrammar").to_matchable(),
    ])
    .to_matchable()
}

fn script_else() -> Matchable {
    Sequence::new(vec![
        Ref::keyword("ELSE").to_matchable(),
        Ref::new("ScriptingBodyGrammar").to_matchable(),
    ])
    .config(|this| this.optional())
    .to_matchable()
}

fn script_loop(keyword: &'static str) -> Matchable {
    let mut parts = vec![
        Ref::new("ScriptingLabelGrammar").optional().to_matchable(),
        Ref::keyword(keyword).to_matchable(),
    ];
    match keyword {
        "WHILE" => parts.extend([
            Ref::new("ExpressionSegment").to_matchable(),
            Ref::keyword("DO").to_matchable(),
        ]),
        "FOR" => parts.extend([
            Sequence::new(vec![
                Ref::new("SingleIdentifierGrammar").to_matchable(),
                Ref::keyword("AS").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Ref::new("SelectableGrammar")
                .terminators(vec![Ref::keyword("DO").to_matchable()])
                .to_matchable(),
            Ref::keyword("DO").to_matchable(),
        ]),
        _ => {}
    }
    parts.push(Ref::new("ScriptingBodyGrammar").to_matchable());
    if keyword == "REPEAT" {
        parts.extend([
            Ref::keyword("UNTIL").to_matchable(),
            Ref::new("ExpressionSegment").to_matchable(),
        ]);
    }
    parts.extend([
        Ref::keyword("END").to_matchable(),
        Ref::keyword(keyword).to_matchable(),
        Ref::new("SingleIdentifierGrammar")
            .optional()
            .to_matchable(),
    ]);
    Sequence::new(parts).to_matchable()
}

fn add_scripting_grammars(databricks: &mut Dialect) {
    databricks.add([
        (
            "ScriptingLabelGrammar".into(),
            NodeMatcher::new(SyntaxKind::ScriptingLabel, |_| {
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("ColonSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ScriptingBodyGrammar".into(),
            NodeMatcher::new(SyntaxKind::ScriptingBody, |_| {
                // Do not treat END as a standalone transaction statement in a nested body.
                AnyNumberOf::new(vec![
                    Sequence::new(vec![
                        Ref::new("StatementSegment")
                            .exclude(one_of(vec![
                                Ref::keyword("ELSEIF").to_matchable(),
                                Ref::keyword("ELSE").to_matchable(),
                                Ref::keyword("END").to_matchable(),
                                Ref::keyword("UNTIL").to_matchable(),
                                Ref::keyword("WHEN").to_matchable(),
                            ]))
                            .to_matchable(),
                        Ref::new("DelimiterGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.min_times = 1)
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ScriptingConditionValuesGrammar".into(),
            NodeMatcher::new(SyntaxKind::ScriptingConditionValues, |_| {
                Delimited::new(vec![
                    one_of(vec![
                        Ref::keyword("SQLEXCEPTION").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("NOT").to_matchable(),
                            Ref::keyword("FOUND").to_matchable(),
                        ])
                        .to_matchable(),
                        sql_state(),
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
            "ScriptingBlockStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ScriptingBlockStatement, |_| {
                Sequence::new(vec![
                    Ref::new("ScriptingLabelGrammar").optional().to_matchable(),
                    Ref::keyword("BEGIN").to_matchable(),
                    Ref::keyword("ATOMIC").optional().to_matchable(),
                    Ref::new("ScriptingBodyGrammar").optional().to_matchable(),
                    Ref::keyword("END").to_matchable(),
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
            "ScriptingDeclareStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ScriptingDeclareStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("DECLARE").to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("EXIT").to_matchable(),
                                Ref::keyword("CONTINUE").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::keyword("HANDLER").to_matchable(),
                            Ref::keyword("FOR").to_matchable(),
                            Ref::new("ScriptingConditionValuesGrammar").to_matchable(),
                            Ref::new("StatementSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            Ref::keyword("CONDITION").to_matchable(),
                            Sequence::new(vec![Ref::keyword("FOR").to_matchable(), sql_state()])
                                .config(|this| this.optional())
                                .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            one_of(vec![
                                Ref::keyword("ASENSITIVE").to_matchable(),
                                Ref::keyword("INSENSITIVE").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Ref::keyword("CURSOR").to_matchable(),
                            Ref::keyword("FOR").to_matchable(),
                            Ref::new("SelectableGrammar").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("FOR").to_matchable(),
                                Ref::keyword("READ").to_matchable(),
                                Ref::keyword("ONLY").to_matchable(),
                            ])
                            .config(|this| this.optional())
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
            "ScriptingIfStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ScriptingIfStatement, |_| {
                Sequence::new(vec![
                    script_branch("IF"),
                    AnyNumberOf::new(vec![script_branch("ELSEIF")]).to_matchable(),
                    script_else(),
                    Ref::keyword("END").to_matchable(),
                    Ref::keyword("IF").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ScriptingCaseStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ScriptingCaseStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("CASE").to_matchable(),
                    Ref::new("ExpressionSegment")
                        .exclude(Ref::keyword("WHEN"))
                        .optional()
                        .to_matchable(),
                    AnyNumberOf::new(vec![script_branch("WHEN")])
                        .config(|this| this.min_times = 1)
                        .to_matchable(),
                    script_else(),
                    Ref::keyword("END").to_matchable(),
                    Ref::keyword("CASE").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ScriptingWhileStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ScriptingWhileStatement, |_| {
                script_loop("WHILE")
            })
            .to_matchable()
            .into(),
        ),
        (
            "ScriptingLoopStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ScriptingLoopStatement, |_| script_loop("LOOP"))
                .to_matchable()
                .into(),
        ),
        (
            "ScriptingRepeatStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ScriptingRepeatStatement, |_| {
                script_loop("REPEAT")
            })
            .to_matchable()
            .into(),
        ),
        (
            "ScriptingForStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ScriptingForStatement, |_| script_loop("FOR"))
                .to_matchable()
                .into(),
        ),
        (
            "ScriptingLeaveStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ScriptingLeaveStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("LEAVE").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ScriptingIterateStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ScriptingIterateStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("ITERATE").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ScriptingResignalStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ScriptingResignalStatement, |_| {
                Ref::keyword("RESIGNAL").to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ScriptingSignalStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ScriptingSignalStatement, |_| {
                let message = || {
                    Sequence::new(vec![
                        Ref::keyword("MESSAGE_TEXT").to_matchable(),
                        Ref::new("EqualsSegment").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                    ])
                    .to_matchable()
                };
                Sequence::new(vec![
                    Ref::keyword("SIGNAL").to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            sql_state(),
                            Sequence::new(vec![Ref::keyword("SET").to_matchable(), message()])
                                .config(|this| this.optional())
                                .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("SET").to_matchable(),
                                one_of(vec![
                                    message(),
                                    Sequence::new(vec![
                                        Ref::keyword("MESSAGE_ARGUMENTS").to_matchable(),
                                        Ref::new("EqualsSegment").to_matchable(),
                                        Ref::new("ExpressionSegment").to_matchable(),
                                    ])
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .config(|this| this.optional())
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
            "ScriptingGetDiagnosticsStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::ScriptingGetDiagnosticsStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("GET").to_matchable(),
                    Ref::keyword("DIAGNOSTICS").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("CONDITION").to_matchable(),
                        Ref::new("NumericLiteralSegment").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Delimited::new(vec![
                        Sequence::new(vec![
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            Ref::new("EqualsSegment").to_matchable(),
                            one_of(vec![
                                Ref::keyword("MESSAGE_TEXT").to_matchable(),
                                Ref::keyword("RETURNED_SQLSTATE").to_matchable(),
                                Ref::keyword("MESSAGE_ARGUMENTS").to_matchable(),
                                Ref::keyword("CONDITION_IDENTIFIER").to_matchable(),
                                Ref::keyword("LINE_NUMBER").to_matchable(),
                                Ref::keyword("TRANSACTION_ACTIVE").to_matchable(),
                                Ref::keyword("ROW_COUNT").to_matchable(),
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
            "ProcedureParameterGrammar".into(),
            NodeMatcher::new(SyntaxKind::ProcedureParameter, |_| {
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("IN").to_matchable(),
                        Ref::keyword("OUT").to_matchable(),
                        Ref::keyword("INOUT").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("DatatypeSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Ref::new("CommentGrammar").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "CreateProcedureStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::CreateProcedureStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("CREATE").to_matchable(),
                    Ref::new("OrReplaceGrammar").optional().to_matchable(),
                    Ref::keyword("PROCEDURE").to_matchable(),
                    Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                    Ref::new("ObjectReferenceSegment").to_matchable(),
                    Bracketed::new(vec![
                        Delimited::new(vec![Ref::new("ProcedureParameterGrammar").to_matchable()])
                            .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    AnyNumberOf::new(vec![
                        Sequence::new(vec![
                            Ref::keyword("LANGUAGE").to_matchable(),
                            Ref::keyword("SQL").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("SQL").to_matchable(),
                            Ref::keyword("SECURITY").to_matchable(),
                            one_of(vec![
                                Ref::keyword("INVOKER").to_matchable(),
                                Ref::keyword("DEFINER").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("NOT").to_matchable(),
                            Ref::keyword("DETERMINISTIC").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("CommentGrammar").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("DEFAULT").to_matchable(),
                            Ref::keyword("COLLATION").to_matchable(),
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("MODIFIES").to_matchable(),
                            Ref::keyword("SQL").to_matchable(),
                            Ref::keyword("DATA").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("AS").to_matchable(),
                    Ref::new("StatementSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "DropProcedureStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::DropProcedureStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("DROP").to_matchable(),
                    Ref::keyword("PROCEDURE").to_matchable(),
                    Ref::new("IfExistsGrammar").optional().to_matchable(),
                    Ref::new("ObjectReferenceSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "CallStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::CallStatement, |_| {
                Sequence::new(vec![
                    Ref::keyword("CALL").to_matchable(),
                    Ref::new("FunctionSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
    ]);
}
