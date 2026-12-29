use line_index::{LineIndex, WideEncoding};
use lineage::{Lineage, Node};
use serde::Serialize;
use sqruff_lib::core::config::FluffConfig;
use sqruff_lib::core::linter::core::Linter as SqruffLinter;
use sqruff_lib::templaters::RAW_TEMPLATER;
use sqruff_lib_core::parser::segments::{ErasedSegment, Tables};
use sqruff_lib_core::parser::{IndentationConfig, Parser};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
#[derive(Clone)]
pub struct Diagnostic {
    message: String,
    pub start_line_number: u32,
    pub start_column: u32,
    pub end_line_number: u32,
    pub end_column: u32,
}

#[wasm_bindgen]
impl Diagnostic {
    #[wasm_bindgen(getter)]
    pub fn message(&self) -> String {
        self.message.clone()
    }
}

#[wasm_bindgen]
pub struct Linter {
    base: std::result::Result<SqruffLinter, String>,
}

#[wasm_bindgen]
#[derive(PartialEq, Eq)]
pub enum Tool {
    Format = "Format",
    Cst = "Cst",
    Lineage = "Lineage",
    Templater = "Templater",
    Lexer = "Lexer",
}

#[wasm_bindgen]
#[derive(Default)]
pub struct Result {
    diagnostics: Vec<Diagnostic>,
    secondary: String,
}

impl Result {
    fn error(message: String) -> Self {
        Self {
            secondary: message.clone(),
            diagnostics: vec![Diagnostic {
                message,
                start_line_number: 1,
                start_column: 1,
                end_line_number: 1,
                end_column: 1,
            }],
        }
    }
}

#[wasm_bindgen]
impl Result {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Result {
        Result::default()
    }
}

#[wasm_bindgen]
impl Result {
    #[wasm_bindgen(getter)]
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.diagnostics.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn secondary(&self) -> String {
        self.secondary.clone()
    }
}

#[wasm_bindgen]
impl Linter {
    #[wasm_bindgen(constructor)]
    pub fn new(source: &str) -> Self {
        let base = FluffConfig::try_from_source(source, None)
            .map_err(|err| err.value)
            .and_then(|config| {
                let templater = SqruffLinter::get_templater(&config).unwrap_or(&RAW_TEMPLATER);
                SqruffLinter::new(config, None, Some(templater), true)
            });
        Self { base }
    }

    #[wasm_bindgen]
    pub fn check(&self, sql: &str, tool: Tool) -> Result {
        let base = match &self.base {
            Ok(base) => base,
            Err(message) => return Result::error(message.clone()),
        };
        let line_index = LineIndex::new(sql);
        let tables = Tables::default();
        let parsed = match base.parse_string(&tables, sql, None) {
            Ok(parsed) => parsed,
            Err(err) => return Result::error(err.value),
        };

        let templated = parsed.templated_file.clone();
        let cst = if tool == Tool::Cst {
            parsed.tree.clone()
        } else {
            None
        };

        let result = match base.lint_parsed(&tables, parsed, tool == Tool::Format) {
            Ok(result) => result,
            Err(err) => return Result::error(err.value),
        };
        let position = |offset: usize| {
            let location = line_index.line_col(offset.try_into().unwrap());
            line_index.to_wide(WideEncoding::Utf16, location).unwrap()
        };
        let violations = result.violations();

        let diagnostics = violations
            .iter()
            .map(|violation| {
                let range = result
                    .newline_map()
                    .to_original_range(violation.source_slice.clone());
                let start = position(range.start);
                let end = position(range.end);

                Diagnostic {
                    message: violation.description.clone(),
                    start_line_number: start.line + 1,
                    start_column: start.col + 1,
                    end_line_number: end.line + 1,
                    end_column: end.col + 1,
                }
            })
            .collect();

        let secondary = match tool {
            Tool::Format => result.fix_string(),
            Tool::Cst => cst.unwrap().stringify(false),
            Tool::Lineage => {
                let parser = Parser::new(base.config().get_dialect(), IndentationConfig::default());
                let (tables, node) = Lineage::new(parser, "", sql).build();

                print_tree(&tables, node, "", "", "")
            }
            Tool::Templater => templated.to_yaml(),
            Tool::Lexer => {
                let lexer = base.config().get_dialect().lexer();
                let lex_tables = Tables::default();
                let (segments, _errors) = lexer.lex(&lex_tables, sql);
                format_lexer_output(&segments)
            }
            Tool::__Invalid => String::from("Error: unsupported tool"),
        };

        Result {
            diagnostics,
            secondary,
        }
    }

