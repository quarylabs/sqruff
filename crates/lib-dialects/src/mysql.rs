use itertools::Itertools;
use sqruff_lib_core::dialects::Dialect;
use sqruff_lib_core::dialects::init::DialectKind;
use sqruff_lib_core::dialects::syntax::SyntaxKind;
use sqruff_lib_core::helpers::{Config, ToMatchable};
use sqruff_lib_core::parser::grammar::anyof::{
    AnyNumberOf, any_set_of, one_of, optionally_bracketed,
};
use sqruff_lib_core::parser::grammar::delimited::Delimited;
use sqruff_lib_core::parser::grammar::sequence::{Bracketed, Sequence};
use sqruff_lib_core::parser::grammar::{Nothing, Ref};
use sqruff_lib_core::parser::lexer::Matcher;
use sqruff_lib_core::parser::matchable::{Matchable, MatchableTrait};
use sqruff_lib_core::parser::node_matcher::NodeMatcher;
use sqruff_lib_core::parser::parsers::{RegexParser, StringParser, TypedParser};
use sqruff_lib_core::parser::segments::generator::SegmentGenerator;
use sqruff_lib_core::parser::segments::meta::MetaSegment;
use sqruff_lib_core::parser::types::ParseMode;

use super::ansi;
use crate::mysql_keywords::{
    MYSQL_RESERVED_KEYWORDS, MYSQL_RESERVED_KEYWORDS_REMOVE, MYSQL_UNRESERVED_KEYWORDS,
};
use sqruff_lib_core::dialects::init::DialectConfig;
use sqruff_lib_core::value::Value;

sqruff_lib_core::dialect_config!(MySQLDialectConfig {});

pub fn dialect(config: Option<&Value>) -> Dialect {
    let _dialect_config: MySQLDialectConfig = config
        .map(MySQLDialectConfig::from_value)
        .unwrap_or_default();

    raw_dialect().config(|dialect| dialect.expand())
}

fn client_command(keyword: &'static str, short: &'static str, argument: SyntaxKind) -> Matchable {
    Sequence::new(vec![
        one_of(vec![
            Ref::keyword(keyword).to_matchable(),
            StringParser::new(short, SyntaxKind::ClientShortCommand).to_matchable(),
        ])
        .to_matchable(),
        TypedParser::new(argument, argument).to_matchable(),
        Ref::new("ClientCommandIgnoredSegment")
            .optional()
            .to_matchable(),
    ])
    .to_matchable()
}