    #[wasm_bindgen(js_name = semanticTokens)]
    pub fn semantic_tokens(&self, sql: &str) -> Vec<u32> {
        let Ok(base) = &self.base else {
            return Vec::new();
        };
        sqruff_lsp::semantic::semantic_tokens(base, sql, None)
            .into_iter()
            .flat_map(|token| {
                [
                    token.delta_line,
                    token.delta_start,
                    token.length,
                    token.token_type,
                    token.token_modifiers_bitset,
                ]
            })
            .collect()
    }
}

fn print_tree(
    tables: &lineage::ir::Tables,
    node: Node,
    parent_prefix: &str,
    immediate_prefix: &str,
    parent_suffix: &str,
) -> String {
    use std::fmt::Write;

    let node_data = &tables.nodes[node];

    let name = &node_data.name;
    let source = tables.stringify(node_data.source);
    let expression = tables.stringify(node_data.expression);
    let source_name = &node_data.source_name;
    let reference_node_name = &&node_data.reference_node_name;

    let mut string = String::new();

    let _ = writeln!(
        string,
        "{:1$}{parent_prefix}{immediate_prefix}name: {name}",
        "", 0
    );
    let _ = writeln!(
        string,
        "{:1$}{parent_prefix}{immediate_prefix}source: {source}",
        "", 0
    );
    let _ = writeln!(
        string,
        "{:1$}{parent_prefix}{immediate_prefix}expression: {expression}",
        "", 0
    );
    let _ = writeln!(
        string,
        "{:1$}{parent_prefix}{immediate_prefix}source_name: {source_name}",
        "", 0
    );
    let _ = writeln!(
        string,
        "{:1$}{parent_prefix}{immediate_prefix}reference_node_name: {reference_node_name}",
        "", 0
    );

    let mut it = node_data.downstream.iter().peekable();
    let child_prefix = format!("{parent_prefix}{parent_suffix}");

    while let Some(child) = it.next().copied() {
        let ret = match it.peek() {
            None => print_tree(tables, child, &child_prefix, "└─ ", "   "),
            Some(_) => print_tree(tables, child, &child_prefix, "├─ ", "│  "),
        };

        string.push_str(&ret);
    }

    string
}

#[derive(Serialize)]
struct LexerOutput {
    tokens: Vec<Token>,
}

#[derive(Serialize)]
struct Token {
    index: usize,
    #[serde(rename = "type")]
    kind: String,
    raw: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<String>,
}

fn format_lexer_output(segments: &[ErasedSegment]) -> String {
    let tokens: Vec<Token> = segments
        .iter()
        .enumerate()
        .map(|(i, segment)| {
            let position = segment
                .get_position_marker()
                .map(|pos| format!("{}..{}", pos.source_slice.start, pos.source_slice.end));

            Token {
                index: i,
                kind: format!("{:?}", segment.get_type()),
                raw: segment.raw().to_string(),
                position,
            }
        })
        .collect();

    let output = LexerOutput { tokens };
    serde_yaml::to_string(&output).unwrap_or_else(|e| format!("Error serializing: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_config_returns_diagnostics() {
        let sql = "SELECT CAST(x AS UInt64) FROM t;";
        let linter = Linter::new("[sqruff:layout:type:datatype]\nspacing_before = any");
        for tool in [Tool::Format, Tool::Cst] {
            let result = linter.check(sql, tool);
            assert!(result.diagnostics()[0].message().contains("datatype"));
            assert!(result.secondary().contains("datatype"));
        }
        assert!(linter.semantic_tokens(sql).is_empty());

        let linter = Linter::new("[sqruff]\ndialect = ansi");
        let result = linter.check(
            "-- sqruff:rules:capitalisation.types:extended_capitalisation_policy:bogus\nSELECT 1",
            Tool::Format,
        );
        assert!(result.diagnostics()[0].message().contains("bogus"));
    }

    #[test]
    fn diagnostics_use_original_utf16_columns_after_a_bom() {
        let linter = Linter::new("[sqruff]\ndialect = ansi\nrules = CP01\n");
        let result = linter.check("\u{feff}SELECT 'é' from foo\n", Tool::Format);
        let diagnostics = result.diagnostics();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].start_column, 13);
        assert_eq!(diagnostics[0].end_column, 17);
        assert_eq!(result.secondary(), "\u{feff}SELECT 'é' FROM foo\n");
    }
}