pub fn raw_dialect() -> Dialect {
    let mut mysql = ansi::raw_dialect();
    mysql.name = DialectKind::Mysql;
    mysql
        .sets_mut("bare_functions")
        .extend(["NOW", "LOCALTIME", "LOCALTIMESTAMP"]);

    mysql.add([(
        "NullSafeEqualsSegment".into(),
        NodeMatcher::new(SyntaxKind::ComparisonOperator, |_| {
            Sequence::new(vec![
                Ref::new("RawLessThanSegment").to_matchable(),
                Ref::new("RawEqualsSegment").to_matchable(),
                Ref::new("RawGreaterThanSegment").to_matchable(),
            ])
            .allow_gaps(false)
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);
    mysql.replace_grammar(
        "ComparisonOperatorGrammar",
        mysql.grammar("ComparisonOperatorGrammar").copy(
            Some(vec![Ref::new("NullSafeEqualsSegment").to_matchable()]),
            None,
            None,
            None,
            Vec::new(),
            false,
        ),
    );

    // Keep WITH ROLLUP inside the GROUP BY indentation block.
    mysql.replace_grammar(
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
                Ref::keyword("ROLLUP").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            MetaSegment::dedent().to_matchable(),
        ])
        .to_matchable(),
    );

    // ============================================================
    // Lexer matchers
    // ============================================================

    // Patch inline comments to support # syntax, and single/double quotes for MySQL escaping.
    mysql.patch_lexer_matchers(vec![
        Matcher::regex("word", r"[0-9A-Za-z_$]+", SyntaxKind::Word),
        Matcher::legacy(
            "numeric_literal",
            |s| s.as_bytes().first().is_some_and(|b| b.is_ascii_digit() || *b == b'.'),
            r"(?>\d+\.\d+|\d+\.(?![.\w])|\.\d+|\d+(?=[eE][+-]?\d|(?![\w$])))(?:\.?[eE][+-]?\d+)?(?:(?<=\.)|(?=\b))",
            SyntaxKind::NumericLiteral,
        ),
        Matcher::legacy(
            "inline_comment",
            |s| s.starts_with("--") || s.starts_with('#'),
            r"(--(?=\s|$)|#)[^\n]*",
            SyntaxKind::InlineComment,
        ),
        Matcher::regex(
            "single_quote",
            r"'([^'\\]|\\.|'')*'",
            SyntaxKind::SingleQuote,
        ),
        Matcher::regex(
            "double_quote",
            r#""([^"\\]|\\.|"")*""#,
            SyntaxKind::DoubleQuote,
        ),
    ]);

    // An unmatched dollar-quote opener is a lexical error, even though
    // identifiers can contain dollar signs. A complete quote wins first.
    mysql.insert_lexer_matchers(
        vec![Matcher::legacy(
            "dollar_quote_opener",
            |s| s.starts_with('$'),
            r"\$\w*\$",
            SyntaxKind::Unlexable,
        )],
        "numeric_literal",
    );

    // A national string is one token only when N touches the opening quote.
    mysql.insert_lexer_matchers(
        vec![Matcher::regex(
            "single_quote_with_n",
            r"[nN]'([^'\\]|\\.|'')*'",
            SyntaxKind::SingleQuoteWithN,
        )],
        "word",
    );

    // Hexadecimal and bit value literals before numeric_literal.
    mysql.insert_lexer_matchers(
        vec![
            Matcher::legacy(
                "hexadecimal_literal",
                |s| matches!(s.as_bytes().first(), Some(b'0' | b'x' | b'X')),
                r"([xX]'([\da-fA-F][\da-fA-F])+'|0x[\da-fA-F]+(?![\w$]))",
                SyntaxKind::NumericLiteral,
            ),
            Matcher::legacy(
                "bit_value_literal",
                |s| matches!(s.as_bytes().first(), Some(b'0' | b'b' | b'B')),
                r"([bB]'[01]+'|0b[01]+(?![\w$]))",
                SyntaxKind::NumericLiteral,
            ),
        ],
        "numeric_literal",
    );

    // @ sign variables (session and system variables).
    mysql.insert_lexer_matchers(
        vec![Matcher::regex(
            "at_sign",
            r"@@?[a-zA-Z0-9_$]*(\.[a-zA-Z0-9_$]+)?",
            SyntaxKind::AtSignLiteral,
        )],
        "word",
    );

    // && operator before &.
    mysql.insert_lexer_matchers(
        vec![Matcher::string(
            "double_ampersand",
            "&&",
            SyntaxKind::DoubleAmpersand,
        )],
        "ampersand",
    );

    // || operator before |.
    mysql.insert_lexer_matchers(
        vec![Matcher::string(
            "double_vertical_bar",
            "||",
            SyntaxKind::DoubleVerticalBar,
        )],
        "vertical_bar",
    );

    // := walrus operator before =.
    mysql.insert_lexer_matchers(
        vec![Matcher::string(
            "walrus_operator",
            ":=",
            SyntaxKind::WalrusOperator,
        )],
        "equals",
    );

    // JSON path operators ->> and -> before >.
    mysql.insert_lexer_matchers(
        vec![
            Matcher::string(
                "inline_path_operator",
                "->>",
                SyntaxKind::InlinePathOperator,
            ),
            Matcher::string("column_path_operator", "->", SyntaxKind::ColumnPathOperator),
        ],
        "greater_than",
    );

    // ============================================================
    // Keywords
    // ============================================================

    // Add MySQL unreserved keywords (don't clear inherited ANSI unreserved keywords).
    for kw in MYSQL_UNRESERVED_KEYWORDS.lines() {
        let kw = kw.trim();
        if !kw.is_empty() {
            mysql.sets_mut("unreserved_keywords").insert(
                // SAFETY: We're leaking static strings from our keywords module.
                // This is the same pattern used by other dialects.
                kw,
            );
        }
    }

    // Replace reserved keywords entirely.
    mysql.sets_mut("reserved_keywords").clear();
    for kw in MYSQL_RESERVED_KEYWORDS.lines() {
        let kw = kw.trim();
        if !kw.is_empty() {
            mysql.sets_mut("reserved_keywords").insert(kw);
        }
    }

    // Remove some reserved keywords to avoid parsing issues.
    for kw in MYSQL_RESERVED_KEYWORDS_REMOVE {
        mysql.sets_mut("reserved_keywords").remove(kw);
    }

    // MySQL interval datetime units (#4746).
    // https://github.com/mysql/mysql-server/blob/1bfe02bd/sql/sql_yacc.yy#L12321-L12345
    mysql.sets_mut("datetime_units").clear();
    mysql.sets_mut("datetime_units").extend([
        // interval
        "DAY_HOUR",
        "DAY_MICROSECOND",
        "DAY_MINUTE",
        "DAY_SECOND",
        "HOUR_MICROSECOND",
        "HOUR_MINUTE",
        "HOUR_SECOND",
        "MINUTE_MICROSECOND",
        "MINUTE_SECOND",
        "SECOND_MICROSECOND",
        "YEAR_MONTH",
        // interval_time_stamp
        "DAY",
        "WEEK",
        "HOUR",
        "MINUTE",
        "MONTH",
        "QUARTER",
        "SECOND",
        "MICROSECOND",
        "YEAR",
    ]);

    mysql.sets_mut("date_part_function_name").clear();
    mysql
        .sets_mut("date_part_function_name")
        .extend(["EXTRACT", "TIMESTAMPADD", "TIMESTAMPDIFF"]);

    // ============================================================
    // Grammar replacements (overriding ANSI)
    // ============================================================

    // Double-quoted literal segment.
    mysql.add([(
        "DoubleQuotedLiteralSegment".into(),
        TypedParser::new(SyntaxKind::DoubleQuote, SyntaxKind::QuotedLiteral)
            .to_matchable()
            .into(),
    )]);

    // MySQL allows double-quoted identifiers for aliases.
    mysql.add([(
        "DoubleQuotedIdentifierSegment".into(),
        TypedParser::new(SyntaxKind::DoubleQuote, SyntaxKind::QuotedIdentifier)
            .to_matchable()
            .into(),
    )]);

    // DUAL is a special one-row table and must not be schema-qualified.
    mysql.add([(
        "DualIdentifierSegment".into(),
        StringParser::new("DUAL", SyntaxKind::NakedIdentifier)
            .to_matchable()
            .into(),
    )]);

    // AtSignLiteralSegment.
    mysql.add([(
        "AtSignLiteralSegment".into(),
        TypedParser::new(SyntaxKind::AtSignLiteral, SyntaxKind::AtSignLiteral)
            .to_matchable()
            .into(),
    )]);

    // SystemVariableSegment - an optionally scoped @@system variable.
    mysql.add([(
        "SystemVariableSegment".into(),
        RegexParser::new(
            r"@@((session|global|local|persist|persist_only)\.)?[A-Za-z0-9_]+",
            SyntaxKind::SystemVariable,
        )
        .to_matchable()
        .into(),
    )]);

    // A dollar sign is valid anywhere in a MySQL identifier.
    mysql.add([(
        "NakedIdentifierSegment".into(),
        SegmentGenerator::new(|dialect| {
            // Generate the anti template from the set of reserved keywords
            let reserved_keywords = dialect.sets("reserved_keywords");
            let pattern = reserved_keywords.iter().join("|");
            let anti_template = format!("^({pattern})$");

            RegexParser::new(
                "([A-Z0-9_$]*[A-Z$][A-Z0-9_$]*)|_",
                SyntaxKind::NakedIdentifier,
            )
            .anti_template(&anti_template)
            .to_matchable()
        })
        .into(),
    )]);

    // Only known character sets introduce a literal. Other _words can be
    // ordinary columns followed by a quoted alias.
    mysql.sets_mut("character_set_names").extend([
        "ARMSCII8", "ASCII", "BIG5", "BINARY", "CP1250", "CP1251", "CP1256", "CP1257", "CP850",
        "CP852", "CP866", "CP932", "DEC8", "EUCJPMS", "EUCKR", "GB18030", "GB2312", "GBK",
        "GEOSTD8", "GREEK", "HEBREW", "HP8", "KEYBCS2", "KOI8R", "KOI8U", "LATIN1", "LATIN2",
        "LATIN5", "LATIN7", "MACCE", "MACROMAN", "SJIS", "SWE7", "TIS620", "UCS2", "UJIS", "UTF16",
        "UTF16LE", "UTF32", "UTF8MB3", "UTF8MB4", "UTF8",
    ]);
    mysql.add([
        (
            "CharacterSetIntroducerSegment".into(),
            SegmentGenerator::new(|dialect| {
                let names = dialect
                    .sets("character_set_names")
                    .into_iter()
                    .sorted()
                    .join("|");
                RegexParser::new(
                    &format!("_(?:{names})$"),
                    SyntaxKind::CharacterSetIntroducer,
                )
                .to_matchable()
            })
            .into(),
        ),
        (
            "IntroducedLiteralSegment".into(),
            NodeMatcher::new(SyntaxKind::IntroducedLiteral, |_| {
                Sequence::new(vec![
                    Ref::new("CharacterSetIntroducerSegment").to_matchable(),
                    one_of(vec![
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                        Ref::new("NumericLiteralSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "QuotedLiteralSegmentWithN".into(),
            TypedParser::new(SyntaxKind::SingleQuoteWithN, SyntaxKind::QuotedLiteral)
                .to_matchable()
                .into(),
        ),
    ]);

    // Charset names are not identifiers: in particular, RF04 must not flag
    // unreserved keywords such as ASCII when used as charset names.
    mysql.add([(
        "CharacterSetSegment".into(),
        SegmentGenerator::new(|dialect| {
            let reserved_keywords = dialect.sets("reserved_keywords");
            let anti_template = format!("^({})$", reserved_keywords.iter().sorted().join("|"));
            RegexParser::new(r"[A-Z0-9_]*[A-Z][A-Z0-9_]*", SyntaxKind::CharacterSet)
                .anti_template(&anti_template)
                .to_matchable()
        })
        .into(),
    )]);

    // BINARY is a reserved keyword but is also a valid collation name.
    let collation_reference = mysql
        .grammar("CollationReferenceSegment")
        .as_node_matcher_ref()
        .expect("ANSI collation reference is a node matcher")
        .match_grammar(&mysql);
    mysql.replace_grammar(
        "CollationReferenceSegment",
        one_of(vec![
            Ref::keyword("BINARY").to_matchable(),
            collation_reference,
        ])
        .to_matchable(),
    );

    // DoubleQuotedJSONPath.
    mysql.add([(
        "DoubleQuotedJSONPath".into(),
        TypedParser::new(SyntaxKind::DoubleQuote, SyntaxKind::JsonPath)
            .to_matchable()
            .into(),
    )]);

    // SingleQuotedJSONPath.
    mysql.add([(
        "SingleQuotedJSONPath".into(),
        TypedParser::new(SyntaxKind::SingleQuote, SyntaxKind::JsonPath)
            .to_matchable()
            .into(),
    )]);

    // Parameter direction segments.
    mysql.add([
        (
            "OutputParameterSegment".into(),
            StringParser::new("OUT", SyntaxKind::ParameterDirection)
                .to_matchable()
                .into(),
        ),
        (
            "InputParameterSegment".into(),
            StringParser::new("IN", SyntaxKind::ParameterDirection)
                .to_matchable()
                .into(),
        ),
        (
            "InputOutputParameterSegment".into(),
            StringParser::new("INOUT", SyntaxKind::ParameterDirection)
                .to_matchable()
                .into(),
        ),
    ]);

    // LikeGrammar - MySQL/MariaDB support REGEXP alongside LIKE/RLIKE.
    mysql.add([(
        "LikeGrammar".into(),
        one_of(vec![
            Ref::keyword("LIKE").to_matchable(),
            Ref::keyword("RLIKE").to_matchable(),
            Ref::keyword("REGEXP").to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    mysql.add([(
        "CollateGrammar".into(),
        Sequence::new(vec![
            Ref::keyword("COLLATE").to_matchable(),
            Ref::new("CollationReferenceSegment").to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    // RoutineDatatypeGrammar — the type of a routine parameter, return value or
    // local variable: a data type, which may carry a character set, then an
    // optional collation (`type opt_collate` in the server's grammar).
    mysql.add([(
        "RoutineDatatypeGrammar".into(),
        Sequence::new(vec![
            Ref::new("DatatypeSegment").to_matchable(),
            Sequence::new(vec![
                charset_grammar(),
                one_of(vec![
                    Ref::new("CharacterSetSegment").to_matchable(),
                    Ref::keyword("BINARY").to_matchable(),
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Ref::new("CollateGrammar").optional().to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    // ProcedureParameterGrammar — a routine parameter: [IN | OUT | INOUT] name
    // type. The name is required, as on the server (`sp_pdparam`); MySQL allows
    // a direction only on procedure parameters.
    mysql.add([(
        "ProcedureParameterGrammar".into(),
        Sequence::new(vec![
            one_of(vec![
                Ref::new("OutputParameterSegment").to_matchable(),
                Ref::new("InputParameterSegment").to_matchable(),
                Ref::new("InputOutputParameterSegment").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Ref::new("ParameterNameSegment").to_matchable(),
            Ref::new("RoutineDatatypeGrammar").to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    // FunctionParameterGrammar — a function parameter: name type, with no
    // direction (`sp_fdparam`).
    mysql.replace_grammar(
        "FunctionParameterGrammar",
        Sequence::new(vec![
            Ref::new("ParameterNameSegment").to_matchable(),
            Ref::new("RoutineDatatypeGrammar").to_matchable(),
        ])
        .to_matchable(),
    );

    // LocalVariableNameSegment.
    mysql.add([(
        "LocalVariableNameSegment".into(),
        RegexParser::new(r"`?[a-zA-Z0-9_$]*`?", SyntaxKind::Variable)
            .to_matchable()
            .into(),
    )]);

    // SessionVariableNameSegment - @name.
    mysql.add([(
        "SessionVariableNameSegment".into(),
        RegexParser::new(r"[@][a-zA-Z0-9_$]*", SyntaxKind::Variable)
            .to_matchable()
            .into(),
    )]);

    // WalrusOperatorSegment - :=.
    mysql.add([(
        "WalrusOperatorSegment".into(),
        StringParser::new(":=", SyntaxKind::AssignmentOperator)
            .to_matchable()
            .into(),
    )]);

    // VariableAssignmentSegment.
    mysql.add([(
        "VariableAssignmentSegment".into(),
        Sequence::new(vec![
            Ref::new("SessionVariableNameSegment").to_matchable(),
            Ref::new("WalrusOperatorSegment").to_matchable(),
            Ref::new("BaseExpressionElementGrammar").to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    // JSON column path operators.
    mysql.add([
        (
            "ColumnPathOperatorSegment".into(),
            StringParser::new("->", SyntaxKind::ColumnPathOperator)
                .to_matchable()
                .into(),
        ),
        (
            "InlinePathOperatorSegment".into(),
            StringParser::new("->>", SyntaxKind::ColumnPathOperator)
                .to_matchable()
                .into(),
        ),
    ]);

    // BooleanDynamicSystemVariablesGrammar.
    mysql.add([(
        "BooleanDynamicSystemVariablesGrammar".into(),
        one_of(vec![
            one_of(vec![
                Ref::keyword("ON").to_matchable(),
                Ref::keyword("OFF").to_matchable(),
            ])
            .to_matchable(),
            one_of(vec![
                Ref::keyword("TRUE").to_matchable(),
                Ref::keyword("FALSE").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    // Prefix lengths on index key parts should touch the column name, like
    // bracketed datatype arguments (e.g. VARCHAR(255)).
    mysql.add([(
        "IndexColumnPrefixLengthSegment".into(),
        NodeMatcher::new(SyntaxKind::BracketedArguments, |_| {
            Bracketed::new(vec![Ref::new("NumericLiteralSegment").to_matchable()]).to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // BracketedKeyPartListGrammar - (key_part, ...).
    mysql.add([(
        "BracketedKeyPartListGrammar".into(),
        Bracketed::new(vec![
            Delimited::new(vec![
                Sequence::new(vec![
                    one_of(vec![
                        Ref::new("ColumnReferenceSegment").to_matchable(),
                        Sequence::new(vec![
                            Ref::new("ColumnReferenceSegment").to_matchable(),
                            Ref::new("IndexColumnPrefixLengthSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Bracketed::new(vec![Ref::new("ExpressionSegment").to_matchable()])
                            .to_matchable(),
                    ])
                    .to_matchable(),
                    one_of(vec![
                        Ref::keyword("ASC").to_matchable(),
                        Ref::keyword("DESC").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    // ============================================================
    // Grammar replacements
    // ============================================================

    // QuotedIdentifierSegment - MySQL uses backticks.
    mysql.replace_grammar(
        "QuotedIdentifierSegment",
        TypedParser::new(SyntaxKind::BackQuote, SyntaxKind::QuotedIdentifier).to_matchable(),
    );

    mysql.replace_grammar(
        "TableReferenceSegment",
        one_of(vec![
            Ref::new("DualIdentifierSegment").to_matchable(),
            Delimited::new(vec![Ref::new("SingleIdentifierGrammar").to_matchable()])
                .config(|this| {
                    this.delimiter(Ref::new("ObjectReferenceDelimiterGrammar"));
                    this.terminators =
                        vec![Ref::new("ObjectReferenceTerminatorGrammar").to_matchable()];
                    this.allow_gaps = false;
                })
                .to_matchable(),
        ])
        .to_matchable(),
    );

    // LiteralGrammar - add double-quoted literals and system variables.
    let literal_grammar = mysql.grammar("LiteralGrammar");
    mysql.replace_grammar(
        "LiteralGrammar",
        literal_grammar.copy(
            Some(vec![
                Ref::new("DoubleQuotedLiteralSegment").to_matchable(),
                Ref::new("SystemVariableSegment").to_matchable(),
                Ref::new("IntroducedLiteralSegment").to_matchable(),
                Ref::new("QuotedLiteralSegmentWithN").to_matchable(),
            ]),
            None,
            None,
            None,
            vec![],
            false,
        ),
    );

    // MySQL permits parenthesized default values in column constraints.
    let column_constraint_default = mysql.grammar("ColumnConstraintDefaultGrammar");
    mysql.replace_grammar(
        "ColumnConstraintDefaultGrammar",
        one_of(vec![
            Bracketed::new(vec![column_constraint_default.clone()]).to_matchable(),
            column_constraint_default,
        ])
        .to_matchable(),
    );

    // Index hints and partition selection belong to each table expression so
    // they also parse correctly before joins.
    mysql.replace_grammar(
        "PostTableExpressionGrammar",
        one_of(vec![
            Ref::new("IndexHintClauseSegment").to_matchable(),
            Ref::new("SelectPartitionClauseSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    // FromClauseTerminatorGrammar - add FOR, check options, and INTO.
    let from_clause_terminator = mysql.grammar("FromClauseTerminatorGrammar");
    mysql.replace_grammar(
        "FromClauseTerminatorGrammar",
        from_clause_terminator.copy(
            Some(vec![
                Ref::new("ForClauseSegment").to_matchable(),
                Ref::new("SetOperatorSegment").to_matchable(),
                Ref::new("WithNoSchemaBindingClauseSegment").to_matchable(),
                Ref::new("WithCheckOptionSegment").to_matchable(),
                Ref::new("IntoClauseSegment").to_matchable(),
            ]),
            None,
            None,
            None,
            vec![],
            false,
        ),
    );

    // WhereClauseTerminatorGrammar - add INTO clause.
    let where_clause_terminator = mysql.grammar("WhereClauseTerminatorGrammar");
    mysql.replace_grammar(
        "WhereClauseTerminatorGrammar",
        where_clause_terminator.copy(
            Some(vec![Ref::new("IntoClauseSegment").to_matchable()]),
            None,
            None,
            None,
            vec![],
            false,
        ),
    );

    // BaseExpressionElementGrammar - add session and local variables.
    // MySQL has no general type followed by a literal. Keep the explicit
    // date/time constructors and treat BINARY as a unary cast.
    mysql.replace_grammar("TypedLiteralGrammar", Nothing::new().to_matchable());
    let unary = mysql.grammar("Expression_A_Unary_Operator_Grammar");
    mysql.replace_grammar(
        "Expression_A_Unary_Operator_Grammar",
        unary.copy(
            Some(vec![Ref::keyword("BINARY").to_matchable()]),
            None,
            None,
            None,
            vec![],
            false,
        ),
    );
    let base_expr = mysql.grammar("BaseExpressionElementGrammar");
    mysql.replace_grammar(
        "BaseExpressionElementGrammar",
        base_expr.copy(
            Some(vec![
                Ref::new("SessionVariableNameSegment").to_matchable(),
                Ref::new("LocalVariableNameSegment").to_matchable(),
                Ref::new("VariableAssignmentSegment").to_matchable(),
            ]),
            None,
            None,
            Some(vec![
                Sequence::new(vec![
                    Ref::new("DatatypeSegment").to_matchable(),
                    Ref::new("LiteralGrammar").to_matchable(),
                ])
                .to_matchable(),
            ]),
            vec![],
            false,
        ),
    );

    let potential_select =
        mysql.grammar("Expression_D_Potential_Select_Statement_Without_Brackets");
    mysql.replace_grammar(
        "Expression_D_Potential_Select_Statement_Without_Brackets",
        potential_select.copy(
            Some(vec![
                Ref::new("SessionVariableNameSegment").to_matchable(),
                // Allow VALUES() in expressions such as ON DUPLICATE KEY UPDATE.
                Ref::new("ValuesClauseSegment").to_matchable(),
            ]),
            Some(0),
            None,
            None,
            vec![],
            false,
        ),
    );

    // DateTimeLiteralGrammar - MySQL allows optional keyword.
    mysql.replace_grammar(
        "DateTimeLiteralGrammar",
        Sequence::new(vec![
            one_of(vec![
                Ref::keyword("DATE").to_matchable(),
                Ref::keyword("TIME").to_matchable(),
                Ref::keyword("TIMESTAMP").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            one_of(vec![
                TypedParser::new(SyntaxKind::SingleQuote, SyntaxKind::DateConstructorLiteral)
                    .to_matchable(),
                Ref::new("NumericLiteralSegment").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    // QuotedLiteralSegment - MySQL allows whitespace-concatenated string literals.
    mysql.replace_grammar(
        "QuotedLiteralSegment",
        AnyNumberOf::new(vec![
            TypedParser::new(SyntaxKind::SingleQuote, SyntaxKind::QuotedLiteral).to_matchable(),
            Ref::new("DoubleQuotedLiteralSegment").to_matchable(),
        ])
        .config(|this| this.min_times = 1)
        .to_matchable(),
    );

    // AliasExpressionSegment - single- and double-quoted aliases are identifiers.
    mysql.replace_grammar(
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
                Ref::new("DoubleQuotedIdentifierSegment").to_matchable(),
            ])
            .to_matchable(),
            MetaSegment::dedent().to_matchable(),
        ])
        .to_matchable(),
    );

    // UniqueKeyGrammar.
    mysql.replace_grammar(
        "UniqueKeyGrammar",
        Sequence::new(vec![
            Ref::keyword("UNIQUE").to_matchable(),
            Ref::keyword("KEY").optional().to_matchable(),
        ])
        .to_matchable(),
    );

    // CharCharacterSetGrammar.
    mysql.replace_grammar(
        "CharCharacterSetGrammar",
        Ref::keyword("BINARY").to_matchable(),
    );

    // Client commands consume their arguments as raw text and end at the line
    // boundary. Ordinary SQL can still end at EOF without a terminator.
    let delimiters = || AnyNumberOf::new(vec![Ref::new("DelimiterGrammar").to_matchable()]);
    mysql.replace_grammar(
        "FileSegment",
        Sequence::new(vec![
            delimiters().to_matchable(),
            AnyNumberOf::new(vec![
                Sequence::new(vec![
                    one_of(vec![
                        Ref::new("DelimiterStatement").to_matchable(),
                        Ref::new("SourceStatementSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    delimiters().to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::new("StatementSegment").to_matchable(),
                    delimiters().config(|this| this.min_times(1)).to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
            Ref::new("StatementSegment").optional().to_matchable(),
        ])
        .to_matchable(),
    );

    mysql.replace_grammar(
        "DelimiterGrammar",
        one_of(vec![
            Ref::new("SemicolonSegment").to_matchable(),
            TypedParser::new(SyntaxKind::ClientDelimiter, SyntaxKind::StatementTerminator)
                .to_matchable(),
            StringParser::new(r"\G", SyntaxKind::StatementTerminator).to_matchable(),
        ])
        .to_matchable(),
    );

    // ParameterNameSegment.
    mysql.replace_grammar(
        "ParameterNameSegment",
        RegexParser::new(r"`?[A-Za-z0-9_$]*`?", SyntaxKind::Parameter).to_matchable(),
    );

    // AndOperatorGrammar - AND and &&.
    mysql.replace_grammar(
        "AndOperatorGrammar",
        one_of(vec![
            StringParser::new("AND", SyntaxKind::BinaryOperator).to_matchable(),
            StringParser::new("&&", SyntaxKind::BinaryOperator).to_matchable(),
        ])
        .to_matchable(),
    );

    // OrOperatorGrammar - OR, ||, and XOR.
    mysql.replace_grammar(
        "OrOperatorGrammar",
        one_of(vec![
            StringParser::new("OR", SyntaxKind::BinaryOperator).to_matchable(),
            StringParser::new("||", SyntaxKind::BinaryOperator).to_matchable(),
            StringParser::new("XOR", SyntaxKind::BinaryOperator).to_matchable(),
        ])
        .to_matchable(),
    );

    // NotOperatorGrammar - NOT and !.
    mysql.replace_grammar(
        "NotOperatorGrammar",
        one_of(vec![
            StringParser::new("NOT", SyntaxKind::Keyword).to_matchable(),
            StringParser::new("!", SyntaxKind::NotOperator).to_matchable(),
        ])
        .to_matchable(),
    );

    // Expression_C_Grammar - add optional session variable assignment.
    let expr_c = mysql.grammar("Expression_C_Grammar");
    mysql.replace_grammar(
        "Expression_C_Grammar",
        Sequence::new(vec![
            Sequence::new(vec![
                Ref::new("SessionVariableNameSegment").to_matchable(),
                Ref::new("WalrusOperatorSegment").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            expr_c,
        ])
        .to_matchable(),
    );

    // ============================================================
    // MySQL-specific arithmetic operators (DIV, MOD, and bitwise ops)
    // ============================================================

    mysql.add([
        (
            "DivOperatorSegment".into(),
            StringParser::new("DIV", SyntaxKind::BinaryOperator)
                .to_matchable()
                .into(),
        ),
        (
            "ModOperatorSegment".into(),
            StringParser::new("MOD", SyntaxKind::BinaryOperator)
                .to_matchable()
                .into(),
        ),
    ]);

    mysql.replace_grammar(
        "ArithmeticBinaryOperatorGrammar",
        one_of(vec![
            Ref::new("PlusSegment").to_matchable(),
            Ref::new("MinusSegment").to_matchable(),
            Ref::new("DivideSegment").to_matchable(),
            Ref::new("MultiplySegment").to_matchable(),
            Ref::new("ModuloSegment").to_matchable(),
            Ref::new("BitwiseAndSegment").to_matchable(),
            Ref::new("BitwiseOrSegment").to_matchable(),
            Ref::new("BitwiseXorSegment").to_matchable(),
            Ref::new("BitwiseLShiftSegment").to_matchable(),
            Ref::new("BitwiseRShiftSegment").to_matchable(),
            Ref::new("DivOperatorSegment").to_matchable(),
            Ref::new("ModOperatorSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    let binary_operator_grammar = mysql.grammar("BinaryOperatorGrammar");
    mysql.replace_grammar(
        "BinaryOperatorGrammar",
        binary_operator_grammar.copy(
            Some(vec![
                Ref::new("ColumnPathOperatorSegment").to_matchable(),
                Ref::new("InlinePathOperatorSegment").to_matchable(),
            ]),
            None,
            None,
            None,
            vec![],
            false,
        ),
    );

    // MySQL 8.0+ supports CTEs with DML statements.
    mysql.replace_grammar(
        "NonWithSelectableGrammar",
        one_of(vec![
            Ref::new("SetExpressionSegment").to_matchable(),
            Ref::new("SelectStatementSegment").to_matchable(),
            Ref::new("NonSetSelectableGrammar").to_matchable(),
            Ref::new("UpdateStatementSegment").to_matchable(),
            Ref::new("InsertStatementSegment").to_matchable(),
            Ref::new("DeleteStatementSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    // ============================================================
    // Segment definitions
    // ============================================================

    // DatatypeSegment.
    mysql.replace_grammar(
        "DatatypeSegment",
        one_of(vec![
            Ref::new("TimeWithTZGrammar").to_matchable(),
            Sequence::new(vec![
                Ref::keyword("DOUBLE").to_matchable(),
                Ref::keyword("PRECISION").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("SIGNED").to_matchable(),
                    Ref::keyword("UNSIGNED").to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("INTEGER").optional().to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                one_of(vec![
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("CHARACTER").to_matchable(),
                            Ref::keyword("BINARY").to_matchable(),
                        ])
                        .to_matchable(),
                        one_of(vec![
                            Ref::keyword("VARYING").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("LARGE").to_matchable(),
                                Ref::keyword("OBJECT").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Sequence::new(vec![
                            Ref::new("SingleIdentifierGrammar").to_matchable(),
                            Ref::new("DotSegment").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Ref::new("DatatypeIdentifierSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::new("BracketedArguments").optional().to_matchable(),
                one_of(vec![
                    Ref::new("CharCharacterSetGrammar").to_matchable(),
                    Ref::keyword("SIGNED").to_matchable(),
                    Ref::keyword("UNSIGNED").to_matchable(),
                    Ref::keyword("ZEROFILL").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("ZEROFILL").to_matchable(),
                        Ref::keyword("UNSIGNED").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("UNSIGNED").to_matchable(),
                        Ref::keyword("ZEROFILL").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable(),
            Ref::new("ArrayTypeSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    // Parenthesized timestamp functions in MySQL/MariaDB column defaults.
    mysql.add([
        (
            "CurrentTimestampLikeFunctionNameSegment".into(),
            NodeMatcher::new(SyntaxKind::FunctionName, |_| {
                one_of(vec![
                    Ref::keyword("CURRENT_TIMESTAMP").to_matchable(),
                    Ref::keyword("NOW").to_matchable(),
                    Ref::keyword("LOCALTIME").to_matchable(),
                    Ref::keyword("LOCALTIMESTAMP").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "CurrentTimestampLikeFunctionContentsSegment".into(),
            NodeMatcher::new(SyntaxKind::FunctionContents, |_| {
                Bracketed::new(vec![
                    Ref::new("NumericLiteralSegment").optional().to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "CurrentTimestampLikeFunctionSegment".into(),
            NodeMatcher::new(SyntaxKind::Function, |_| {
                Sequence::new(vec![
                    Ref::new("CurrentTimestampLikeFunctionNameSegment").to_matchable(),
                    Ref::new("CurrentTimestampLikeFunctionContentsSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
    ]);

    // JSON_TABLE column definitions create output identifiers; they are not
    // references to columns of an enclosing SELECT.
    mysql.add([
        (
            "JsonTableColumnsClauseSegment".into(),
            NodeMatcher::new(SyntaxKind::JsonTableColumnsClause, |_| {
                let column_definition = one_of(vec![
                    Sequence::new(vec![
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                        Ref::keyword("FOR").to_matchable(),
                        Ref::keyword("ORDINALITY").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("NESTED").to_matchable(),
                        Ref::keyword("PATH").optional().to_matchable(),
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                        Ref::new("JsonTableColumnsClauseSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                        Ref::new("DatatypeSegment").to_matchable(),
                        one_of(vec![
                            Sequence::new(vec![
                                Ref::keyword("EXISTS").to_matchable(),
                                Ref::keyword("PATH").to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("PATH").to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                                AnyNumberOf::new(vec![
                                    Sequence::new(vec![
                                        one_of(vec![
                                            Ref::keyword("NULL").to_matchable(),
                                            Ref::keyword("ERROR").to_matchable(),
                                            Sequence::new(vec![
                                                Ref::keyword("DEFAULT").to_matchable(),
                                                Ref::new("QuotedLiteralSegment").to_matchable(),
                                            ])
                                            .to_matchable(),
                                        ])
                                        .to_matchable(),
                                        Ref::keyword("ON").to_matchable(),
                                        one_of(vec![
                                            Ref::keyword("EMPTY").to_matchable(),
                                            Ref::keyword("ERROR").to_matchable(),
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
                    ])
                    .to_matchable(),
                ])
                .to_matchable();

                Sequence::new(vec![
                    Ref::keyword("COLUMNS").to_matchable(),
                    Bracketed::new(vec![Delimited::new(vec![column_definition]).to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "JsonTableFunctionContentsSegment".into(),
            NodeMatcher::new(SyntaxKind::FunctionContents, |_| {
                Bracketed::new(vec![
                    Ref::new("ExpressionSegment").to_matchable(),
                    Ref::new("CommaSegment").to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    Ref::new("JsonTableColumnsClauseSegment").to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "JsonTableFunctionNameSegment".into(),
            NodeMatcher::new(SyntaxKind::FunctionName, |_| {
                StringParser::new("JSON_TABLE", SyntaxKind::FunctionNameIdentifier).to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "JsonValueFunctionContentsSegment".into(),
            NodeMatcher::new(SyntaxKind::FunctionContents, |_| {
                Bracketed::new(vec![
                    Ref::new("ExpressionSegment").to_matchable(),
                    Ref::new("CommaSegment").to_matchable(),
                    Ref::new("ExpressionSegment").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("RETURNING").to_matchable(),
                        Ref::new("DatatypeSegment").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("CHARACTER").to_matchable(),
                            Ref::keyword("SET").to_matchable(),
                            Ref::new("NakedIdentifierSegment").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    AnyNumberOf::new(vec![
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("NULL").to_matchable(),
                                Ref::keyword("ERROR").to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("DEFAULT").to_matchable(),
                                    Ref::new("ExpressionSegment").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::keyword("ON").to_matchable(),
                            one_of(vec![
                                Ref::keyword("EMPTY").to_matchable(),
                                Ref::keyword("ERROR").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.max_times(2))
                    .to_matchable(),
                ])
                .to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "JsonValueFunctionNameSegment".into(),
            NodeMatcher::new(SyntaxKind::FunctionName, |_| {
                StringParser::new("JSON_VALUE", SyntaxKind::FunctionNameIdentifier).to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ConvertFunctionNameSegment".into(),
            NodeMatcher::new(SyntaxKind::FunctionName, |_| {
                StringParser::new("CONVERT", SyntaxKind::FunctionNameIdentifier).to_matchable()
            })
            .to_matchable()
            .into(),
        ),
        (
            "ConvertFunctionContentsSegment".into(),
            NodeMatcher::new(SyntaxKind::FunctionContents, |_| {
                Bracketed::new(vec![
                    Ref::new("ExpressionSegment").to_matchable(),
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::new("CommaSegment").to_matchable(),
                            Ref::new("DatatypeSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("USING").to_matchable(),
                            one_of(vec![
                                Ref::keyword("BINARY").to_matchable(),
                                Ref::new("NakedIdentifierSegment").to_matchable(),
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

    mysql.add([(
        "AggregateLimitClauseGrammar".into(),
        Nothing::new().to_matchable().into(),
    )]);
    let group_concat = aggregate_function(
        &mut mysql,
        "GroupConcatFunctionNameSegment",
        |_| StringParser::new("GROUP_CONCAT", SyntaxKind::FunctionNameIdentifier).to_matchable(),
        |_| aggregate_contents(true),
    );

    let function_grammar = mysql
        .grammar("FunctionSegment")
        .as_node_matcher_ref()
        .unwrap()
        .match_grammar(&mysql);
    mysql.replace_grammar(
        "FunctionSegment",
        one_of(vec![
            Sequence::new(vec![
                Ref::new("JsonTableFunctionNameSegment").to_matchable(),
                Ref::new("JsonTableFunctionContentsSegment").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::new("JsonValueFunctionNameSegment").to_matchable(),
                Ref::new("JsonValueFunctionContentsSegment").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::new("ConvertFunctionNameSegment").to_matchable(),
                Ref::new("ConvertFunctionContentsSegment").to_matchable(),
            ])
            .to_matchable(),
            group_concat,
            function_grammar,
        ])
        .to_matchable(),
    );

    // ColumnDefinitionSegment.
    mysql.replace_grammar(
        "ColumnDefinitionSegment",
        Sequence::new(vec![
            Ref::new("SingleIdentifierGrammar").to_matchable(),
            one_of(vec![
                Ref::new("DatatypeSegment")
                    .exclude(one_of(vec![
                        Ref::keyword("DATETIME").to_matchable(),
                        Ref::keyword("TIMESTAMP").to_matchable(),
                    ]))
                    .to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("DATETIME").to_matchable(),
                        Ref::keyword("TIMESTAMP").to_matchable(),
                    ])
                    .to_matchable(),
                    // Precision
                    Ref::new("BracketedArguments").optional().to_matchable(),
                    // Allow NULL/NOT NULL, DEFAULT, and ON UPDATE in any order
                    AnyNumberOf::new(vec![
                        Sequence::new(vec![
                            Sequence::new(vec![Ref::keyword("NOT").to_matchable()])
                                .config(|this| this.optional())
                                .to_matchable(),
                            Ref::keyword("NULL").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("DEFAULT").to_matchable(),
                            one_of(vec![
                                Ref::new("CurrentTimestampLikeFunctionSegment").to_matchable(),
                                Ref::new("BareFunctionSegment").to_matchable(),
                                Ref::new("NumericLiteralSegment").to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                                Ref::keyword("NULL").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("ON").to_matchable(),
                            Ref::keyword("UPDATE").to_matchable(),
                            one_of(vec![
                                Ref::new("CurrentTimestampLikeFunctionSegment").to_matchable(),
                                Ref::new("BareFunctionSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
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
            Bracketed::new(vec![
                Ref::new("ExpressionSegment").optional().to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            AnyNumberOf::new(vec![
                Ref::new("ColumnConstraintSegment")
                    .optional()
                    .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    // CreateTableStatementSegment - ANSI grammar plus MySQL table options and
    // an optional AS before the SELECT source.
    mysql.replace_grammar(
        "CreateTableStatementSegment",
        create_table_grammar(
            one_of(vec![
                Sequence::new(vec![
                    Bracketed::new(vec![
                        Delimited::new(vec![
                            one_of(vec![
                                Ref::new("TableConstraintSegment").to_matchable(),
                                Ref::new("ColumnDefinitionSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("CommentClauseSegment").optional().to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("AS").optional().to_matchable(),
                        optionally_bracketed(vec![Ref::new("SelectableGrammar").to_matchable()])
                            .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("AS").optional().to_matchable(),
                    optionally_bracketed(vec![Ref::new("SelectableGrammar").to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("LIKE").to_matchable(),
                    Ref::new("TableReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ),
    );

    // CreateUserStatementSegment.
    mysql.replace_grammar("CreateUserStatementSegment", create_user_grammar(false));

    mysql.replace_grammar(
        "ColumnConstraintSegment",
        column_constraint_grammar(false, false),
    );

    // IndexTypeGrammar.
    mysql.add([(
        "IndexTypeGrammar".into(),
        Sequence::new(vec![
            Ref::keyword("USING").to_matchable(),
            one_of(vec![
                Ref::keyword("BTREE").to_matchable(),
                Ref::keyword("HASH").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    // IndexOptionsSegment.
    mysql.add([(
        "IndexOptionsSegment".into(),
        any_set_of(vec![
            Sequence::new(vec![
                Ref::keyword("KEY_BLOCK_SIZE").to_matchable(),
                Ref::new("EqualsSegment").optional().to_matchable(),
                Ref::new("NumericLiteralSegment").to_matchable(),
            ])
            .to_matchable(),
            Ref::new("IndexTypeGrammar").to_matchable(),
            Sequence::new(vec![
                Ref::keyword("WITH").to_matchable(),
                Ref::keyword("PARSER").to_matchable(),
                Ref::new("ObjectReferenceSegment").to_matchable(),
            ])
            .to_matchable(),
            Ref::new("CommentClauseSegment").to_matchable(),
            one_of(vec![
                Ref::keyword("VISIBLE").to_matchable(),
                Ref::keyword("INVISIBLE").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("ENGINE_ATTRIBUTE").to_matchable(),
                Ref::new("EqualsSegment").optional().to_matchable(),
                Ref::new("QuotedLiteralSegment").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("SECONDARY_ENGINE_ATTRIBUTE").to_matchable(),
                Ref::new("EqualsSegment").optional().to_matchable(),
                Ref::new("QuotedLiteralSegment").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    // TableConstraintSegment.
    mysql.replace_grammar(
        "TableConstraintSegment",
        one_of(vec![
            Sequence::new(vec![
                Sequence::new(vec![
                    Ref::keyword("CONSTRAINT").to_matchable(),
                    Ref::new("ObjectReferenceSegment").optional().to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                one_of(vec![
                    // UNIQUE [INDEX | KEY]
                    Sequence::new(vec![
                        Ref::keyword("UNIQUE").to_matchable(),
                        one_of(vec![
                            Ref::keyword("INDEX").to_matchable(),
                            Ref::keyword("KEY").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Ref::new("IndexReferenceSegment").optional().to_matchable(),
                        Ref::new("IndexTypeGrammar").optional().to_matchable(),
                        Ref::new("BracketedKeyPartListGrammar").to_matchable(),
                        Ref::new("IndexOptionsSegment").optional().to_matchable(),
                    ])
                    .to_matchable(),
                    // PRIMARY KEY
                    Sequence::new(vec![
                        Ref::new("PrimaryKeyGrammar").to_matchable(),
                        Ref::new("IndexTypeGrammar").optional().to_matchable(),
                        Ref::new("BracketedKeyPartListGrammar").to_matchable(),
                        Ref::new("IndexOptionsSegment").optional().to_matchable(),
                    ])
                    .to_matchable(),
                    // FOREIGN KEY
                    Sequence::new(vec![
                        Ref::new("ForeignKeyGrammar").to_matchable(),
                        Ref::new("IndexReferenceSegment").optional().to_matchable(),
                        Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                        Ref::keyword("REFERENCES").to_matchable(),
                        Ref::new("ColumnReferenceSegment").to_matchable(),
                        Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                        AnyNumberOf::new(vec![
                            Sequence::new(vec![
                                Ref::keyword("ON").to_matchable(),
                                one_of(vec![
                                    Ref::keyword("DELETE").to_matchable(),
                                    Ref::keyword("UPDATE").to_matchable(),
                                ])
                                .to_matchable(),
                                one_of(vec![
                                    Ref::keyword("RESTRICT").to_matchable(),
                                    Ref::keyword("CASCADE").to_matchable(),
                                    Sequence::new(vec![
                                        Ref::keyword("SET").to_matchable(),
                                        Ref::keyword("NULL").to_matchable(),
                                    ])
                                    .to_matchable(),
                                    Sequence::new(vec![
                                        Ref::keyword("NO").to_matchable(),
                                        Ref::keyword("ACTION").to_matchable(),
                                    ])
                                    .to_matchable(),
                                    Sequence::new(vec![
                                        Ref::keyword("SET").to_matchable(),
                                        Ref::keyword("DEFAULT").to_matchable(),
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
                    // CHECK
                    Sequence::new(vec![
                        Ref::keyword("CHECK").to_matchable(),
                        Bracketed::new(vec![Ref::new("ExpressionSegment").to_matchable()])
                            .to_matchable(),
                        one_of(vec![
                            Ref::keyword("ENFORCED").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("NOT").to_matchable(),
                                Ref::keyword("ENFORCED").to_matchable(),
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
            // {INDEX | KEY}
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("INDEX").to_matchable(),
                    Ref::keyword("KEY").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("IndexReferenceSegment").optional().to_matchable(),
                Ref::new("IndexTypeGrammar").optional().to_matchable(),
                Ref::new("BracketedKeyPartListGrammar").to_matchable(),
                Ref::new("IndexOptionsSegment").optional().to_matchable(),
            ])
            .to_matchable(),
            // {FULLTEXT | SPATIAL}
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("FULLTEXT").to_matchable(),
                    Ref::keyword("SPATIAL").to_matchable(),
                ])
                .to_matchable(),
                one_of(vec![
                    Ref::keyword("INDEX").to_matchable(),
                    Ref::keyword("KEY").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::new("IndexReferenceSegment").optional().to_matchable(),
                Ref::new("BracketedKeyPartListGrammar").to_matchable(),
                Ref::new("IndexOptionsSegment").optional().to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    // CreateIndexStatementSegment.
    mysql.replace_grammar(
        "CreateIndexStatementSegment",
        Sequence::new(vec![
            Ref::keyword("CREATE").to_matchable(),
            one_of(vec![
                Ref::keyword("UNIQUE").to_matchable(),
                Ref::keyword("FULLTEXT").to_matchable(),
                Ref::keyword("SPATIAL").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Ref::keyword("INDEX").to_matchable(),
            Ref::new("IndexReferenceSegment").to_matchable(),
            Ref::new("IndexTypeGrammar").optional().to_matchable(),
            Ref::keyword("ON").to_matchable(),
            Ref::new("TableReferenceSegment").to_matchable(),
            Ref::new("BracketedKeyPartListGrammar").to_matchable(),
            Ref::new("IndexOptionsSegment").optional().to_matchable(),
            any_set_of(vec![
                Sequence::new(vec![
                    Ref::keyword("ALGORITHM").to_matchable(),
                    Ref::new("EqualsSegment").optional().to_matchable(),
                    one_of(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
                        Ref::keyword("INPLACE").to_matchable(),
                        Ref::keyword("COPY").to_matchable(),
                        Ref::keyword("NOCOPY").to_matchable(),
                        Ref::keyword("INSTANT").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("LOCK").to_matchable(),
                    Ref::new("EqualsSegment").optional().to_matchable(),
                    one_of(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
                        Ref::keyword("NONE").to_matchable(),
                        Ref::keyword("SHARED").to_matchable(),
                        Ref::keyword("EXCLUSIVE").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    // IntervalExpressionSegment.
    mysql.replace_grammar(
        "IntervalExpressionSegment",
        Sequence::new(vec![
            Ref::keyword("INTERVAL").to_matchable(),
            one_of(vec![
                Ref::new("DatetimeUnitSegment").to_matchable(),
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

    // RoleReferenceSegment.
    mysql.replace_grammar(
        "RoleReferenceSegment",
        one_of(vec![
            Sequence::new(vec![
                one_of(vec![
                    Ref::new("NakedIdentifierSegment").to_matchable(),
                    Ref::new("QuotedIdentifierSegment").to_matchable(),
                    Ref::new("SingleQuotedIdentifierSegment").to_matchable(),
                    Ref::new("DoubleQuotedLiteralSegment").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::new("AtSignLiteralSegment").to_matchable(),
                    one_of(vec![
                        Ref::new("NakedIdentifierSegment").to_matchable(),
                        Ref::new("QuotedIdentifierSegment").to_matchable(),
                        Ref::new("SingleQuotedIdentifierSegment").to_matchable(),
                        Ref::new("DoubleQuotedLiteralSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("CURRENT_USER").to_matchable(),
                Bracketed::new(vec![])
                    .config(|this| this.optional())
                    .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    // UpsertClauseListSegment - ON DUPLICATE KEY UPDATE.
    mysql.add([(
        "UpsertClauseListSegment".into(),
        NodeMatcher::new(SyntaxKind::UpsertClauseList, |_| {
            Sequence::new(vec![
                Ref::keyword("ON").to_matchable(),
                Ref::keyword("DUPLICATE").to_matchable(),
                Ref::keyword("KEY").to_matchable(),
                Ref::keyword("UPDATE").to_matchable(),
                MetaSegment::indent().to_matchable(),
                Delimited::new(vec![Ref::new("SetClauseSegment").to_matchable()]).to_matchable(),
                MetaSegment::dedent().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // InsertRowAliasSegment.
    mysql.add([(
        "InsertRowAliasSegment".into(),
        NodeMatcher::new(SyntaxKind::InsertRowAlias, |_| {
            Sequence::new(vec![
                Ref::keyword("AS").to_matchable(),
                Ref::new("SingleIdentifierGrammar").to_matchable(),
                Bracketed::new(vec![Ref::new("SingleIdentifierListSegment").to_matchable()])
                    .config(|this| this.optional())
                    .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // InsertStatementSegment.
    mysql.replace_grammar(
        "InsertStatementSegment",
        insert_statement_grammar(true, false),
    );

    // DeleteTargetTableSegment.
    // A target table used in a `DELETE` statement, permitting a trailing `.*`
    // after each table name in multi-table delete syntax.
    // https://dev.mysql.com/doc/refman/8.0/en/delete.html
    mysql.add([(
        "DeleteTargetTableSegment".into(),
        NodeMatcher::new(SyntaxKind::DeleteTargetTable, |_| {
            Sequence::new(vec![
                Ref::new("TableReferenceSegment").to_matchable(),
                Sequence::new(vec![
                    Ref::new("DotSegment").to_matchable(),
                    Ref::new("StarSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // DeleteStatementSegment.
    mysql.replace_grammar(
        "DeleteStatementSegment",
        delete_statement_grammar(false, false),
    );

    // DeclareStatement.
    mysql.add([(
        "DeclareStatement".into(),
        NodeMatcher::new(SyntaxKind::DeclareStatement, |_| {
            one_of(vec![
                // DECLARE cursor
                Sequence::new(vec![
                    Ref::keyword("DECLARE").to_matchable(),
                    Ref::new("NakedIdentifierSegment").to_matchable(),
                    Ref::keyword("CURSOR").to_matchable(),
                    Ref::keyword("FOR").to_matchable(),
                    // The query is indented under the declaration. Only a query
                    // is allowed here (`select_stmt` in MySQL, `select` in
                    // MariaDB); both include VALUES.
                    MetaSegment::indent().to_matchable(),
                    one_of(vec![
                        optionally_bracketed(vec![
                            Ref::new("WithCompoundStatementSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("NonWithSelectableGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                    MetaSegment::dedent().to_matchable(),
                ])
                .to_matchable(),
                // DECLARE handler
                Sequence::new(vec![
                    Ref::keyword("DECLARE").to_matchable(),
                    one_of(vec![
                        Ref::keyword("CONTINUE").to_matchable(),
                        Ref::keyword("EXIT").to_matchable(),
                        Ref::keyword("UNDO").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("HANDLER").to_matchable(),
                    Ref::keyword("FOR").to_matchable(),
                    one_of(vec![
                        Ref::keyword("SQLEXCEPTION").to_matchable(),
                        Ref::keyword("SQLWARNING").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("NOT").to_matchable(),
                            Ref::keyword("FOUND").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("SQLSTATE").to_matchable(),
                            Ref::keyword("VALUE").optional().to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        one_of(vec![
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                            Ref::new("NumericLiteralSegment").to_matchable(),
                            Ref::new("NakedIdentifierSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("ProceduralBodyGrammar").to_matchable(),
                ])
                .to_matchable(),
                // DECLARE condition
                Sequence::new(vec![
                    Ref::keyword("DECLARE").to_matchable(),
                    Ref::new("NakedIdentifierSegment").to_matchable(),
                    Ref::keyword("CONDITION").to_matchable(),
                    Ref::keyword("FOR").to_matchable(),
                    one_of(vec![
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                        Ref::new("NumericLiteralSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                // DECLARE local variable
                Sequence::new(vec![
                    Ref::keyword("DECLARE").to_matchable(),
                    Delimited::new(vec![Ref::new("LocalVariableNameSegment").to_matchable()])
                        .to_matchable(),
                    Ref::new("RoutineDatatypeGrammar").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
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
    )]);

    mysql.add([
        (
            "ClientCommandIgnoredSegment".into(),
            TypedParser::new(
                SyntaxKind::ClientCommandIgnored,
                SyntaxKind::ClientCommandIgnored,
            )
            .to_matchable()
            .into(),
        ),
        (
            "DelimiterStatement".into(),
            NodeMatcher::new(SyntaxKind::DelimiterStatement, |_| {
                client_command("DELIMITER", r"\D", SyntaxKind::DelimiterArgument)
            })
            .to_matchable()
            .into(),
        ),
        (
            "SourceStatementSegment".into(),
            NodeMatcher::new(SyntaxKind::SourceStatement, |_| {
                client_command("SOURCE", r"\.", SyntaxKind::SourceFileName)
            })
            .to_matchable()
            .into(),
        ),
    ]);

    // DefinerSegment.
    mysql.add([(
        "DefinerSegment".into(),
        NodeMatcher::new(SyntaxKind::DefinerSegment, |_| {
            Sequence::new(vec![
                Ref::keyword("DEFINER").to_matchable(),
                Ref::new("EqualsSegment").to_matchable(),
                Ref::new("RoleReferenceSegment").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // CharacteristicStatement.
    mysql.add([(
        "CharacteristicStatement".into(),
        NodeMatcher::new(SyntaxKind::CharacteristicStatement, |_| {
            // Any number of characteristics, in any order, including COMMENT, as
            // in the server's grammar (`sp_c_chistics`). Repeats are allowed;
            // the server keeps the last.
            AnyNumberOf::new(vec![
                Ref::new("CommentClauseSegment").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("LANGUAGE").to_matchable(),
                    Ref::keyword("SQL").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("NOT").optional().to_matchable(),
                    Ref::keyword("DETERMINISTIC").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("CONTAINS").to_matchable(),
                    Ref::keyword("SQL").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("NO").to_matchable(),
                    Ref::keyword("SQL").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("READS").to_matchable(),
                    Ref::keyword("SQL").to_matchable(),
                    Ref::keyword("DATA").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("MODIFIES").to_matchable(),
                    Ref::keyword("SQL").to_matchable(),
                    Ref::keyword("DATA").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SQL").to_matchable(),
                    Ref::keyword("SECURITY").to_matchable(),
                    one_of(vec![
                        Ref::keyword("DEFINER").to_matchable(),
                        Ref::keyword("INVOKER").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.min_times(1))
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // ProceduralBodyGrammar - the body of a routine, trigger, event or handler:
    // a `BEGIN ... END` block, which keeps `BEGIN` at the header's level and
    // indents its own contents, or a single statement, indented under the
    // header.
    mysql.add([(
        "ProceduralBodyGrammar".into(),
        one_of(vec![
            Ref::new("CompoundStatementSegment").to_matchable(),
            Sequence::new(vec![
                MetaSegment::indent().to_matchable(),
                Ref::new("StatementSegment").to_matchable(),
                MetaSegment::dedent().to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    // FunctionDefinitionGrammar (body of CREATE FUNCTION/PROCEDURE).
    mysql.add([(
        "FunctionDefinitionGrammar".into(),
        NodeMatcher::new(SyntaxKind::FunctionDefinition, |_| {
            Ref::new("ProceduralBodyGrammar").to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // CompoundStatementSegment - a `BEGIN ... END` compound statement.
    //
    // Distinct from the `BEGIN` which starts a transaction, which is handled by
    // `TransactionStatementSegment`. Within a stored program `BEGIN` always
    // opens a block.
    //
    // https://dev.mysql.com/doc/refman/8.0/en/begin-end.html
    mysql.add([(
        "CompoundStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::CompoundStatement, |_| {
            Sequence::new(vec![
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("ColonSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("BEGIN").to_matchable(),
                MetaSegment::indent().to_matchable(),
                Ref::new("StatementListSegment").optional().to_matchable(),
                MetaSegment::dedent().to_matchable(),
                Ref::keyword("END").to_matchable(),
                Ref::new("SingleIdentifierGrammar")
                    .optional()
                    .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // CreateProcedureStatementSegment.
    mysql.add([(
        "CreateProcedureStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::CreateProcedureStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("CREATE").to_matchable(),
                Ref::new("DefinerSegment").optional().to_matchable(),
                Ref::keyword("PROCEDURE").to_matchable(),
                Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                Ref::new("FunctionNameSegment").to_matchable(),
                Ref::new("ProcedureParameterListGrammar").to_matchable(),
                Ref::new("CharacteristicStatement")
                    .optional()
                    .to_matchable(),
                Ref::new("FunctionDefinitionGrammar").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // CreateFunctionStatementSegment.
    mysql.replace_grammar(
        "CreateFunctionStatementSegment",
        Sequence::new(vec![
            Ref::keyword("CREATE").to_matchable(),
            Ref::new("DefinerSegment").optional().to_matchable(),
            Ref::keyword("FUNCTION").to_matchable(),
            Ref::new("IfNotExistsGrammar").optional().to_matchable(),
            Ref::new("FunctionNameSegment").to_matchable(),
            Ref::new("FunctionParameterListGrammar").to_matchable(),
            Sequence::new(vec![
                Ref::keyword("RETURNS").to_matchable(),
                Ref::new("RoutineDatatypeGrammar").to_matchable(),
            ])
            .to_matchable(),
            Ref::new("CharacteristicStatement")
                .optional()
                .to_matchable(),
            Ref::new("FunctionDefinitionGrammar").to_matchable(),
        ])
        .to_matchable(),
    );

    // ProcedureParameterListGrammar.
    mysql.add([(
        "ProcedureParameterListGrammar".into(),
        NodeMatcher::new(SyntaxKind::ProcedureParameterList, |_| {
            Bracketed::new(vec![
                Delimited::new(vec![Ref::new("ProcedureParameterGrammar").to_matchable()])
                    .config(|this| this.optional())
                    .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // TransactionStatementSegment.
    mysql.replace_grammar(
        "TransactionStatementSegment",
        one_of(vec![
            Sequence::new(vec![
                Ref::keyword("START").to_matchable(),
                Ref::keyword("TRANSACTION").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("BEGIN").to_matchable(),
                Ref::keyword("WORK").optional().to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("COMMIT").to_matchable(),
                Ref::keyword("WORK").optional().to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("AND").to_matchable(),
                    Ref::keyword("NO").optional().to_matchable(),
                    Ref::keyword("CHAIN").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("ROLLBACK").to_matchable(),
                Ref::keyword("WORK").optional().to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    // SetAssignmentStatementSegment.
    mysql.add([(
        "SetAssignmentStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::SetStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("SET").to_matchable(),
                Delimited::new(vec![
                    Sequence::new(vec![
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("NEW").to_matchable(),
                                Ref::keyword("OLD").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("DotSegment").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        one_of(vec![
                            Ref::keyword("GLOBAL").to_matchable(),
                            Ref::keyword("PERSIST").to_matchable(),
                            Ref::keyword("PERSIST_ONLY").to_matchable(),
                            Ref::keyword("SESSION").to_matchable(),
                            Ref::keyword("LOCAL").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        one_of(vec![
                            Ref::new("SessionVariableNameSegment").to_matchable(),
                            Ref::new("LocalVariableNameSegment").to_matchable(),
                            Ref::new("SystemVariableSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        one_of(vec![
                            Ref::new("EqualsSegment").to_matchable(),
                            Ref::new("WalrusOperatorSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        AnyNumberOf::new(vec![
                            Ref::new("NumericLiteralSegment").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                            Ref::new("DoubleQuotedLiteralSegment").to_matchable(),
                            Ref::new("SessionVariableNameSegment").to_matchable(),
                            Ref::new("SystemVariableSegment").to_matchable(),
                            Ref::new("BooleanDynamicSystemVariablesGrammar").to_matchable(),
                            Ref::new("LocalVariableNameSegment").to_matchable(),
                            Ref::new("FunctionSegment").to_matchable(),
                            Ref::new("ArithmeticBinaryOperatorGrammar").to_matchable(),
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
    )]);

    // StatementListSegment - the statements in a block, loop or IF branch.
    //
    // One or more statements, each followed by its delimiter. A block ends where
    // the next word cannot start a statement (`END`, `UNTIL`, `ELSEIF`, `ELSE`);
    // sqruff's `TransactionStatementSegment` can match a bare `END`, so these
    // terminators are excluded explicitly.
    mysql.add([(
        "StatementListSegment".into(),
        NodeMatcher::new(SyntaxKind::StatementList, |_| {
            AnyNumberOf::new(vec![
                Sequence::new(vec![
                    Ref::new("StatementSegment")
                        .exclude(one_of(vec![
                            Ref::keyword("ELSEIF").to_matchable(),
                            Ref::keyword("ELSE").to_matchable(),
                            Ref::keyword("UNTIL").to_matchable(),
                            Ref::keyword("END").to_matchable(),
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
    )]);

    // IfExpressionStatement.
    mysql.add([(
        "IfExpressionStatement".into(),
        NodeMatcher::new(SyntaxKind::IfThenStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("IF").to_matchable(),
                // Each condition takes an implicit indent, as a WHERE clause does.
                MetaSegment::implicit_indent().to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
                MetaSegment::dedent().to_matchable(),
                Ref::keyword("THEN").to_matchable(),
                MetaSegment::indent().to_matchable(),
                Ref::new("StatementListSegment").to_matchable(),
                MetaSegment::dedent().to_matchable(),
                AnyNumberOf::new(vec![
                    Sequence::new(vec![
                        Ref::keyword("ELSEIF").to_matchable(),
                        MetaSegment::implicit_indent().to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                        MetaSegment::dedent().to_matchable(),
                        Ref::keyword("THEN").to_matchable(),
                        MetaSegment::indent().to_matchable(),
                        Ref::new("StatementListSegment").to_matchable(),
                        MetaSegment::dedent().to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ELSE").to_matchable(),
                    MetaSegment::indent().to_matchable(),
                    Ref::new("StatementListSegment").to_matchable(),
                    MetaSegment::dedent().to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("END").to_matchable(),
                Ref::keyword("IF").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // The branches of a CASE statement, shared by its simple and searched forms.
    mysql.add([(
        "CaseStatementBranchesGrammar".into(),
        Sequence::new(vec![
            MetaSegment::indent().to_matchable(),
            AnyNumberOf::new(vec![
                Ref::new("CaseStatementWhenClauseSegment").to_matchable(),
            ])
            .config(|this| this.min_times = 1)
            .to_matchable(),
            Ref::new("CaseStatementElseClauseSegment")
                .optional()
                .to_matchable(),
            MetaSegment::dedent().to_matchable(),
            Ref::keyword("END").to_matchable(),
            Ref::keyword("CASE").to_matchable(),
        ])
        .to_matchable()
        .into(),
    )]);

    // CaseStatementSegment - a `CASE ... END CASE` statement, the procedural
    // form of `CASE`. Unlike the `CASE` expression, which ends with a plain
    // `END` and evaluates to a value, each branch here holds statements. The
    // simple form compares a case value with each `WHEN` value; the searched
    // form tests each `WHEN` condition.
    mysql.add([(
        "CaseStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::CaseStatement, |_| {
            one_of(vec![
                // Searched form: CASE WHEN search_condition THEN ...
                Sequence::new(vec![
                    Ref::keyword("CASE").to_matchable(),
                    Ref::new("CaseStatementBranchesGrammar").to_matchable(),
                ])
                .to_matchable(),
                // Simple form: CASE case_value WHEN when_value THEN ...
                Sequence::new(vec![
                    Ref::keyword("CASE").to_matchable(),
                    Ref::new("ExpressionSegment").to_matchable(),
                    Ref::new("CaseStatementBranchesGrammar").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // CaseStatementWhenClauseSegment - a `WHEN ... THEN` branch of a `CASE`
    // statement. Shares its type with the `CASE` expression's branch, so that a
    // rule can treat both alike.
    mysql.add([(
        "CaseStatementWhenClauseSegment".into(),
        NodeMatcher::new(SyntaxKind::WhenClause, |_| {
            Sequence::new(vec![
                Ref::keyword("WHEN").to_matchable(),
                MetaSegment::implicit_indent().to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
                MetaSegment::dedent().to_matchable(),
                Ref::keyword("THEN").to_matchable(),
                MetaSegment::indent().to_matchable(),
                Ref::new("StatementListSegment").to_matchable(),
                MetaSegment::dedent().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // CaseStatementElseClauseSegment - the `ELSE` branch of a `CASE` statement.
    mysql.add([(
        "CaseStatementElseClauseSegment".into(),
        NodeMatcher::new(SyntaxKind::ElseClause, |_| {
            Sequence::new(vec![
                Ref::keyword("ELSE").to_matchable(),
                MetaSegment::indent().to_matchable(),
                Ref::new("StatementListSegment").to_matchable(),
                MetaSegment::dedent().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // SelectClauseModifierSegment.
    mysql.replace_grammar(
        "SelectClauseModifierSegment",
        Sequence::new(vec![
            one_of(vec![
                Ref::keyword("DISTINCT").to_matchable(),
                Ref::keyword("ALL").to_matchable(),
                Ref::keyword("DISTINCTROW").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Ref::keyword("HIGH_PRIORITY").optional().to_matchable(),
            Ref::keyword("STRAIGHT_JOIN").optional().to_matchable(),
            Ref::keyword("SQL_SMALL_RESULT").optional().to_matchable(),
            Ref::keyword("SQL_BIG_RESULT").optional().to_matchable(),
            Ref::keyword("SQL_BUFFER_RESULT").optional().to_matchable(),
            Ref::keyword("SQL_CACHE").optional().to_matchable(),
            Ref::keyword("SQL_NO_CACHE").optional().to_matchable(),
            Ref::keyword("SQL_CALC_FOUND_ROWS")
                .optional()
                .to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
    );

    // IntoClauseSegment.
    mysql.add([(
        "IntoClauseSegment".into(),
        NodeMatcher::new(SyntaxKind::IntoClause, |_| {
            Sequence::new(vec![
                Ref::keyword("INTO").to_matchable(),
                one_of(vec![
                    Delimited::new(vec![
                        one_of(vec![
                            Ref::new("SessionVariableNameSegment").to_matchable(),
                            Ref::new("NakedIdentifierSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("DUMPFILE").to_matchable(),
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("OUTFILE").to_matchable(),
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("CHARACTER").to_matchable(),
                            Ref::keyword("SET").to_matchable(),
                            Ref::new("NakedIdentifierSegment").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("FIELDS").to_matchable(),
                                Ref::keyword("COLUMNS").to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("TERMINATED").to_matchable(),
                                Ref::keyword("BY").to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("OPTIONALLY").optional().to_matchable(),
                                Ref::keyword("ENCLOSED").to_matchable(),
                                Ref::keyword("BY").to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("ESCAPED").to_matchable(),
                                Ref::keyword("BY").to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("LINES").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("STARTING").to_matchable(),
                                Ref::keyword("BY").to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("TERMINATED").to_matchable(),
                                Ref::keyword("BY").to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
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
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // ForClauseSegment.
    mysql.add([(
        "ForClauseSegment".into(),
        NodeMatcher::new(SyntaxKind::ForClause, |_| {
            one_of(vec![
                Sequence::new(vec![
                    Sequence::new(vec![
                        Ref::keyword("FOR").to_matchable(),
                        one_of(vec![
                            Ref::keyword("UPDATE").to_matchable(),
                            Ref::keyword("SHARE").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("OF").to_matchable(),
                        Delimited::new(vec![Ref::new("NakedIdentifierSegment").to_matchable()])
                            .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    one_of(vec![
                        Ref::keyword("NOWAIT").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("SKIP").to_matchable(),
                            Ref::keyword("LOCKED").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("LOCK").to_matchable(),
                    Ref::keyword("IN").to_matchable(),
                    Ref::keyword("SHARE").to_matchable(),
                    Ref::keyword("MODE").to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // IndexHintClauseSegment.
    mysql.add([(
        "IndexHintClauseSegment".into(),
        NodeMatcher::new(SyntaxKind::IndexHintClause, |_| {
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("USE").to_matchable(),
                    Ref::keyword("IGNORE").to_matchable(),
                    Ref::keyword("FORCE").to_matchable(),
                ])
                .to_matchable(),
                one_of(vec![
                    Ref::keyword("INDEX").to_matchable(),
                    Ref::keyword("KEY").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("FOR").to_matchable(),
                    one_of(vec![
                        Ref::keyword("JOIN").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("ORDER").to_matchable(),
                            Ref::keyword("BY").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("GROUP").to_matchable(),
                            Ref::keyword("BY").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Bracketed::new(vec![Ref::new("ObjectReferenceSegment").to_matchable()])
                    .to_matchable(),
                Ref::new("JoinOnConditionSegment").optional().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // CallStoredProcedureSegment.
    mysql.add([(
        "CallStoredProcedureSegment".into(),
        NodeMatcher::new(SyntaxKind::CallStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("CALL").to_matchable(),
                one_of(vec![
                    Ref::new("FunctionSegment").to_matchable(),
                    Ref::new("FunctionNameSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // DO evaluates expressions without returning their results.
    mysql.add([(
        "DoStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::DoStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("DO").to_matchable(),
                Delimited::new(vec![Ref::new("ExpressionSegment").to_matchable()]).to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // SelectPartitionClauseSegment.
    mysql.add([(
        "SelectPartitionClauseSegment".into(),
        NodeMatcher::new(SyntaxKind::PartitionClause, |_| {
            Sequence::new(vec![
                Ref::keyword("PARTITION").to_matchable(),
                Bracketed::new(vec![
                    Delimited::new(vec![Ref::new("ObjectReferenceSegment").to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // WhileStatementSegment.
    mysql.add([(
        "WhileStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::WhileStatement, |_| {
            Sequence::new(vec![
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("ColonSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("WHILE").to_matchable(),
                MetaSegment::implicit_indent().to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
                MetaSegment::dedent().to_matchable(),
                Ref::keyword("DO").to_matchable(),
                MetaSegment::indent().to_matchable(),
                Ref::new("StatementListSegment").to_matchable(),
                MetaSegment::dedent().to_matchable(),
                Ref::keyword("END").to_matchable(),
                Ref::keyword("WHILE").to_matchable(),
                Ref::new("SingleIdentifierGrammar")
                    .optional()
                    .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // PrepareSegment.
    mysql.add([(
        "PrepareSegment".into(),
        NodeMatcher::new(SyntaxKind::PrepareSegment, |_| {
            Sequence::new(vec![
                Ref::keyword("PREPARE").to_matchable(),
                Ref::new("NakedIdentifierSegment").to_matchable(),
                Ref::keyword("FROM").to_matchable(),
                one_of(vec![
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    Ref::new("SessionVariableNameSegment").to_matchable(),
                    Ref::new("LocalVariableNameSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // GetDiagnosticsSegment.
    mysql.add([(
        "GetDiagnosticsSegment".into(),
        NodeMatcher::new(SyntaxKind::GetDiagnosticsSegment, |_| {
            Sequence::new(vec![
                Ref::keyword("GET").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("CURRENT").to_matchable(),
                    Ref::keyword("STACKED").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("DIAGNOSTICS").to_matchable(),
                Delimited::new(vec![
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::new("SessionVariableNameSegment").to_matchable(),
                            Ref::new("LocalVariableNameSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("EqualsSegment").to_matchable(),
                        one_of(vec![
                            Ref::keyword("NUMBER").to_matchable(),
                            Ref::keyword("ROW_COUNT").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("CONDITION").to_matchable(),
                one_of(vec![
                    Ref::new("SessionVariableNameSegment").to_matchable(),
                    Ref::new("LocalVariableNameSegment").to_matchable(),
                    Ref::new("NumericLiteralSegment").to_matchable(),
                ])
                .to_matchable(),
                Delimited::new(vec![
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::new("SessionVariableNameSegment").to_matchable(),
                            Ref::new("LocalVariableNameSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("EqualsSegment").to_matchable(),
                        one_of(vec![
                            Ref::keyword("CLASS_ORIGIN").to_matchable(),
                            Ref::keyword("SUBCLASS_ORIGIN").to_matchable(),
                            Ref::keyword("RETURNED_SQLSTATE").to_matchable(),
                            Ref::keyword("MESSAGE_TEXT").to_matchable(),
                            Ref::keyword("MYSQL_ERRNO").to_matchable(),
                            Ref::keyword("CONSTRAINT_CATALOG").to_matchable(),
                            Ref::keyword("CONSTRAINT_SCHEMA").to_matchable(),
                            Ref::keyword("CONSTRAINT_NAME").to_matchable(),
                            Ref::keyword("CATALOG_NAME").to_matchable(),
                            Ref::keyword("SCHEMA_NAME").to_matchable(),
                            Ref::keyword("TABLE_NAME").to_matchable(),
                            Ref::keyword("COLUMN_NAME").to_matchable(),
                            Ref::keyword("CURSOR_NAME").to_matchable(),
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

    // LoopStatementSegment.
    mysql.add([(
        "LoopStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::LoopStatement, |_| {
            Sequence::new(vec![
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("ColonSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("LOOP").to_matchable(),
                MetaSegment::indent().to_matchable(),
                Ref::new("StatementListSegment").to_matchable(),
                MetaSegment::dedent().to_matchable(),
                Ref::keyword("END").to_matchable(),
                Ref::keyword("LOOP").to_matchable(),
                Ref::new("SingleIdentifierGrammar")
                    .optional()
                    .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // CursorOpenCloseSegment.
    mysql.add([(
        "CursorOpenCloseSegment".into(),
        NodeMatcher::new(SyntaxKind::CursorOpenCloseSegment, |_| {
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("CLOSE").to_matchable(),
                    Ref::keyword("OPEN").to_matchable(),
                ])
                .to_matchable(),
                one_of(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("QuotedIdentifierSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // IterateStatementSegment.
    mysql.add([(
        "IterateStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::IterateStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("ITERATE").to_matchable(),
                Ref::new("SingleIdentifierGrammar").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // LeaveStatementSegment.
    //
    // https://dev.mysql.com/doc/refman/8.0/en/leave.html
    mysql.add([(
        "LeaveStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::LeaveStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("LEAVE").to_matchable(),
                Ref::new("SingleIdentifierGrammar").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // ExecuteSegment.
    mysql.add([(
        "ExecuteSegment".into(),
        NodeMatcher::new(SyntaxKind::ExecuteSegment, |_| {
            Sequence::new(vec![
                Ref::keyword("EXECUTE").to_matchable(),
                Ref::new("NakedIdentifierSegment").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("USING").to_matchable(),
                    Delimited::new(vec![Ref::new("SessionVariableNameSegment").to_matchable()])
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

    // RepeatStatementSegment.
    mysql.add([(
        "RepeatStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::RepeatStatement, |_| {
            Sequence::new(vec![
                Sequence::new(vec![
                    Ref::new("SingleIdentifierGrammar").to_matchable(),
                    Ref::new("ColonSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("REPEAT").to_matchable(),
                MetaSegment::indent().to_matchable(),
                Ref::new("StatementListSegment").to_matchable(),
                MetaSegment::dedent().to_matchable(),
                Ref::keyword("UNTIL").to_matchable(),
                MetaSegment::implicit_indent().to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
                MetaSegment::dedent().to_matchable(),
                Ref::keyword("END").to_matchable(),
                Ref::keyword("REPEAT").to_matchable(),
                Ref::new("SingleIdentifierGrammar")
                    .optional()
                    .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // DeallocateSegment.
    mysql.add([(
        "DeallocateSegment".into(),
        NodeMatcher::new(SyntaxKind::DeallocateSegment, |_| {
            Sequence::new(vec![
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("DEALLOCATE").to_matchable(),
                        Ref::keyword("DROP").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("PREPARE").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("NakedIdentifierSegment").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // ResignalSegment (handles both SIGNAL and RESIGNAL).
    mysql.add([(
        "ResignalSegment".into(),
        NodeMatcher::new(SyntaxKind::ResignalSegment, |_| {
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("SIGNAL").to_matchable(),
                    Ref::keyword("RESIGNAL").to_matchable(),
                ])
                .to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("SQLSTATE").to_matchable(),
                        Ref::keyword("VALUE").optional().to_matchable(),
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("NakedIdentifierSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                // The SET clause takes an implicit indent: on its own line it is
                // indented under SIGNAL.
                MetaSegment::implicit_indent().to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SET").to_matchable(),
                    Delimited::new(vec![
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("CLASS_ORIGIN").to_matchable(),
                                Ref::keyword("SUBCLASS_ORIGIN").to_matchable(),
                                Ref::keyword("RETURNED_SQLSTATE").to_matchable(),
                                Ref::keyword("MESSAGE_TEXT").to_matchable(),
                                Ref::keyword("MYSQL_ERRNO").to_matchable(),
                                Ref::keyword("CONSTRAINT_CATALOG").to_matchable(),
                                Ref::keyword("CONSTRAINT_SCHEMA").to_matchable(),
                                Ref::keyword("CONSTRAINT_NAME").to_matchable(),
                                Ref::keyword("CATALOG_NAME").to_matchable(),
                                Ref::keyword("SCHEMA_NAME").to_matchable(),
                                Ref::keyword("TABLE_NAME").to_matchable(),
                                Ref::keyword("COLUMN_NAME").to_matchable(),
                                Ref::keyword("CURSOR_NAME").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("EqualsSegment").to_matchable(),
                            one_of(vec![
                                Ref::new("SessionVariableNameSegment").to_matchable(),
                                Ref::new("LocalVariableNameSegment").to_matchable(),
                                Ref::new("QuotedLiteralSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                MetaSegment::dedent().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // CursorFetchSegment.
    mysql.add([(
        "CursorFetchSegment".into(),
        NodeMatcher::new(SyntaxKind::CursorFetchSegment, |_| {
            Sequence::new(vec![
                Ref::keyword("FETCH").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("NEXT").optional().to_matchable(),
                    Ref::keyword("FROM").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::new("NakedIdentifierSegment").to_matchable(),
                Ref::keyword("INTO").to_matchable(),
                Delimited::new(vec![
                    Ref::new("SessionVariableNameSegment").to_matchable(),
                    Ref::new("LocalVariableNameSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // DropIndexStatementSegment.
    mysql.replace_grammar(
        "DropIndexStatementSegment",
        Sequence::new(vec![
            Ref::keyword("DROP").to_matchable(),
            Ref::keyword("INDEX").to_matchable(),
            Ref::new("IndexReferenceSegment").to_matchable(),
            Ref::keyword("ON").to_matchable(),
            Ref::new("TableReferenceSegment").to_matchable(),
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("ALGORITHM").to_matchable(),
                    Ref::new("EqualsSegment").optional().to_matchable(),
                    one_of(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
                        Ref::keyword("INPLACE").to_matchable(),
                        Ref::keyword("COPY").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("LOCK").to_matchable(),
                    Ref::new("EqualsSegment").optional().to_matchable(),
                    one_of(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
                        Ref::keyword("NONE").to_matchable(),
                        Ref::keyword("SHARED").to_matchable(),
                        Ref::keyword("EXCLUSIVE").to_matchable(),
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

    // DropProcedureStatementSegment.
    mysql.add([(
        "DropProcedureStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::DropProcedureStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("DROP").to_matchable(),
                one_of(vec![
                    Ref::keyword("PROCEDURE").to_matchable(),
                    Ref::keyword("FUNCTION").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("IfExistsGrammar").optional().to_matchable(),
                Ref::new("ObjectReferenceSegment").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    mysql.add([(
        "TableOptionsSegment".into(),
        NodeMatcher::new(SyntaxKind::TableOptions, |_| mysql_table_options_grammar())
            .to_matchable()
            .into(),
    )]);

    // MySQL online DDL options within ALTER TABLE statements.
    mysql.add([(
        "AlterTableOnlineDDLOptionSegment".into(),
        NodeMatcher::new(SyntaxKind::AlterTableOnlineDDLOption, |_| {
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("ALGORITHM").to_matchable(),
                    Ref::new("EqualsSegment").optional().to_matchable(),
                    one_of(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
                        Ref::keyword("INPLACE").to_matchable(),
                        Ref::keyword("COPY").to_matchable(),
                        Ref::keyword("INSTANT").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("LOCK").to_matchable(),
                    Ref::new("EqualsSegment").optional().to_matchable(),
                    one_of(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
                        Ref::keyword("NONE").to_matchable(),
                        Ref::keyword("SHARED").to_matchable(),
                        Ref::keyword("EXCLUSIVE").to_matchable(),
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

    // Dialect-specific ALTER TABLE actions are disabled for MySQL. MariaDB
    // replaces this grammar to support ADD/DROP SYSTEM VERSIONING.
    mysql.add([(
        "AddDropSystemVersioningGrammar".into(),
        Nothing::new().to_matchable().into(),
    )]);
    mysql.add([(
        "TriggerOrReplaceGrammar".into(),
        Nothing::new().to_matchable().into(),
    )]);

    // Dialect extension points for ALTER TABLE. MySQL keeps these forms as-is;
    // MariaDB replaces them with its conditional and index variants.
    mysql.add([
        (
            "AlterTableConstraintSegment".into(),
            Ref::new("TableConstraintSegment").to_matchable().into(),
        ),
        (
            "AlterTableIfExistsGrammar".into(),
            Nothing::new().to_matchable().into(),
        ),
        (
            "AlterTableIndexKeywordGrammar".into(),
            Ref::keyword("INDEX").to_matchable().into(),
        ),
        (
            "AlterTableIndexStateGrammar".into(),
            one_of(vec![
                Ref::keyword("VISIBLE").to_matchable(),
                Ref::keyword("INVISIBLE").to_matchable(),
            ])
            .to_matchable()
            .into(),
        ),
    ]);

    mysql.add([(
        "AlterTablePartitionActionGrammar".into(),
        alter_table_partition_action_grammar(false).into(),
    )]);

    // AlterTableStatementSegment.
    mysql.replace_grammar(
        "AlterTableStatementSegment",
        Sequence::new(vec![
            Ref::keyword("ALTER").to_matchable(),
            Ref::keyword("TABLE").to_matchable(),
            Ref::new("TableReferenceSegment").to_matchable(),
            MetaSegment::indent().to_matchable(),
            Delimited::new(vec![
                one_of(vec![
                    // Table options
                    Ref::new("TableOptionsSegment").to_matchable(),
                    // Online DDL options
                    Ref::new("AlterTableOnlineDDLOptionSegment").to_matchable(),
                    Ref::new("AddDropSystemVersioningGrammar").to_matchable(),
                    // ADD column
                    Sequence::new(vec![
                        Ref::keyword("ADD").to_matchable(),
                        Ref::keyword("COLUMN").optional().to_matchable(),
                        Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                        Ref::new("ColumnDefinitionSegment").to_matchable(),
                        one_of(vec![
                            Ref::keyword("FIRST").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("AFTER").to_matchable(),
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    // ALTER column
                    Sequence::new(vec![
                        Ref::keyword("ALTER").to_matchable(),
                        Ref::keyword("COLUMN").optional().to_matchable(),
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                        any_set_of(vec![
                            one_of(vec![
                                Sequence::new(vec![
                                    Ref::keyword("SET").to_matchable(),
                                    Ref::keyword("DEFAULT").to_matchable(),
                                    one_of(vec![
                                        Ref::new("LiteralGrammar").to_matchable(),
                                        Ref::new("ExpressionSegment").to_matchable(),
                                    ])
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("DROP").to_matchable(),
                                    Ref::keyword("DEFAULT").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("SET").to_matchable(),
                                one_of(vec![
                                    Ref::keyword("INVISIBLE").to_matchable(),
                                    Ref::keyword("VISIBLE").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .config(|this| this.min_times(1))
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    // MODIFY column
                    Sequence::new(vec![
                        Ref::keyword("MODIFY").to_matchable(),
                        Ref::keyword("COLUMN").optional().to_matchable(),
                        Ref::new("AlterTableIfExistsGrammar")
                            .optional()
                            .to_matchable(),
                        Ref::new("ColumnDefinitionSegment").to_matchable(),
                        one_of(vec![
                            Ref::keyword("FIRST").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("AFTER").to_matchable(),
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("BracketedColumnReferenceListGrammar").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    // ADD constraint
                    Sequence::new(vec![
                        Ref::keyword("ADD").to_matchable(),
                        Ref::new("AlterTableConstraintSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    // CHANGE column
                    Sequence::new(vec![
                        Ref::keyword("CHANGE").to_matchable(),
                        Ref::keyword("COLUMN").optional().to_matchable(),
                        Ref::new("AlterTableIfExistsGrammar")
                            .optional()
                            .to_matchable(),
                        Ref::new("ColumnReferenceSegment").to_matchable(),
                        Ref::new("ColumnDefinitionSegment").to_matchable(),
                        one_of(vec![
                            Ref::keyword("FIRST").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("AFTER").to_matchable(),
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    // DROP
                    Sequence::new(vec![
                        Ref::keyword("DROP").to_matchable(),
                        one_of(vec![
                            Sequence::new(vec![
                                Ref::keyword("COLUMN").optional().to_matchable(),
                                Ref::new("AlterTableIfExistsGrammar")
                                    .optional()
                                    .to_matchable(),
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                one_of(vec![
                                    Ref::keyword("INDEX").to_matchable(),
                                    Ref::keyword("KEY").to_matchable(),
                                ])
                                .config(|this| this.optional())
                                .to_matchable(),
                                Ref::new("AlterTableIfExistsGrammar")
                                    .optional()
                                    .to_matchable(),
                                Ref::new("IndexReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("PrimaryKeyGrammar").to_matchable(),
                            Sequence::new(vec![
                                Ref::new("ForeignKeyGrammar").to_matchable(),
                                Ref::new("AlterTableIfExistsGrammar")
                                    .optional()
                                    .to_matchable(),
                                Ref::new("ObjectReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                one_of(vec![
                                    Ref::keyword("CHECK").to_matchable(),
                                    Ref::keyword("CONSTRAINT").to_matchable(),
                                ])
                                .to_matchable(),
                                Ref::new("AlterTableIfExistsGrammar")
                                    .optional()
                                    .to_matchable(),
                                Ref::new("ObjectReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    // ALTER CHECK/CONSTRAINT
                    Sequence::new(vec![
                        Ref::keyword("ALTER").to_matchable(),
                        one_of(vec![
                            Ref::keyword("CHECK").to_matchable(),
                            Ref::keyword("CONSTRAINT").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("ObjectReferenceSegment").to_matchable(),
                        one_of(vec![
                            Ref::keyword("ENFORCED").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("NOT").to_matchable(),
                                Ref::keyword("ENFORCED").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    // ALTER INDEX
                    Sequence::new(vec![
                        Ref::keyword("ALTER").to_matchable(),
                        Ref::new("AlterTableIndexKeywordGrammar").to_matchable(),
                        Ref::new("AlterTableIfExistsGrammar")
                            .optional()
                            .to_matchable(),
                        Ref::new("IndexReferenceSegment").to_matchable(),
                        Ref::new("AlterTableIndexStateGrammar").to_matchable(),
                    ])
                    .to_matchable(),
                    // RENAME
                    Sequence::new(vec![
                        Ref::keyword("RENAME").to_matchable(),
                        one_of(vec![
                            Sequence::new(vec![
                                one_of(vec![
                                    Ref::keyword("AS").to_matchable(),
                                    Ref::keyword("TO").to_matchable(),
                                ])
                                .config(|this| this.optional())
                                .to_matchable(),
                                Ref::new("TableReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            // Rename index
                            Sequence::new(vec![
                                one_of(vec![
                                    Ref::keyword("INDEX").to_matchable(),
                                    Ref::keyword("KEY").to_matchable(),
                                ])
                                .to_matchable(),
                                Ref::new("IndexReferenceSegment").to_matchable(),
                                Ref::keyword("TO").to_matchable(),
                                Ref::new("IndexReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                            // Rename column
                            Sequence::new(vec![
                                Ref::keyword("COLUMN").to_matchable(),
                                Ref::new("AlterTableIfExistsGrammar")
                                    .optional()
                                    .to_matchable(),
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                                Ref::keyword("TO").to_matchable(),
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    // ENABLE/DISABLE KEYS
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("DISABLE").to_matchable(),
                            Ref::keyword("ENABLE").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::keyword("KEYS").to_matchable(),
                    ])
                    .to_matchable(),
                    // CONVERT TO CHARACTER SET charset_name [COLLATE collation_name]
                    Sequence::new(vec![
                        Ref::keyword("CONVERT").to_matchable(),
                        Ref::keyword("TO").to_matchable(),
                        AnyNumberOf::new(vec![Ref::new("AlterOptionSegment").to_matchable()])
                            .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Ref::new("AlterTablePartitionActionGrammar")
                .optional()
                .to_matchable(),
            MetaSegment::dedent().to_matchable(),
        ])
        .to_matchable(),
    );

    // WithCheckOptionSegment.
    mysql.add([(
        "WithCheckOptionSegment".into(),
        NodeMatcher::new(SyntaxKind::WithCheckOption, |_| {
            Sequence::new(vec![
                Ref::keyword("WITH").to_matchable(),
                one_of(vec![
                    Ref::keyword("CASCADED").to_matchable(),
                    Ref::keyword("LOCAL").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("CHECK").to_matchable(),
                Ref::keyword("OPTION").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // AlterViewStatementSegment.
    mysql.add([(
        "AlterViewStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::AlterViewStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("ALTER").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ALGORITHM").to_matchable(),
                    Ref::new("EqualsSegment").to_matchable(),
                    one_of(vec![
                        Ref::keyword("UNDEFINED").to_matchable(),
                        Ref::keyword("MERGE").to_matchable(),
                        Ref::keyword("TEMPTABLE").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::new("DefinerSegment").optional().to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SQL").to_matchable(),
                    Ref::keyword("SECURITY").to_matchable(),
                    one_of(vec![
                        Ref::keyword("DEFINER").to_matchable(),
                        Ref::keyword("INVOKER").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("VIEW").to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
                Ref::new("BracketedColumnReferenceListGrammar")
                    .optional()
                    .to_matchable(),
                Ref::keyword("AS").to_matchable(),
                optionally_bracketed(vec![Ref::new("SelectableGrammar").to_matchable()])
                    .to_matchable(),
                Ref::new("WithCheckOptionSegment").optional().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // CreateViewStatementSegment.
    mysql.replace_grammar("CreateViewStatementSegment", create_view_grammar(false));

    // RenameTableStatementSegment.
    mysql.add([(
        "RenameTableStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::RenameTableStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("RENAME").to_matchable(),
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
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // ResetMasterStatementSegment.
    mysql.add([(
        "ResetMasterStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::ResetMasterStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("RESET").to_matchable(),
                Ref::keyword("MASTER").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("TO").to_matchable(),
                    Ref::new("NumericLiteralSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // PurgeBinaryLogsStatementSegment.
    mysql.add([(
        "PurgeBinaryLogsStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::PurgeBinaryLogsStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("PURGE").to_matchable(),
                one_of(vec![
                    Ref::keyword("BINARY").to_matchable(),
                    Ref::keyword("MASTER").to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("LOGS").to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("TO").to_matchable(),
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("BEFORE").to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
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

    // HelpStatementSegment.
    mysql.add([(
        "HelpStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::HelpStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("HELP").to_matchable(),
                Ref::new("QuotedLiteralSegment").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // CheckTableStatementSegment.
    mysql.add([(
        "CheckTableStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::CheckTableStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("CHECK").to_matchable(),
                Ref::keyword("TABLE").to_matchable(),
                Delimited::new(vec![Ref::new("TableReferenceSegment").to_matchable()])
                    .to_matchable(),
                AnyNumberOf::new(vec![
                    Sequence::new(vec![
                        Ref::keyword("FOR").to_matchable(),
                        Ref::keyword("UPGRADE").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::keyword("QUICK").to_matchable(),
                    Ref::keyword("FAST").to_matchable(),
                    Ref::keyword("MEDIUM").to_matchable(),
                    Ref::keyword("EXTENDED").to_matchable(),
                    Ref::keyword("CHANGED").to_matchable(),
                ])
                .config(|this| this.min_times = 1)
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // ChecksumTableStatementSegment.
    mysql.add([(
        "ChecksumTableStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::ChecksumTableStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("CHECKSUM").to_matchable(),
                Ref::keyword("TABLE").to_matchable(),
                Delimited::new(vec![Ref::new("TableReferenceSegment").to_matchable()])
                    .to_matchable(),
                one_of(vec![
                    Ref::keyword("QUICK").to_matchable(),
                    Ref::keyword("EXTENDED").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // AnalyzeTableStatementSegment.
    mysql.add([(
        "AnalyzeTableStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::AnalyzeTableStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("ANALYZE").to_matchable(),
                one_of(vec![
                    Ref::keyword("NO_WRITE_TO_BINLOG").to_matchable(),
                    Ref::keyword("LOCAL").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("TABLE").to_matchable(),
                one_of(vec![
                    Delimited::new(vec![Ref::new("TableReferenceSegment").to_matchable()])
                        .to_matchable(),
                    Sequence::new(vec![
                        Ref::new("TableReferenceSegment").to_matchable(),
                        Ref::keyword("UPDATE").to_matchable(),
                        Ref::keyword("HISTOGRAM").to_matchable(),
                        Ref::keyword("ON").to_matchable(),
                        Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()])
                            .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("WITH").to_matchable(),
                            Ref::new("NumericLiteralSegment").to_matchable(),
                            Ref::keyword("BUCKETS").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::new("TableReferenceSegment").to_matchable(),
                        Ref::keyword("DROP").to_matchable(),
                        Ref::keyword("HISTOGRAM").to_matchable(),
                        Ref::keyword("ON").to_matchable(),
                        Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()])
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
    )]);

    // RepairTableStatementSegment.
    mysql.add([(
        "RepairTableStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::RepairTableStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("REPAIR").to_matchable(),
                one_of(vec![
                    Ref::keyword("NO_WRITE_TO_BINLOG").to_matchable(),
                    Ref::keyword("LOCAL").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("TABLE").to_matchable(),
                Delimited::new(vec![Ref::new("TableReferenceSegment").to_matchable()])
                    .to_matchable(),
                AnyNumberOf::new(vec![
                    Ref::keyword("QUICK").to_matchable(),
                    Ref::keyword("EXTENDED").to_matchable(),
                    Ref::keyword("USE_FRM").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // OptimizeTableStatementSegment.
    mysql.add([(
        "OptimizeTableStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::OptimizeTableStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("OPTIMIZE").to_matchable(),
                one_of(vec![
                    Ref::keyword("NO_WRITE_TO_BINLOG").to_matchable(),
                    Ref::keyword("LOCAL").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("TABLE").to_matchable(),
                Delimited::new(vec![Ref::new("TableReferenceSegment").to_matchable()])
                    .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // UpdateStatementSegment.
    mysql.replace_grammar("UpdateStatementSegment", update_statement_grammar(false));

    // FlushStatementSegment.
    mysql.add([(
        "FlushStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::FlushStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("FLUSH").to_matchable(),
                one_of(vec![
                    Ref::keyword("NO_WRITE_TO_BINLOG").to_matchable(),
                    Ref::keyword("LOCAL").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                one_of(vec![
                    Delimited::new(vec![
                        Sequence::new(vec![
                            Ref::keyword("BINARY").to_matchable(),
                            Ref::keyword("LOGS").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("ENGINE").to_matchable(),
                            Ref::keyword("LOGS").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("ERROR").to_matchable(),
                            Ref::keyword("LOGS").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("GENERAL").to_matchable(),
                            Ref::keyword("LOGS").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::keyword("HOSTS").to_matchable(),
                        Ref::keyword("LOGS").to_matchable(),
                        Ref::keyword("PRIVILEGES").to_matchable(),
                        Ref::keyword("OPTIMIZER_COSTS").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("RELAY").to_matchable(),
                            Ref::keyword("LOGS").to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("FOR").to_matchable(),
                                Ref::keyword("CHANNEL").to_matchable(),
                                Ref::new("ObjectReferenceSegment").to_matchable(),
                            ])
                            .config(|this| this.optional())
                            .to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("SLOW").to_matchable(),
                            Ref::keyword("LOGS").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::keyword("STATUS").to_matchable(),
                        Ref::keyword("USER_RESOURCES").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("TABLES").to_matchable(),
                        Delimited::new(vec![Ref::new("TableReferenceSegment").to_matchable()])
                            .config(|this| {
                                this.optional();
                                this.base.terminators = vec![Ref::keyword("WITH").to_matchable()];
                            })
                            .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("WITH").to_matchable(),
                            Ref::keyword("READ").to_matchable(),
                            Ref::keyword("LOCK").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("TABLES").to_matchable(),
                        Delimited::new(vec![Ref::new("TableReferenceSegment").to_matchable()])
                            .config(|this| {
                                this.base.terminators = vec![Ref::keyword("FOR").to_matchable()];
                            })
                            .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("FOR").to_matchable(),
                            Ref::keyword("EXPORT").to_matchable(),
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
    )]);

    mysql.add([(
        "KillStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::KillStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("KILL").to_matchable(),
                one_of(vec![
                    Ref::keyword("CONNECTION").to_matchable(),
                    Ref::keyword("QUERY").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // LoadDataSegment.
    mysql.add([(
        "LoadDataSegment".into(),
        NodeMatcher::new(SyntaxKind::LoadDataStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("LOAD").to_matchable(),
                Ref::keyword("DATA").to_matchable(),
                one_of(vec![
                    Ref::keyword("LOW_PRIORITY").to_matchable(),
                    Ref::keyword("CONCURRENT").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("LOCAL").optional().to_matchable(),
                Ref::keyword("INFILE").to_matchable(),
                Ref::new("QuotedLiteralSegment").to_matchable(),
                one_of(vec![
                    Ref::keyword("REPLACE").to_matchable(),
                    Ref::keyword("IGNORE").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("INTO").to_matchable(),
                Ref::keyword("TABLE").to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
                Ref::new("SelectPartitionClauseSegment")
                    .optional()
                    .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("CHARACTER").to_matchable(),
                    Ref::keyword("SET").to_matchable(),
                    Ref::new("NakedIdentifierSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("FIELDS").to_matchable(),
                        Ref::keyword("COLUMNS").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("TERMINATED").to_matchable(),
                        Ref::keyword("BY").to_matchable(),
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("OPTIONALLY").optional().to_matchable(),
                        Ref::keyword("ENCLOSED").to_matchable(),
                        Ref::keyword("BY").to_matchable(),
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("ESCAPED").to_matchable(),
                        Ref::keyword("BY").to_matchable(),
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("LINES").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("STARTING").to_matchable(),
                        Ref::keyword("BY").to_matchable(),
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("TERMINATED").to_matchable(),
                        Ref::keyword("BY").to_matchable(),
                        Ref::new("QuotedLiteralSegment").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("IGNORE").to_matchable(),
                    Ref::new("NumericLiteralSegment").to_matchable(),
                    one_of(vec![
                        Ref::keyword("LINES").to_matchable(),
                        Ref::keyword("ROWS").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Sequence::new(vec![
                    // Each target is a column or a user variable
                    // (`col_name_or_user_var`).
                    Bracketed::new(vec![
                        Delimited::new(vec![
                            one_of(vec![
                                Ref::new("ColumnReferenceSegment").to_matchable(),
                                Ref::new("SessionVariableNameSegment").to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SET").to_matchable(),
                    Ref::new("Expression_B_Grammar").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // ReplaceSegment.
    mysql.add([(
        "ReplaceSegment".into(),
        NodeMatcher::new(SyntaxKind::ReplaceStatement, |_| {
            replace_statement_grammar(true, false)
        })
        .to_matchable()
        .into(),
    )]);

    // CreateTriggerStatementSegment.
    mysql.replace_grammar(
        "CreateTriggerStatementSegment",
        Sequence::new(vec![
            Ref::keyword("CREATE").to_matchable(),
            Ref::new("TriggerOrReplaceGrammar")
                .optional()
                .to_matchable(),
            Ref::new("DefinerSegment").optional().to_matchable(),
            Ref::keyword("TRIGGER").to_matchable(),
            Ref::new("IfNotExistsGrammar").optional().to_matchable(),
            Ref::new("TriggerReferenceSegment").to_matchable(),
            one_of(vec![
                Ref::keyword("BEFORE").to_matchable(),
                Ref::keyword("AFTER").to_matchable(),
            ])
            .to_matchable(),
            one_of(vec![
                Ref::keyword("INSERT").to_matchable(),
                Ref::keyword("UPDATE").to_matchable(),
                Ref::keyword("DELETE").to_matchable(),
            ])
            .to_matchable(),
            Ref::keyword("ON").to_matchable(),
            Ref::new("TableReferenceSegment").to_matchable(),
            Sequence::new(vec![
                Ref::keyword("FOR").to_matchable(),
                Ref::keyword("EACH").to_matchable(),
                Ref::keyword("ROW").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("FOLLOWS").to_matchable(),
                    Ref::keyword("PRECEDES").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("SingleIdentifierGrammar").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
            Ref::new("ProceduralBodyGrammar").to_matchable(),
        ])
        .to_matchable(),
    );

    // DropTriggerStatementSegment.
    mysql.replace_grammar(
        "DropTriggerStatementSegment",
        Sequence::new(vec![
            Ref::keyword("DROP").to_matchable(),
            Ref::keyword("TRIGGER").to_matchable(),
            Ref::new("IfExistsGrammar").optional().to_matchable(),
            Ref::new("TriggerReferenceSegment").to_matchable(),
        ])
        .to_matchable(),
    );

    // CreateDatabaseStatementSegment.
    mysql.replace_grammar(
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
            AnyNumberOf::new(vec![Ref::new("CreateOptionSegment").to_matchable()]).to_matchable(),
        ])
        .to_matchable(),
    );

    // CreateOptionSegment.
    mysql.add([(
        "CreateOptionSegment".into(),
        NodeMatcher::new(SyntaxKind::CreateOptionSegment, |_| {
            Sequence::new(vec![
                Ref::keyword("DEFAULT").optional().to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("CHARACTER").to_matchable(),
                        Ref::keyword("SET").to_matchable(),
                        Ref::new("EqualsSegment").optional().to_matchable(),
                        one_of(vec![
                            Ref::new("CharacterSetSegment").to_matchable(),
                            Ref::keyword("BINARY").to_matchable(),
                            Ref::new("NakedIdentifierSegment").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("COLLATE").to_matchable(),
                        Ref::new("EqualsSegment").optional().to_matchable(),
                        Ref::new("CollationReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("ENCRYPTION").to_matchable(),
                        Ref::new("EqualsSegment").optional().to_matchable(),
                        Ref::new("QuotedLiteralSegment").to_matchable(),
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

    // AlterDatabaseStatementSegment.
    mysql.add([(
        "AlterDatabaseStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::AlterDatabaseStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("ALTER").to_matchable(),
                one_of(vec![
                    Ref::keyword("DATABASE").to_matchable(),
                    Ref::keyword("SCHEMA").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("DatabaseReferenceSegment")
                    .optional()
                    .to_matchable(),
                AnyNumberOf::new(vec![Ref::new("AlterOptionSegment").to_matchable()])
                    .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // AlterOptionSegment.
    mysql.add([(
        "AlterOptionSegment".into(),
        NodeMatcher::new(SyntaxKind::AlterOptionSegment, |_| {
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("DEFAULT").optional().to_matchable(),
                    Ref::keyword("CHARACTER").to_matchable(),
                    Ref::keyword("SET").to_matchable(),
                    Ref::new("EqualsSegment").optional().to_matchable(),
                    one_of(vec![
                        Ref::new("CharacterSetSegment").to_matchable(),
                        Ref::keyword("BINARY").to_matchable(),
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                        Ref::new("SingleQuotedIdentifierSegment").to_matchable(),
                        Ref::new("DoubleQuotedIdentifierSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("DEFAULT").optional().to_matchable(),
                    Ref::keyword("COLLATE").to_matchable(),
                    Ref::new("EqualsSegment").optional().to_matchable(),
                    Ref::new("CollationReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("DEFAULT").optional().to_matchable(),
                    Ref::keyword("ENCRYPTION").to_matchable(),
                    Ref::new("EqualsSegment").optional().to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("READ").to_matchable(),
                    Ref::keyword("ONLY").to_matchable(),
                    Ref::new("EqualsSegment").optional().to_matchable(),
                    one_of(vec![
                        Ref::keyword("DEFAULT").to_matchable(),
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
    )]);

    // GrantStatementSegment - MySQL GRANT with additional features.
    mysql.replace_grammar(
        "AccessStatementSegment",
        one_of(vec![
            // GRANT
            Sequence::new(vec![
                Ref::keyword("GRANT").to_matchable(),
                Delimited::new(vec![
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("ALL").to_matchable(),
                            Ref::keyword("PRIVILEGES").optional().to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("SELECT").to_matchable(),
                                Ref::keyword("INSERT").to_matchable(),
                                Ref::keyword("UPDATE").to_matchable(),
                                Ref::keyword("DELETE").to_matchable(),
                                Ref::keyword("CREATE").to_matchable(),
                                Ref::keyword("DROP").to_matchable(),
                                Ref::keyword("ALTER").to_matchable(),
                                Ref::keyword("INDEX").to_matchable(),
                                Ref::keyword("EXECUTE").to_matchable(),
                                Ref::keyword("REFERENCES").to_matchable(),
                                Ref::keyword("RELOAD").to_matchable(),
                                Ref::keyword("PROCESS").to_matchable(),
                                Ref::keyword("SUPER").to_matchable(),
                                Ref::keyword("USAGE").to_matchable(),
                                Ref::keyword("TRIGGER").to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("CREATE").to_matchable(),
                                    Ref::keyword("VIEW").to_matchable(),
                                ])
                                .to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("SHOW").to_matchable(),
                                    Ref::keyword("VIEW").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                            Bracketed::new(vec![
                                Delimited::new(vec![
                                    Ref::new("ColumnReferenceSegment").to_matchable(),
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
                Ref::keyword("ON").to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("TABLE").to_matchable(),
                            Ref::keyword("FUNCTION").to_matchable(),
                            Ref::keyword("PROCEDURE").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Ref::new("ObjectReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("TO").to_matchable(),
                Delimited::new(vec![Ref::new("RoleReferenceSegment").to_matchable()])
                    .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("WITH").to_matchable(),
                    Ref::keyword("GRANT").to_matchable(),
                    Ref::keyword("OPTION").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable(),
            // REVOKE
            Sequence::new(vec![
                Ref::keyword("REVOKE").to_matchable(),
                Delimited::new(vec![
                    one_of(vec![
                        Sequence::new(vec![
                            Ref::keyword("ALL").to_matchable(),
                            Ref::keyword("PRIVILEGES").optional().to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::keyword("SELECT").to_matchable(),
                        Ref::keyword("INSERT").to_matchable(),
                        Ref::keyword("UPDATE").to_matchable(),
                        Ref::keyword("DELETE").to_matchable(),
                        Ref::keyword("USAGE").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("ON").to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("TABLE").to_matchable(),
                            Ref::keyword("FUNCTION").to_matchable(),
                            Ref::keyword("PROCEDURE").to_matchable(),
                        ])
                        .config(|this| this.optional())
                        .to_matchable(),
                        Ref::new("ObjectReferenceSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("FROM").to_matchable(),
                Delimited::new(vec![Ref::new("RoleReferenceSegment").to_matchable()])
                    .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );

    mysql.replace_grammar(
        "AccessPermissionSegment",
        NodeMatcher::new(SyntaxKind::AccessPermission, |_| {
            one_of(vec![
                Sequence::new(vec![
                    Ref::keyword("ALL").to_matchable(),
                    Ref::keyword("PRIVILEGES").optional().to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("SELECT").to_matchable(),
                        Ref::keyword("INSERT").to_matchable(),
                        Ref::keyword("UPDATE").to_matchable(),
                        Ref::keyword("DELETE").to_matchable(),
                        Ref::keyword("CREATE").to_matchable(),
                        Ref::keyword("DROP").to_matchable(),
                        Ref::keyword("ALTER").to_matchable(),
                        Ref::keyword("INDEX").to_matchable(),
                        Ref::keyword("EXECUTE").to_matchable(),
                        Ref::keyword("REFERENCES").to_matchable(),
                        Ref::keyword("RELOAD").to_matchable(),
                        Ref::keyword("PROCESS").to_matchable(),
                        Ref::keyword("SUPER").to_matchable(),
                        Ref::keyword("USAGE").to_matchable(),
                        Ref::keyword("TRIGGER").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("CREATE").to_matchable(),
                            Ref::keyword("VIEW").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("SHOW").to_matchable(),
                            Ref::keyword("VIEW").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Bracketed::new(vec![
                        Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()])
                            .to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable(),
    );
    mysql.replace_grammar(
        "AccessObjectSegment",
        NodeMatcher::new(SyntaxKind::AccessObject, |_| {
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("TABLE").to_matchable(),
                    Ref::keyword("FUNCTION").to_matchable(),
                    Ref::keyword("PROCEDURE").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        Ref::new("StarSegment").to_matchable(),
                        Ref::new("ObjectReferenceDelimiterGrammar").to_matchable(),
                        Ref::new("StarSegment").to_matchable(),
                    ])
                    .allow_gaps(false)
                    .to_matchable(),
                    Ref::new("WildcardIdentifierSegment").to_matchable(),
                    Ref::new("ObjectReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable(),
    );
    mysql.replace_grammar(
        "AccessTargetSegment",
        NodeMatcher::new(SyntaxKind::AccessTarget, |_| {
            Delimited::new(vec![Ref::new("RoleReferenceSegment").to_matchable()]).to_matchable()
        })
        .to_matchable(),
    );
    mysql.replace_grammar(
        "GrantStatementSegment",
        NodeMatcher::new(SyntaxKind::GrantStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("GRANT").to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        Ref::new("AccessPermissionsSegment").to_matchable(),
                        Ref::keyword("ON").to_matchable(),
                        Ref::new("AccessObjectSegment").to_matchable(),
                    ])
                    .to_matchable(),
                    Delimited::new(vec![Ref::new("RoleReferenceSegment").to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("TO").to_matchable(),
                Delimited::new(vec![Ref::new("RoleReferenceSegment").to_matchable()])
                    .to_matchable(),
                one_of(vec![
                    Sequence::new(vec![
                        Ref::keyword("WITH").to_matchable(),
                        Ref::keyword("GRANT").to_matchable(),
                        Ref::keyword("OPTION").to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("WITH").to_matchable(),
                        Ref::keyword("ADMIN").to_matchable(),
                        Ref::keyword("OPTION").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable(),
    );
    mysql.replace_grammar(
        "RevokeStatementSegment",
        NodeMatcher::new(SyntaxKind::RevokeStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("REVOKE").to_matchable(),
                Ref::new("AccessPermissionsSegment").to_matchable(),
                Ref::keyword("ON").to_matchable(),
                Ref::new("AccessObjectSegment").to_matchable(),
                Ref::keyword("FROM").to_matchable(),
                Ref::new("AccessTargetSegment").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable(),
    );
    mysql.replace_grammar(
        "AccessStatementSegment",
        NodeMatcher::new(SyntaxKind::AccessStatement, |_| {
            one_of(vec![
                Ref::new("GrantStatementSegment").to_matchable(),
                Ref::new("RevokeStatementSegment").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable(),
    );

    mysql.add([(
        "SetDefaultRoleStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::SetDefaultRoleStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("SET").to_matchable(),
                Ref::keyword("DEFAULT").to_matchable(),
                Ref::keyword("ROLE").to_matchable(),
                one_of(vec![
                    Ref::keyword("ALL").to_matchable(),
                    Ref::keyword("NONE").to_matchable(),
                    Delimited::new(vec![Ref::new("RoleReferenceSegment").to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("TO").to_matchable(),
                Delimited::new(vec![Ref::new("RoleReferenceSegment").to_matchable()])
                    .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // ValuesStatementSegment - MySQL VALUES statement.
    mysql.add([(
        "ValuesStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::ValuesClause, |_| {
            Sequence::new(vec![
                Ref::keyword("VALUES").to_matchable(),
                Delimited::new(vec![
                    Sequence::new(vec![
                        Ref::keyword("ROW").to_matchable(),
                        Bracketed::new(vec![
                            Delimited::new(vec![Ref::new("ExpressionSegment").to_matchable()])
                                .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ORDER").to_matchable(),
                    Ref::keyword("BY").to_matchable(),
                    Ref::new("NumericLiteralSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("LIMIT").to_matchable(),
                    Ref::new("NumericLiteralSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // ============================================================
    // Select clause/statement overrides
    // ============================================================

    // Add INTO to SelectClauseTerminatorGrammar so SELECT clause stops before INTO.
    let select_clause_term = mysql.grammar("SelectClauseTerminatorGrammar");
    mysql.replace_grammar(
        "SelectClauseTerminatorGrammar",
        select_clause_term.copy(
            Some(vec![Ref::keyword("INTO").to_matchable()]),
            None,
            None,
            None,
            vec![],
            false,
        ),
    );

    // UnorderedSelectStatementSegment - add INTO, FOR, index hint, partition clauses.
    mysql.replace_grammar(
        "UnorderedSelectStatementSegment",
        Sequence::new(vec![
            Ref::new("SelectClauseSegment").to_matchable(),
            Ref::new("IntoClauseSegment").optional().to_matchable(),
            Ref::new("FromClauseSegment").optional().to_matchable(),
            Ref::new("SelectPartitionClauseSegment")
                .optional()
                .to_matchable(),
            Ref::new("IndexHintClauseSegment").optional().to_matchable(),
            Ref::new("WhereClauseSegment").optional().to_matchable(),
            Ref::new("GroupByClauseSegment").optional().to_matchable(),
            Ref::new("HavingClauseSegment").optional().to_matchable(),
            Ref::new("OverlapsClauseSegment").optional().to_matchable(),
            Ref::new("NamedWindowSegment").optional().to_matchable(),
            Ref::new("ForClauseSegment").optional().to_matchable(),
        ])
        .terminators(vec![
            Ref::new("SetOperatorSegment").to_matchable(),
            Ref::new("WithNoSchemaBindingClauseSegment").to_matchable(),
            Ref::new("WithDataClauseSegment").to_matchable(),
            Ref::new("OrderByClauseSegment").to_matchable(),
            Ref::new("LimitClauseSegment").to_matchable(),
            Ref::new("IntoClauseSegment").to_matchable(),
            Ref::new("ForClauseSegment").to_matchable(),
            Ref::new("IndexHintClauseSegment").to_matchable(),
            Ref::new("WithCheckOptionSegment").to_matchable(),
            Ref::new("SelectPartitionClauseSegment").to_matchable(),
            Ref::new("UpsertClauseListSegment").to_matchable(),
        ])
        .config(|this| {
            this.parse_mode(ParseMode::GreedyOnceStarted);
        })
        .to_matchable(),
    );

    // SelectStatementSegment - add ORDER BY, LIMIT, named window, INTO, FOR.
    mysql.replace_grammar("SelectStatementSegment", select_statement_grammar(false));

    // ============================================================
    // RETURN statement (#4693) — https://dev.mysql.com/doc/refman/8.0/en/return.html
    mysql.add([(
        "ReturnStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::ReturnStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("RETURN").to_matchable(),
                // The value takes an implicit indent, as a WHERE condition does.
                MetaSegment::implicit_indent().to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
                MetaSegment::dedent().to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // SET TRANSACTION statement (#5781)
    // https://dev.mysql.com/doc/refman/8.0/en/set-transaction.html
    mysql.add([(
        "SetTransactionStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::SetTransactionStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("SET").to_matchable(),
                one_of(vec![
                    Ref::keyword("GLOBAL").to_matchable(),
                    Ref::keyword("SESSION").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::keyword("TRANSACTION").to_matchable(),
                Delimited::new(vec![
                    Sequence::new(vec![
                        Ref::keyword("ISOLATION").to_matchable(),
                        Ref::keyword("LEVEL").to_matchable(),
                        one_of(vec![
                            Sequence::new(vec![
                                Ref::keyword("READ").to_matchable(),
                                one_of(vec![
                                    Ref::keyword("COMMITTED").to_matchable(),
                                    Ref::keyword("UNCOMMITTED").to_matchable(),
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                            Sequence::new(vec![
                                Ref::keyword("REPEATABLE").to_matchable(),
                                Ref::keyword("READ").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::keyword("SERIALIZABLE").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("READ").to_matchable(),
                        one_of(vec![
                            Ref::keyword("WRITE").to_matchable(),
                            Ref::keyword("ONLY").to_matchable(),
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
    )]);

    // SET NAMES statement — https://dev.mysql.com/doc/refman/8.0/en/set-names.html
    mysql.add([(
        "SetNamesStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::SetNamesStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("SET").to_matchable(),
                Ref::keyword("NAMES").to_matchable(),
                one_of(vec![
                    Ref::keyword("DEFAULT").to_matchable(),
                    Ref::new("QuotedLiteralSegment").to_matchable(),
                    Ref::new("NakedIdentifierSegment").to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("COLLATE").to_matchable(),
                    Ref::new("CollationReferenceSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // CREATE EVENT statement.
    // https://dev.mysql.com/doc/refman/9.2/en/create-event.html
    mysql.add([(
        "CreateEventStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::CreateEventStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("CREATE").to_matchable(),
                Ref::new("DefinerSegment").optional().to_matchable(),
                Ref::keyword("EVENT").to_matchable(),
                Ref::new("IfNotExistsGrammar").optional().to_matchable(),
                Ref::new("ObjectReferenceSegment").to_matchable(),
                Ref::keyword("ON").to_matchable(),
                Ref::keyword("SCHEDULE").to_matchable(),
                one_of(vec![
                    Ref::keyword("AT").to_matchable(),
                    Ref::keyword("EVERY").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
                Ref::new("DatetimeUnitSegment").optional().to_matchable(),
                AnyNumberOf::new(vec![
                    Sequence::new(vec![
                        one_of(vec![
                            Ref::keyword("STARTS").to_matchable(),
                            Ref::keyword("ENDS").to_matchable(),
                        ])
                        .to_matchable(),
                        Ref::new("ExpressionSegment").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ON").to_matchable(),
                    Ref::keyword("COMPLETION").to_matchable(),
                    Ref::keyword("NOT").optional().to_matchable(),
                    Ref::keyword("PRESERVE").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                one_of(vec![
                    Ref::keyword("ENABLE").to_matchable(),
                    Ref::keyword("DISABLE").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("DISABLE").to_matchable(),
                        Ref::keyword("ON").to_matchable(),
                        one_of(vec![
                            Ref::keyword("REPLICA").to_matchable(),
                            Ref::keyword("SLAVE").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::new("CommentClauseSegment").optional().to_matchable(),
                Ref::keyword("DO").to_matchable(),
                Ref::new("ProceduralBodyGrammar").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // ALTER EVENT statement.
    // https://dev.mysql.com/doc/refman/9.2/en/alter-event.html
    mysql.add([(
        "AlterEventStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::AlterEventStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("ALTER").to_matchable(),
                Ref::new("DefinerSegment").optional().to_matchable(),
                Ref::keyword("EVENT").to_matchable(),
                Ref::new("ObjectReferenceSegment").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ON").to_matchable(),
                    Ref::keyword("SCHEDULE").to_matchable(),
                    one_of(vec![
                        Ref::keyword("AT").to_matchable(),
                        Ref::keyword("EVERY").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("ExpressionSegment").to_matchable(),
                    Ref::new("DatetimeUnitSegment").optional().to_matchable(),
                    AnyNumberOf::new(vec![
                        Sequence::new(vec![
                            one_of(vec![
                                Ref::keyword("STARTS").to_matchable(),
                                Ref::keyword("ENDS").to_matchable(),
                            ])
                            .to_matchable(),
                            Ref::new("ExpressionSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ON").to_matchable(),
                    Ref::keyword("COMPLETION").to_matchable(),
                    Ref::keyword("NOT").optional().to_matchable(),
                    Ref::keyword("PRESERVE").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("RENAME").to_matchable(),
                    Ref::keyword("TO").to_matchable(),
                    Ref::new("ObjectReferenceSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                one_of(vec![
                    Ref::keyword("ENABLE").to_matchable(),
                    Ref::keyword("DISABLE").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("DISABLE").to_matchable(),
                        Ref::keyword("ON").to_matchable(),
                        one_of(vec![
                            Ref::keyword("REPLICA").to_matchable(),
                            Ref::keyword("SLAVE").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                Ref::new("CommentClauseSegment").optional().to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("DO").to_matchable(),
                    Ref::new("ProceduralBodyGrammar").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // DROP EVENT statement.
    // https://dev.mysql.com/doc/refman/9.2/en/drop-event.html
    mysql.add([(
        "DropEventStatementSegment".into(),
        NodeMatcher::new(SyntaxKind::DropEventStatement, |_| {
            Sequence::new(vec![
                Ref::keyword("DROP").to_matchable(),
                Ref::keyword("EVENT").to_matchable(),
                Ref::new("IfExistsGrammar").optional().to_matchable(),
                Ref::new("ObjectReferenceSegment").to_matchable(),
            ])
            .to_matchable()
        })
        .to_matchable()
        .into(),
    )]);

    // StatementSegment - override to add MySQL-specific statements
    // ============================================================

    mysql.replace_grammar(
        "StatementSegment",
        ansi::statement_segment().copy(
            Some(vec![
                Ref::new("CompoundStatementSegment").to_matchable(),
                Ref::new("CreateProcedureStatementSegment").to_matchable(),
                Ref::new("DeclareStatement").to_matchable(),
                Ref::new("SetTransactionStatementSegment").to_matchable(),
                Ref::new("SetAssignmentStatementSegment").to_matchable(),
                Ref::new("SetDefaultRoleStatementSegment").to_matchable(),
                Ref::new("IfExpressionStatement").to_matchable(),
                Ref::new("CaseStatementSegment").to_matchable(),
                Ref::new("WhileStatementSegment").to_matchable(),
                Ref::new("LeaveStatementSegment").to_matchable(),
                Ref::new("IterateStatementSegment").to_matchable(),
                Ref::new("RepeatStatementSegment").to_matchable(),
                Ref::new("LoopStatementSegment").to_matchable(),
                Ref::new("CallStoredProcedureSegment").to_matchable(),
                Ref::new("DoStatementSegment").to_matchable(),
                Ref::new("PrepareSegment").to_matchable(),
                Ref::new("ExecuteSegment").to_matchable(),
                Ref::new("DeallocateSegment").to_matchable(),
                Ref::new("GetDiagnosticsSegment").to_matchable(),
                Ref::new("ResignalSegment").to_matchable(),
                Ref::new("CursorOpenCloseSegment").to_matchable(),
                Ref::new("CursorFetchSegment").to_matchable(),
                Ref::new("DropProcedureStatementSegment").to_matchable(),
                Ref::new("AlterTableStatementSegment").to_matchable(),
                Ref::new("AlterViewStatementSegment").to_matchable(),
                Ref::new("CreateViewStatementSegment").to_matchable(),
                Ref::new("RenameTableStatementSegment").to_matchable(),
                Ref::new("ResetMasterStatementSegment").to_matchable(),
                Ref::new("PurgeBinaryLogsStatementSegment").to_matchable(),
                Ref::new("HelpStatementSegment").to_matchable(),
                Ref::new("CheckTableStatementSegment").to_matchable(),
                Ref::new("ChecksumTableStatementSegment").to_matchable(),
                Ref::new("AnalyzeTableStatementSegment").to_matchable(),
                Ref::new("RepairTableStatementSegment").to_matchable(),
                Ref::new("OptimizeTableStatementSegment").to_matchable(),
                Ref::new("UpsertClauseListSegment").to_matchable(),
                Ref::new("InsertRowAliasSegment").to_matchable(),
                Ref::new("FlushStatementSegment").to_matchable(),
                Ref::new("KillStatementSegment").to_matchable(),
                Ref::new("LoadDataSegment").to_matchable(),
                Ref::new("ReplaceSegment").to_matchable(),
                Ref::new("AlterDatabaseStatementSegment").to_matchable(),
                Ref::new("ReturnStatementSegment").to_matchable(),
                Ref::new("SetNamesStatementSegment").to_matchable(),
                Ref::new("CreateEventStatementSegment").to_matchable(),
                Ref::new("AlterEventStatementSegment").to_matchable(),
                Ref::new("DropEventStatementSegment").to_matchable(),
            ]),
            None,
            None,
            Some(vec![
                Ref::new("CreateSchemaStatementSegment").to_matchable(),
            ]),
            vec![],
            false,
        ),
    );

    mysql
}

/// GROUP_CONCAT accepts a list of expressions and a separator. MariaDB's
/// JSON_ARRAYAGG takes one expression. Both share ORDER BY and optional LIMIT.
pub(crate) fn aggregate_function(
    dialect: &mut Dialect,
    name_segment: &'static str,
    name: fn(&Dialect) -> Matchable,
    contents: fn(&Dialect) -> Matchable,
) -> Matchable {
    dialect.add([(
        name_segment.into(),
        NodeMatcher::new(SyntaxKind::FunctionName, name)
            .to_matchable()
            .into(),
    )]);

    // Exclude the name from the generic function path, which would otherwise
    // also accept malformed clauses such as SEPARATOR before ORDER BY.
    let excluded = dialect.grammar("FunctionNameExclusionGrammar");
    dialect.replace_grammar(
        "FunctionNameExclusionGrammar",
        excluded.copy(
            Some(vec![Ref::new(name_segment).to_matchable()]),
            None,
            None,
            None,
            vec![],
            false,
        ),
    );

    Sequence::new(vec![
        Ref::new(name_segment).to_matchable(),
        NodeMatcher::new(SyntaxKind::FunctionContents, contents).to_matchable(),
        Ref::new("OverClauseSegment").optional().to_matchable(),
    ])
    .to_matchable()
}

pub(crate) fn aggregate_contents(group_concat: bool) -> Matchable {
    let expr = Ref::new("ExpressionSegment").to_matchable();
    let mut args = vec![
        Ref::keyword("DISTINCT").optional().to_matchable(),
        if group_concat {
            Delimited::new(vec![expr]).to_matchable()
        } else {
            expr
        },
        Ref::new("AggregateOrderByClause").optional().to_matchable(),
    ];
    if group_concat {
        args.push(
            Sequence::new(vec![
                Ref::keyword("SEPARATOR").to_matchable(),
                one_of(vec![
                    TypedParser::new(SyntaxKind::SingleQuote, SyntaxKind::QuotedLiteral)
                        .to_matchable(),
                    Ref::new("DoubleQuotedLiteralSegment").to_matchable(),
                    RegexParser::new(
                        r"[xX]'[0-9a-fA-F]*'|0x[0-9a-fA-F]+|[bB]'[01]*'|0b[01]+",
                        SyntaxKind::NumericLiteral,
                    )
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
        );
    }
    args.push(
        Ref::new("AggregateLimitClauseGrammar")
            .optional()
            .to_matchable(),
    );
    Bracketed::new(args).to_matchable()
}

/// A single MySQL/MariaDB table option, e.g. `ENGINE = InnoDB` or
/// `CHARACTER SET = utf8`. `with_default` allows a leading optional `DEFAULT`
/// keyword (present for top-level options, absent inside partition definitions).
fn table_option(with_default: bool) -> Matchable {
    let mut items: Vec<Matchable> = Vec::new();
    if with_default {
        items.push(Ref::keyword("DEFAULT").optional().to_matchable());
    }
    items.push(
        one_of(vec![
            Ref::new("ParameterNameSegment").to_matchable(),
            charset_grammar(),
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("DATA").to_matchable(),
                    Ref::keyword("INDEX").to_matchable(),
                ])
                .to_matchable(),
                Ref::keyword("DIRECTORY").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("WITH").to_matchable(),
                Ref::keyword("SYSTEM").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );
    items.push(Ref::new("EqualsSegment").optional().to_matchable());
    items.push(
        one_of(vec![
            Ref::new("LiteralGrammar").to_matchable(),
            Ref::new("ParameterNameSegment").to_matchable(),
            Ref::new("QuotedLiteralSegment").to_matchable(),
            Ref::new("SingleQuotedIdentifierSegment").to_matchable(),
            Ref::new("NumericLiteralSegment").to_matchable(),
            Ref::keyword("DEFAULT").to_matchable(),
            Bracketed::new(vec![
                Delimited::new(vec![Ref::new("TableReferenceSegment").to_matchable()])
                    .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    );
    Sequence::new(items).to_matchable()
}

/// The `LINEAR? ( HASH(expr) | KEY [ALGORITHM = n] cols )` partitioning scheme.
/// `bracket_key` brackets the KEY column list (used for subpartitioning).
fn partition_scheme(bracket_key: bool) -> Matchable {
    let key_cols = if bracket_key {
        Bracketed::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()]).to_matchable()
    } else {
        Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()]).to_matchable()
    };
    Sequence::new(vec![
        Ref::keyword("LINEAR").optional().to_matchable(),
        one_of(vec![
            Sequence::new(vec![
                Ref::keyword("HASH").to_matchable(),
                Ref::new("ExpressionSegment").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("KEY").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("ALGORITHM").to_matchable(),
                    Ref::new("EqualsSegment").to_matchable(),
                    Ref::new("NumericLiteralSegment").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
                key_cols,
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    ])
    .to_matchable()
}

fn mysql_table_options_grammar() -> Matchable {
    optionally_delimited_table_options(vec![
        numeric_alter_table_option("AUTOEXTEND_SIZE"),
        numeric_alter_table_option("AUTO_INCREMENT"),
        numeric_alter_table_option("AVG_ROW_LENGTH"),
        charset_alter_table_option(),
        numeric_alter_table_option("CHECKSUM"),
        collate_alter_table_option(),
        quoted_alter_table_option("COMMENT"),
        quoted_alter_table_option("COMPRESSION"),
        quoted_alter_table_option("CONNECTION"),
        Sequence::new(vec![
            one_of(vec![
                Ref::keyword("DATA").to_matchable(),
                Ref::keyword("INDEX").to_matchable(),
            ])
            .to_matchable(),
            Ref::keyword("DIRECTORY").to_matchable(),
            Ref::new("EqualsSegment").optional().to_matchable(),
            Ref::new("QuotedLiteralSegment").to_matchable(),
        ])
        .to_matchable(),
        numeric_alter_table_option("DELAY_KEY_WRITE"),
        quoted_alter_table_option("ENCRYPTION"),
        equals_alter_table_option("ENGINE", quoted_or_identifier()),
        quoted_alter_table_option("ENGINE_ATTRIBUTE"),
        keyword_alter_table_option("INSERT_METHOD", &["NO", "FIRST", "LAST"]),
        numeric_alter_table_option("KEY_BLOCK_SIZE"),
        numeric_alter_table_option("MAX_ROWS"),
        numeric_alter_table_option("MIN_ROWS"),
        number_or_default_alter_table_option("PACK_KEYS"),
        quoted_alter_table_option("PASSWORD"),
        keyword_alter_table_option(
            "ROW_FORMAT",
            &[
                "DEFAULT",
                "DYNAMIC",
                "FIXED",
                "COMPRESSED",
                "REDUNDANT",
                "COMPACT",
            ],
        ),
        quoted_alter_table_option("SECONDARY_ENGINE_ATTRIBUTE"),
        number_or_default_alter_table_option("STATS_AUTO_RECALC"),
        number_or_default_alter_table_option("STATS_PERSISTENT"),
        numeric_alter_table_option("STATS_SAMPLE_PAGES"),
        Sequence::new(vec![
            Ref::keyword("TABLESPACE").to_matchable(),
            Ref::new("NakedIdentifierSegment").to_matchable(),
            Sequence::new(vec![
                Ref::keyword("STORAGE").to_matchable(),
                one_of(vec![
                    Ref::keyword("DISK").to_matchable(),
                    Ref::keyword("MEMORY").to_matchable(),
                ])
                .to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
        ])
        .to_matchable(),
        union_alter_table_option(),
    ])
}

fn optionally_delimited_table_options(options: Vec<Matchable>) -> Matchable {
    Delimited::new(vec![one_of(options).to_matchable()])
        .config(|this| this.optional_delimiter())
        .to_matchable()
}

fn equals_alter_table_option(keyword: &'static str, value: Matchable) -> Matchable {
    Sequence::new(vec![
        Ref::keyword(keyword).to_matchable(),
        Ref::new("EqualsSegment").optional().to_matchable(),
        value,
    ])
    .to_matchable()
}

fn numeric_alter_table_option(keyword: &'static str) -> Matchable {
    equals_alter_table_option(keyword, Ref::new("NumericLiteralSegment").to_matchable())
}

fn quoted_alter_table_option(keyword: &'static str) -> Matchable {
    equals_alter_table_option(keyword, Ref::new("QuotedLiteralSegment").to_matchable())
}

fn keyword_alter_table_option(keyword: &'static str, values: &[&'static str]) -> Matchable {
    equals_alter_table_option(
        keyword,
        one_of(
            values
                .iter()
                .map(|value| Ref::keyword(*value).to_matchable())
                .collect(),
        )
        .to_matchable(),
    )
}

fn number_or_default_alter_table_option(keyword: &'static str) -> Matchable {
    equals_alter_table_option(
        keyword,
        one_of(vec![
            Ref::keyword("DEFAULT").to_matchable(),
            Ref::new("NumericLiteralSegment").to_matchable(),
        ])
        .to_matchable(),
    )
}

fn quoted_or_identifier() -> Matchable {
    one_of(vec![
        Ref::new("QuotedLiteralSegment").to_matchable(),
        Ref::new("NakedIdentifierSegment").to_matchable(),
    ])
    .to_matchable()
}

fn charset_grammar() -> Matchable {
    one_of(vec![
        Sequence::new(vec![
            Ref::keyword("CHARACTER").to_matchable(),
            Ref::keyword("SET").to_matchable(),
        ])
        .to_matchable(),
        Ref::keyword("CHARSET").to_matchable(),
    ])
    .to_matchable()
}

fn quoted_or_identifier_or_default() -> Matchable {
    one_of(vec![
        Ref::new("QuotedLiteralSegment").to_matchable(),
        Ref::new("NakedIdentifierSegment").to_matchable(),
        Ref::keyword("DEFAULT").to_matchable(),
    ])
    .to_matchable()
}

fn charset_value_or_default() -> Matchable {
    one_of(vec![
        Ref::new("QuotedLiteralSegment").to_matchable(),
        Ref::new("CharacterSetSegment").to_matchable(),
        Ref::keyword("BINARY").to_matchable(),
        Ref::keyword("DEFAULT").to_matchable(),
    ])
    .to_matchable()
}

fn charset_alter_table_option() -> Matchable {
    Sequence::new(vec![
        Ref::keyword("DEFAULT").optional().to_matchable(),
        charset_grammar(),
        Ref::new("EqualsSegment").optional().to_matchable(),
        charset_value_or_default(),
    ])
    .to_matchable()
}

fn collate_alter_table_option() -> Matchable {
    Sequence::new(vec![
        Ref::keyword("DEFAULT").optional().to_matchable(),
        Ref::keyword("COLLATE").to_matchable(),
        Ref::new("EqualsSegment").optional().to_matchable(),
        quoted_or_identifier_or_default(),
    ])
    .to_matchable()
}

fn union_alter_table_option() -> Matchable {
    Sequence::new(vec![
        Ref::keyword("UNION").to_matchable(),
        Ref::new("EqualsSegment").optional().to_matchable(),
        Bracketed::new(vec![
            Delimited::new(vec![Ref::new("TableReferenceSegment").to_matchable()]).to_matchable(),
        ])
        .to_matchable(),
    ])
    .to_matchable()
}

/// The trailing MySQL/MariaDB table options: repeated table options plus the
/// optional `PARTITION BY` clause with its partition/subpartition definitions.
pub(crate) fn create_table_options() -> Matchable {
    let partition_by = Sequence::new(vec![
        Ref::keyword("PARTITION").to_matchable(),
        Ref::keyword("BY").to_matchable(),
        one_of(vec![
            partition_scheme(false),
            Sequence::new(vec![
                one_of(vec![
                    Ref::keyword("RANGE").to_matchable(),
                    Ref::keyword("LIST").to_matchable(),
                ])
                .to_matchable(),
                one_of(vec![
                    Ref::new("ExpressionSegment").to_matchable(),
                    Bracketed::new(vec![
                        Delimited::new(vec![Ref::new("ColumnReferenceSegment").to_matchable()])
                            .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
        Sequence::new(vec![
            Ref::keyword("PARTITIONS").to_matchable(),
            Ref::new("NumericLiteralSegment").to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        Sequence::new(vec![
            Ref::keyword("SUBPARTITION").to_matchable(),
            Ref::keyword("BY").to_matchable(),
            partition_scheme(true),
            Sequence::new(vec![
                Ref::keyword("SUBPARTITIONS").to_matchable(),
                Ref::new("NumericLiteralSegment").to_matchable(),
            ])
            .config(|this| this.optional())
            .to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        AnyNumberOf::new(vec![
            Bracketed::new(vec![
                Delimited::new(vec![
                    Sequence::new(vec![
                        Ref::keyword("PARTITION").to_matchable(),
                        Ref::new("ColumnReferenceSegment").to_matchable(),
                        AnyNumberOf::new(vec![
                            Sequence::new(vec![
                                Ref::keyword("VALUES").to_matchable(),
                                one_of(vec![
                                    Sequence::new(vec![
                                        Ref::keyword("LESS").to_matchable(),
                                        Ref::keyword("THAN").to_matchable(),
                                        one_of(vec![
                                            Ref::keyword("MAXVALUE").to_matchable(),
                                            Bracketed::new(vec![
                                                one_of(vec![
                                                    Ref::new("ExpressionSegment").to_matchable(),
                                                    Ref::new("ColumnReferenceSegment")
                                                        .to_matchable(),
                                                    Ref::new("NumericLiteralSegment")
                                                        .to_matchable(),
                                                    Ref::new("LiteralGrammar").to_matchable(),
                                                ])
                                                .to_matchable(),
                                            ])
                                            .to_matchable(),
                                        ])
                                        .to_matchable(),
                                    ])
                                    .to_matchable(),
                                    Sequence::new(vec![
                                        Ref::keyword("IN").to_matchable(),
                                        Bracketed::new(vec![
                                            Delimited::new(vec![
                                                one_of(vec![
                                                    Ref::new("LiteralGrammar").to_matchable(),
                                                    Ref::new("ObjectReferenceSegment")
                                                        .to_matchable(),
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
                            ])
                            .to_matchable(),
                            table_option(false),
                            Sequence::new(vec![
                                Ref::keyword("SUBPARTITION").optional().to_matchable(),
                                Ref::new("LiteralGrammar").to_matchable(),
                                AnyNumberOf::new(vec![
                                    Sequence::new(vec![
                                        Ref::keyword("VALUES").to_matchable(),
                                        one_of(vec![
                                            Sequence::new(vec![
                                                Ref::keyword("LESS").to_matchable(),
                                                Ref::keyword("THAN").to_matchable(),
                                                one_of(vec![
                                                    Ref::keyword("MAXVALUE").to_matchable(),
                                                    Bracketed::new(vec![
                                                        Ref::new("ExpressionSegment")
                                                            .to_matchable(),
                                                    ])
                                                    .to_matchable(),
                                                    Bracketed::new(vec![
                                                        Ref::new("ColumnReferenceSegment")
                                                            .to_matchable(),
                                                    ])
                                                    .to_matchable(),
                                                ])
                                                .to_matchable(),
                                            ])
                                            .to_matchable(),
                                            Sequence::new(vec![
                                                Ref::keyword("IN").to_matchable(),
                                                Bracketed::new(vec![
                                                    Ref::new("ObjectReferenceSegment")
                                                        .to_matchable(),
                                                ])
                                                .to_matchable(),
                                            ])
                                            .to_matchable(),
                                        ])
                                        .to_matchable(),
                                    ])
                                    .to_matchable(),
                                    table_option(false),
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
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    ])
    .to_matchable();

    AnyNumberOf::new(vec![table_option(true), partition_by]).to_matchable()
}

/// Build ALTER TABLE partition actions shared by MySQL and MariaDB. MariaDB
/// additionally accepts `DROP PARTITION IF EXISTS` with multiple names.
pub(crate) fn alter_table_partition_action_grammar(allow_drop_if_exists: bool) -> Matchable {
    let mut other_verbs = vec![
        Ref::keyword("ADD").to_matchable(),
        Ref::keyword("DISCARD").to_matchable(),
        Ref::keyword("IMPORT").to_matchable(),
        Ref::keyword("TRUNCATE").to_matchable(),
        Ref::keyword("COALESCE").to_matchable(),
        Ref::keyword("REORGANIZE").to_matchable(),
        Ref::keyword("EXCHANGE").to_matchable(),
        Ref::keyword("ANALYZE").to_matchable(),
        Ref::keyword("CHECK").to_matchable(),
        Ref::keyword("OPTIMIZE").to_matchable(),
        Ref::keyword("REBUILD").to_matchable(),
        Ref::keyword("REPAIR").to_matchable(),
        Ref::keyword("REMOVE").to_matchable(),
    ];
    if !allow_drop_if_exists {
        other_verbs.insert(1, Ref::keyword("DROP").to_matchable());
    }
    let other_action = Sequence::new(vec![
        one_of(other_verbs).to_matchable(),
        one_of(vec![
            Ref::keyword("PARTITION").to_matchable(),
            Ref::keyword("PARTITIONING").to_matchable(),
        ])
        .to_matchable(),
        one_of(vec![
            Ref::new("SingleIdentifierGrammar").to_matchable(),
            Ref::new("NumericLiteralSegment").to_matchable(),
            Ref::keyword("ALL").to_matchable(),
            Bracketed::new(vec![
                Delimited::new(vec![Ref::new("ObjectReferenceSegment").to_matchable()])
                    .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    ])
    .to_matchable();
    let action = if allow_drop_if_exists {
        one_of(vec![
            Sequence::new(vec![
                Ref::keyword("DROP").to_matchable(),
                Ref::keyword("PARTITION").to_matchable(),
                Ref::new("IfExistsGrammar").optional().to_matchable(),
                Delimited::new(vec![Ref::new("SingleIdentifierGrammar").to_matchable()])
                    .to_matchable(),
            ])
            .to_matchable(),
            other_action,
        ])
        .to_matchable()
    } else {
        other_action
    };
    Sequence::new(vec![
        action,
        Ref::keyword("TABLESPACE").optional().to_matchable(),
        Sequence::new(vec![
            Ref::keyword("WITH").to_matchable(),
            Ref::keyword("TABLE").to_matchable(),
            Ref::new("TableReferenceSegment").to_matchable(),
            one_of(vec![
                Ref::keyword("WITH").to_matchable(),
                Ref::keyword("WITHOUT").to_matchable(),
            ])
            .to_matchable(),
            Ref::keyword("VALIDATION").to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        Sequence::new(vec![
            Ref::keyword("INTO").to_matchable(),
            Bracketed::new(vec![
                Delimited::new(vec![Ref::new("ObjectReferenceSegment").to_matchable()])
                    .to_matchable(),
            ])
            .to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
    ])
    .to_matchable()
}

/// Build CREATE VIEW grammar shared by MySQL and MariaDB. Only MariaDB accepts
/// IF NOT EXISTS between VIEW and the view name.
pub(crate) fn create_view_grammar(allow_if_not_exists: bool) -> Matchable {
    let mut parts = vec![
        Ref::keyword("CREATE").to_matchable(),
        Ref::new("OrReplaceGrammar").optional().to_matchable(),
        Sequence::new(vec![
            Ref::keyword("ALGORITHM").to_matchable(),
            Ref::new("EqualsSegment").to_matchable(),
            one_of(vec![
                Ref::keyword("UNDEFINED").to_matchable(),
                Ref::keyword("MERGE").to_matchable(),
                Ref::keyword("TEMPTABLE").to_matchable(),
            ])
            .to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        Ref::new("DefinerSegment").optional().to_matchable(),
        Sequence::new(vec![
            Ref::keyword("SQL").to_matchable(),
            Ref::keyword("SECURITY").to_matchable(),
            one_of(vec![
                Ref::keyword("DEFINER").to_matchable(),
                Ref::keyword("INVOKER").to_matchable(),
            ])
            .to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        Ref::keyword("VIEW").to_matchable(),
    ];
    if allow_if_not_exists {
        parts.push(Ref::new("IfNotExistsGrammar").optional().to_matchable());
    }
    parts.extend([
        Ref::new("TableReferenceSegment").to_matchable(),
        Ref::new("BracketedColumnReferenceListGrammar")
            .optional()
            .to_matchable(),
        Ref::keyword("AS").to_matchable(),
        optionally_bracketed(vec![Ref::new("SelectableGrammar").to_matchable()]).to_matchable(),
        Ref::new("WithCheckOptionSegment").optional().to_matchable(),
    ]);
    Sequence::new(parts).to_matchable()
}

/// Build UPDATE grammar shared by MySQL and MariaDB; only MariaDB has period DML.
pub(crate) fn update_statement_grammar(allow_portion: bool) -> Matchable {
    let mut parts = vec![
        Ref::keyword("UPDATE").to_matchable(),
        Ref::keyword("LOW_PRIORITY").optional().to_matchable(),
        Ref::keyword("IGNORE").optional().to_matchable(),
        MetaSegment::indent().to_matchable(),
        Delimited::new(vec![
            Ref::new("TableReferenceSegment").to_matchable(),
            Ref::new("FromExpressionSegment").to_matchable(),
        ])
        .to_matchable(),
        MetaSegment::dedent().to_matchable(),
    ];
    if allow_portion {
        parts.push(Ref::new("ForPortionOfSegment").optional().to_matchable());
    }
    parts.extend([
        Ref::new("SetClauseListSegment").to_matchable(),
        Ref::new("WhereClauseSegment").optional().to_matchable(),
        Ref::new("OrderByClauseSegment").optional().to_matchable(),
        Ref::new("LimitClauseSegment").optional().to_matchable(),
    ]);
    Sequence::new(parts).to_matchable()
}

/// Build column constraints shared by MySQL, MariaDB, and Doris. MariaDB
/// additionally permits `PERSISTENT` and temporal `GENERATED ALWAYS AS ROW`.
pub(crate) fn column_constraint_grammar(
    allow_persistent: bool,
    allow_temporal_row: bool,
) -> Matchable {
    let mut generated_column_types = vec![
        Ref::keyword("STORED").to_matchable(),
        Ref::keyword("VIRTUAL").to_matchable(),
    ];
    if allow_persistent {
        generated_column_types.push(Ref::keyword("PERSISTENT").to_matchable());
    }

    // We inline the ANSI grammar here rather than using mysql.grammar() which would
    // embed a NodeMatcher directly (NodeMatcher doesn't support cache_key).
    Sequence::new(vec![
        Sequence::new(vec![
            Ref::keyword("CONSTRAINT").to_matchable(),
            Ref::new("ObjectReferenceSegment").to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        one_of({
            let mut options = vec![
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
                    Ref::new("ColumnConstraintDefaultGrammar").to_matchable(),
                ])
                .to_matchable(),
                Ref::new("PrimaryKeyGrammar").to_matchable(),
                Ref::new("UniqueKeyGrammar").to_matchable(),
                Ref::new("AutoIncrementGrammar").to_matchable(),
                Ref::new("ReferenceDefinitionGrammar").to_matchable(),
                Ref::new("CommentClauseSegment").to_matchable(),
                Ref::new("CollateGrammar").to_matchable(),
                // MySQL-specific CHARACTER SET constraint.
                Sequence::new(vec![
                    charset_grammar(),
                    one_of(vec![
                        Ref::new("CharacterSetSegment").to_matchable(),
                        Ref::keyword("BINARY").to_matchable(),
                        Ref::new("SingleIdentifierGrammar").to_matchable(),
                        Ref::new("SingleQuotedIdentifierSegment").to_matchable(),
                        Ref::new("DoubleQuotedIdentifierSegment").to_matchable(),
                        Ref::keyword("DEFAULT").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Sequence::new(vec![
                        Ref::keyword("GENERATED").to_matchable(),
                        Ref::keyword("ALWAYS").to_matchable(),
                    ])
                    .config(|this| this.optional())
                    .to_matchable(),
                    Ref::keyword("AS").to_matchable(),
                    Bracketed::new(vec![Ref::new("ExpressionSegment").to_matchable()])
                        .to_matchable(),
                    one_of(generated_column_types)
                        .config(|this| this.optional())
                        .to_matchable(),
                ])
                .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("SRID").to_matchable(),
                    Ref::new("NumericLiteralSegment").to_matchable(),
                ])
                .to_matchable(),
                one_of(vec![
                    Ref::keyword("INVISIBLE").to_matchable(),
                    Ref::keyword("VISIBLE").to_matchable(),
                ])
                .to_matchable(),
            ];
            if allow_temporal_row {
                options.push(
                    Sequence::new(vec![
                        Ref::keyword("GENERATED").to_matchable(),
                        Ref::keyword("ALWAYS").to_matchable(),
                        Ref::keyword("AS").to_matchable(),
                        Ref::keyword("ROW").to_matchable(),
                        one_of(vec![
                            Ref::keyword("START").to_matchable(),
                            Ref::keyword("END").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                );
            }
            options
        })
        .to_matchable(),
    ])
    .to_matchable()
}

/// Build the `INSERT` grammar shared by MySQL and MariaDB. MySQL accepts a
/// `TABLE` source, while MariaDB supports a trailing `RETURNING` clause.
pub(crate) fn insert_statement_grammar(
    allow_table_source: bool,
    allow_returning: bool,
) -> Matchable {
    let select_source = if allow_table_source {
        Sequence::new(vec![
            one_of(vec![
                Ref::new("SelectableGrammar").to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("TABLE").to_matchable(),
                    Ref::new("TableReferenceSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable()
    } else {
        Ref::new("SelectableGrammar")
            .terminators(vec![Ref::keyword("RETURNING").to_matchable()])
            .to_matchable()
    };

    let mut insert_clauses = vec![
        one_of(vec![
            Ref::new("ValuesClauseSegment").to_matchable(),
            Ref::new("SetClauseListSegment").to_matchable(),
            select_source,
        ])
        .config(|this| {
            if allow_returning {
                this.optional();
            }
        })
        .to_matchable(),
        Ref::new("InsertRowAliasSegment").optional().to_matchable(),
        Ref::new("UpsertClauseListSegment")
            .optional()
            .to_matchable(),
    ];
    if allow_returning {
        insert_clauses.push(Ref::new("ReturningClauseSegment").optional().to_matchable());
    }

    Sequence::new(vec![
        Ref::keyword("INSERT").to_matchable(),
        one_of(vec![
            Ref::keyword("LOW_PRIORITY").to_matchable(),
            Ref::keyword("DELAYED").to_matchable(),
            Ref::keyword("HIGH_PRIORITY").to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        Ref::keyword("IGNORE").optional().to_matchable(),
        Ref::keyword("INTO").optional().to_matchable(),
        Ref::new("TableReferenceSegment").to_matchable(),
        Sequence::new(vec![
            Ref::keyword("PARTITION").to_matchable(),
            Bracketed::new(vec![Ref::new("SingleIdentifierListSegment").to_matchable()])
                .to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        Ref::new("BracketedColumnReferenceListGrammar")
            .optional()
            .to_matchable(),
        if allow_returning {
            Sequence::new(insert_clauses)
                .config(|this| this.optional())
                .to_matchable()
        } else {
            any_set_of(insert_clauses).to_matchable()
        },
    ])
    .to_matchable()
}

/// Build the `DELETE` grammar shared by MySQL and MariaDB. MariaDB supports
/// `RETURNING` on the single-table form.
pub(crate) fn delete_statement_grammar(allow_returning: bool, allow_portion: bool) -> Matchable {
    let mut simple_delete = vec![
        Ref::new("FromClauseSegment").to_matchable(),
        Ref::new("SelectPartitionClauseSegment")
            .optional()
            .to_matchable(),
        Ref::new("WhereClauseSegment").optional().to_matchable(),
        Ref::new("OrderByClauseSegment").optional().to_matchable(),
        Ref::new("LimitClauseSegment").optional().to_matchable(),
    ];
    if allow_portion {
        simple_delete.insert(1, Ref::new("ForPortionOfSegment").optional().to_matchable());
    }
    if allow_returning {
        simple_delete.push(Ref::new("ReturningClauseSegment").optional().to_matchable());
    }

    Sequence::new(vec![
        Ref::keyword("DELETE").to_matchable(),
        Ref::keyword("LOW_PRIORITY").optional().to_matchable(),
        Ref::keyword("QUICK").optional().to_matchable(),
        Ref::keyword("IGNORE").optional().to_matchable(),
        one_of(vec![
            // DELETE FROM ... USING ...
            Sequence::new(vec![
                Ref::keyword("FROM").to_matchable(),
                Delimited::new(vec![Ref::new("DeleteTargetTableSegment").to_matchable()])
                    .config(|this| {
                        this.base.terminators = vec![Ref::keyword("USING").to_matchable()]
                    })
                    .to_matchable(),
                Sequence::new(vec![
                    Ref::keyword("USING").to_matchable(),
                    Delimited::new(vec![Ref::new("FromExpressionSegment").to_matchable()])
                        .to_matchable(),
                ])
                .to_matchable(),
                Ref::new("WhereClauseSegment").optional().to_matchable(),
            ])
            .to_matchable(),
            // DELETE ... FROM ...
            Sequence::new(vec![
                Delimited::new(vec![Ref::new("DeleteTargetTableSegment").to_matchable()])
                    .config(|this| {
                        this.base.terminators = vec![Ref::keyword("FROM").to_matchable()]
                    })
                    .to_matchable(),
                Ref::new("FromClauseSegment").to_matchable(),
                Ref::new("WhereClauseSegment").optional().to_matchable(),
            ])
            .to_matchable(),
            // Simple DELETE FROM ...
            Sequence::new(simple_delete).to_matchable(),
        ])
        .to_matchable(),
    ])
    .to_matchable()
}

/// Build the `REPLACE` grammar shared by MySQL and MariaDB. MySQL accepts a
/// `TABLE` source, while MariaDB supports a trailing `RETURNING` clause.
pub(crate) fn replace_statement_grammar(
    allow_table_source: bool,
    allow_returning: bool,
) -> Matchable {
    let select_source = if allow_table_source {
        one_of(vec![
            Ref::new("SelectableGrammar").to_matchable(),
            Sequence::new(vec![
                Ref::keyword("TABLE").to_matchable(),
                Ref::new("TableReferenceSegment").to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable()
    } else {
        Ref::new("SelectStatementSegment").to_matchable()
    };

    let mut items = vec![
        Ref::keyword("REPLACE").to_matchable(),
        one_of(vec![
            Ref::keyword("LOW_PRIORITY").to_matchable(),
            Ref::keyword("DELAYED").to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        Ref::keyword("INTO").optional().to_matchable(),
        Ref::new("TableReferenceSegment").to_matchable(),
        Ref::new("SelectPartitionClauseSegment")
            .optional()
            .to_matchable(),
        one_of(vec![
            Sequence::new(vec![
                Ref::new("BracketedColumnReferenceListGrammar")
                    .optional()
                    .to_matchable(),
                Ref::new("ValuesClauseSegment").to_matchable(),
            ])
            .to_matchable(),
            Ref::new("SetClauseListSegment").to_matchable(),
            Sequence::new(vec![
                Ref::new("BracketedColumnReferenceListGrammar")
                    .optional()
                    .to_matchable(),
                select_source,
            ])
            .to_matchable(),
        ])
        .to_matchable(),
    ];
    if allow_returning {
        items.push(Ref::new("ReturningClauseSegment").optional().to_matchable());
    }

    Sequence::new(items).to_matchable()
}

/// Build the `SELECT` grammar shared by MySQL and MariaDB. A MariaDB select
/// used as an INSERT or REPLACE source must stop before `RETURNING`.
pub(crate) fn select_statement_grammar(allow_returning: bool) -> Matchable {
    let mut terminators = vec![
        Ref::new("SetOperatorSegment").to_matchable(),
        Ref::new("UpsertClauseListSegment").to_matchable(),
        Ref::new("WithCheckOptionSegment").to_matchable(),
    ];
    if allow_returning {
        terminators.push(Ref::new("ReturningClauseSegment").to_matchable());
    } else {
        terminators.insert(
            1,
            Ref::new("WithNoSchemaBindingClauseSegment").to_matchable(),
        );
        terminators.insert(2, Ref::new("WithDataClauseSegment").to_matchable());
    }

    Sequence::new(vec![
        Ref::new("SelectClauseSegment").to_matchable(),
        Ref::new("IntoClauseSegment").optional().to_matchable(),
        Ref::new("FromClauseSegment").optional().to_matchable(),
        Ref::new("SelectPartitionClauseSegment")
            .optional()
            .to_matchable(),
        Ref::new("IndexHintClauseSegment").optional().to_matchable(),
        Ref::new("WhereClauseSegment").optional().to_matchable(),
        Ref::new("GroupByClauseSegment").optional().to_matchable(),
        Ref::new("HavingClauseSegment").optional().to_matchable(),
        Ref::new("OverlapsClauseSegment").optional().to_matchable(),
        Ref::new("OrderByClauseSegment").optional().to_matchable(),
        Ref::new("LimitClauseSegment").optional().to_matchable(),
        Ref::new("NamedWindowSegment").optional().to_matchable(),
        Ref::new("IntoClauseSegment").optional().to_matchable(),
        Ref::new("ForClauseSegment").optional().to_matchable(),
    ])
    .terminators(terminators)
    .config(|this| {
        this.parse_mode(ParseMode::GreedyOnceStarted);
    })
    .to_matchable()
}

/// Build the `CREATE TABLE` grammar shared by MySQL and MariaDB. `column_block`
/// is the dialect-specific column list / `AS SELECT` / `LIKE` portion.
pub(crate) fn create_table_grammar(column_block: Matchable) -> Matchable {
    Sequence::new(vec![
        Ref::keyword("CREATE").to_matchable(),
        Ref::new("OrReplaceGrammar").optional().to_matchable(),
        Ref::new("TemporaryTransientGrammar")
            .optional()
            .to_matchable(),
        Ref::keyword("TABLE").to_matchable(),
        Ref::new("IfNotExistsGrammar").optional().to_matchable(),
        Ref::new("TableReferenceSegment").to_matchable(),
        column_block,
        Ref::new("TableEndClauseSegment").optional().to_matchable(),
        create_table_options(),
    ])
    .to_matchable()
}

/// Build the `CREATE [OR REPLACE] USER` grammar. MariaDB permits the optional
/// `OR REPLACE`; MySQL does not.
pub(crate) fn create_user_grammar(allow_or_replace: bool) -> Matchable {
    let mut items: Vec<Matchable> = vec![Ref::keyword("CREATE").to_matchable()];
    if allow_or_replace {
        items.push(Ref::new("OrReplaceGrammar").optional().to_matchable());
    }
    items.push(Ref::keyword("USER").to_matchable());
    items.extend([
        Ref::new("IfNotExistsGrammar").optional().to_matchable(),
        Delimited::new(vec![
            Sequence::new(vec![
                Ref::new("RoleReferenceSegment").to_matchable(),
                Sequence::new(vec![
                    Delimited::new(vec![
                        Sequence::new(vec![
                            Ref::keyword("IDENTIFIED").to_matchable(),
                            one_of(vec![
                                Sequence::new(vec![
                                    Ref::keyword("BY").to_matchable(),
                                    one_of(vec![
                                        Sequence::new(vec![
                                            Ref::keyword("RANDOM").to_matchable(),
                                            Ref::keyword("PASSWORD").to_matchable(),
                                        ])
                                        .to_matchable(),
                                        Ref::new("QuotedLiteralSegment").to_matchable(),
                                    ])
                                    .to_matchable(),
                                ])
                                .to_matchable(),
                                Sequence::new(vec![
                                    Ref::keyword("WITH").to_matchable(),
                                    Ref::new("ObjectReferenceSegment").to_matchable(),
                                    Sequence::new(vec![
                                        one_of(vec![
                                            Sequence::new(vec![
                                                Ref::keyword("BY").to_matchable(),
                                                one_of(vec![
                                                    Sequence::new(vec![
                                                        Ref::keyword("RANDOM").to_matchable(),
                                                        Ref::keyword("PASSWORD").to_matchable(),
                                                    ])
                                                    .to_matchable(),
                                                    Ref::new("QuotedLiteralSegment").to_matchable(),
                                                ])
                                                .to_matchable(),
                                            ])
                                            .to_matchable(),
                                            Sequence::new(vec![
                                                Ref::keyword("AS").to_matchable(),
                                                Ref::new("QuotedLiteralSegment").to_matchable(),
                                            ])
                                            .to_matchable(),
                                            Sequence::new(vec![
                                                Ref::keyword("INITIAL").to_matchable(),
                                                Ref::keyword("AUTHENTICATION").to_matchable(),
                                                Ref::keyword("IDENTIFIED").to_matchable(),
                                                one_of(vec![
                                                    Sequence::new(vec![
                                                        Ref::keyword("BY").to_matchable(),
                                                        one_of(vec![
                                                            Sequence::new(vec![
                                                                Ref::keyword("RANDOM")
                                                                    .to_matchable(),
                                                                Ref::keyword("PASSWORD")
                                                                    .to_matchable(),
                                                            ])
                                                            .to_matchable(),
                                                            Ref::new("QuotedLiteralSegment")
                                                                .to_matchable(),
                                                        ])
                                                        .to_matchable(),
                                                    ])
                                                    .to_matchable(),
                                                    Sequence::new(vec![
                                                        Ref::keyword("WITH").to_matchable(),
                                                        Ref::new("ObjectReferenceSegment")
                                                            .to_matchable(),
                                                        Ref::keyword("AS").to_matchable(),
                                                        Ref::new("QuotedLiteralSegment")
                                                            .to_matchable(),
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
                                ])
                                .to_matchable(),
                            ])
                            .to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .config(|this| this.delimiter(Ref::keyword("AND")))
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .to_matchable(),
        Sequence::new(vec![
            Ref::keyword("DEFAULT").to_matchable(),
            Ref::keyword("ROLE").to_matchable(),
            Delimited::new(vec![Ref::new("RoleReferenceSegment").to_matchable()]).to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        Sequence::new(vec![
            Ref::keyword("REQUIRE").to_matchable(),
            one_of(vec![
                Ref::keyword("NONE").to_matchable(),
                Delimited::new(vec![
                    one_of(vec![
                        Ref::keyword("SSL").to_matchable(),
                        Ref::keyword("X509").to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("CIPHER").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("ISSUER").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                        Sequence::new(vec![
                            Ref::keyword("SUBJECT").to_matchable(),
                            Ref::new("QuotedLiteralSegment").to_matchable(),
                        ])
                        .to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.delimiter(Ref::keyword("AND")))
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        Sequence::new(vec![
            Ref::keyword("WITH").to_matchable(),
            AnyNumberOf::new(vec![
                Sequence::new(vec![
                    one_of(vec![
                        Ref::keyword("MAX_QUERIES_PER_HOUR").to_matchable(),
                        Ref::keyword("MAX_UPDATES_PER_HOUR").to_matchable(),
                        Ref::keyword("MAX_CONNECTIONS_PER_HOUR").to_matchable(),
                        Ref::keyword("MAX_USER_CONNECTIONS").to_matchable(),
                    ])
                    .to_matchable(),
                    Ref::new("NumericLiteralSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        AnyNumberOf::new(vec![
            Sequence::new(vec![
                Ref::keyword("PASSWORD").to_matchable(),
                Ref::keyword("EXPIRE").to_matchable(),
                one_of(vec![
                    Ref::keyword("DEFAULT").to_matchable(),
                    Ref::keyword("NEVER").to_matchable(),
                    Sequence::new(vec![
                        Ref::keyword("INTERVAL").to_matchable(),
                        Ref::new("NumericLiteralSegment").to_matchable(),
                        Ref::keyword("DAY").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("PASSWORD").to_matchable(),
                Ref::keyword("HISTORY").to_matchable(),
                one_of(vec![
                    Ref::keyword("DEFAULT").to_matchable(),
                    Ref::new("NumericLiteralSegment").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("PASSWORD").to_matchable(),
                Ref::keyword("REUSE").to_matchable(),
                Ref::keyword("INTERVAL").to_matchable(),
                one_of(vec![
                    Ref::keyword("DEFAULT").to_matchable(),
                    Sequence::new(vec![
                        Ref::new("NumericLiteralSegment").to_matchable(),
                        Ref::keyword("DAY").to_matchable(),
                    ])
                    .to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("PASSWORD").to_matchable(),
                Ref::keyword("REQUIRE").to_matchable(),
                Ref::keyword("CURRENT").to_matchable(),
                one_of(vec![
                    Ref::keyword("DEFAULT").to_matchable(),
                    Ref::keyword("OPTIONAL").to_matchable(),
                ])
                .config(|this| this.optional())
                .to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("FAILED_LOGIN_ATTEMPTS").to_matchable(),
                Ref::new("NumericLiteralSegment").to_matchable(),
            ])
            .to_matchable(),
            Sequence::new(vec![
                Ref::keyword("PASSWORD_LOCK_TIME").to_matchable(),
                one_of(vec![
                    Ref::new("NumericLiteralSegment").to_matchable(),
                    Ref::keyword("UNBOUNDED").to_matchable(),
                ])
                .to_matchable(),
            ])
            .to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        Sequence::new(vec![
            Ref::keyword("ACCOUNT").to_matchable(),
            one_of(vec![
                Ref::keyword("UNLOCK").to_matchable(),
                Ref::keyword("LOCK").to_matchable(),
            ])
            .to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
        Sequence::new(vec![
            one_of(vec![
                Ref::keyword("COMMENT").to_matchable(),
                Ref::keyword("ATTRIBUTE").to_matchable(),
            ])
            .to_matchable(),
            Ref::new("QuotedLiteralSegment").to_matchable(),
        ])
        .config(|this| this.optional())
        .to_matchable(),
    ]);
    Sequence::new(items).to_matchable()
}
