//! MySQL and MariaDB clients consume commands before sending SQL to the server.
//! Keep their state local to a single script, preserving every byte for source mapping.
use super::{DialectKind, Element, Lexer, SyntaxKind};
use SyntaxKind as Kind;

const CLIENT_SPACE: &[char] = &[' ', '\t', '\u{b}', '\u{c}', '\r'];
const SHORT: [&str; 4] = [r"\d", r"\.", r"\g", r"\G"];

/// Track the next occurrence of each possible boundary. Searching the entire
/// remaining file for a rare delimiter on every token would be quadratic.
struct Boundary {
    text: String,
    offset: usize,
}

impl Boundary {
    fn new(text: &str) -> Self {
        Self {
            text: text.into(),
            offset: 0,
        }
    }

    fn after(&mut self, script: &str, pos: usize) -> usize {
        if self.offset <= pos {
            let start = pos + script[pos..].chars().next().unwrap().len_utf8();
            self.offset = script[start..]
                .find(&self.text)
                .map_or(script.len(), |i| start + i);
        }
        self.offset
    }
}

pub(super) struct Script<'a> {
    sql: &'a str,
    maria: bool,
    pos: usize,
    terminator: Boundary,
    commands: [Boundary; 4],
    statement_start: bool,
    line_start: bool,
    tokens: Vec<Element<'a>>,
}

impl<'a> Script<'a> {
    pub(super) fn new(sql: &'a str, dialect: DialectKind) -> Self {
        Self {
            sql,
            maria: dialect == DialectKind::Mariadb,
            pos: 0,
            terminator: Boundary::new(";"),
            commands: SHORT.map(Boundary::new),
            statement_start: true,
            line_start: true,
            tokens: Vec::new(),
        }
    }

    pub(super) fn lex(
        mut self,
        lexer: &Lexer,
        cache: &mut regex_automata::meta::Cache,
    ) -> Vec<Element<'a>> {
        while self.pos < self.sql.len() {
            let rest = &self.sql[self.pos..];
            if self.statement_start
                && (rest.starts_with(['s', 'S', 'd', 'D']))
                && self.long_command(rest)
            {
                continue;
            }
            if rest.starts_with(&self.terminator.text) {
                self.end(&rest[..self.terminator.text.len()]);
            } else if let Some(cmd) = SHORT.iter().find(|cmd| rest.starts_with(**cmd)) {
                self.push("client_short_command", Kind::ClientShortCommand, &rest[..2]);
                match *cmd {
                    r"\d" => self.delimiter(line(&rest[2..]), true),
                    r"\." => {
                        self.statement_start = true;
                        self.source(line(&rest[2..]));
                    }
                    _ => self.statement_start = true,
                }
            } else if rest.starts_with("--")
                && (self.maria && self.statement_start
                    || rest[2..].starts_with(&self.terminator.text)
                    || rest[2..].starts_with(r"\g")
                    || rest[2..].starts_with(r"\G"))
            {
                self.push(
                    "inline_comment",
                    Kind::InlineComment,
                    if self.maria && self.statement_start {
                        line(rest)
                    } else {
                        &rest[..2]
                    },
                );
            } else {
                self.sql_token(lexer, cache, rest);
            }
        }
        self.tokens
    }

    fn sql_token(&mut self, lexer: &Lexer, cache: &mut regex_automata::meta::Cache, rest: &'a str) {
        let mut matched = lexer.lex_match(rest, cache);
        // Quotes and comments are opaque. Other tokens, even identifiers, can
        // be cut short by a delimiter or a backslash command.
        if !matched.elements.first().is_some_and(|token| {
            matches!(
                token.name,
                "single_quote"
                    | "single_quote_with_n"
                    | "double_quote"
                    | "back_quote"
                    | "inline_comment"
                    | "block_comment"
                    | "dollar_quote"
                    | "dollar_quote_opener"
            )
        }) {
            let mut next = self.terminator.after(self.sql, self.pos);
            for command in &mut self.commands {
                next = next.min(command.after(self.sql, self.pos));
            }
            let end = next - self.pos;
            if end < rest.len() - matched.forward_string.len() || matched.elements.is_empty() {
                matched = lexer.lex_match(&rest[..end], cache);
                if matched.elements.is_empty() {
                    matched = lexer.last_resort_lexer.matches(&rest[..end]);
                }
            }
        }
        if matched.elements.is_empty() {
            self.push(
                "unlexable",
                Kind::Unlexable,
                &rest[..rest.chars().next().unwrap().len_utf8()],
            );
        }
        for element in matched.elements {
            self.pos += element.text.len();
            match element.syntax_kind {
                Kind::Newline => self.line_start = true,
                Kind::InlineComment | Kind::Whitespace => {}
                Kind::BlockComment => self.line_start &= !self.maria,
                _ => {
                    self.statement_start = false;
                    self.line_start = false;
                }
            }
            self.tokens.push(element);
        }
    }

    fn end(&mut self, text: &'a str) {
        if text == ";" {
            self.push("semicolon", Kind::Semicolon, text);
        } else {
            self.push("client_delimiter", Kind::ClientDelimiter, text);
        }
        self.statement_start = true;
    }

    fn long_command(&mut self, rest: &'a str) -> bool {
        let word_len = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
        let word = &rest[..word_len];
        let sets_delimiter = word.eq_ignore_ascii_case("delimiter");
        if !sets_delimiter && !word.eq_ignore_ascii_case("source") {
            return false;
        }
        let arg = line(&rest[word_len..]);
        if !arg.is_empty() && !arg.starts_with([' ', '\t']) {
            return false;
        }
        // Commands collected after other text run at the old delimiter.
        let collected = !self.line_start
            || arg.contains(r"\g")
            || (!sets_delimiter && arg.contains(&self.terminator.text));
        if collected && rest.starts_with(&self.terminator.text) {
            return false;
        }
        self.push("word", Kind::Word, word);
        let mut old_end = None;
        let mut argument = arg;
        if collected {
            self.statement_start = false;
            let stop = SHORT
                .iter()
                .copied()
                .chain([self.terminator.text.as_str()])
                .filter_map(|part| arg.find(part))
                .min()
                .unwrap_or(arg.len());
            argument = &arg[..stop];
            if !arg[stop..].starts_with(&self.terminator.text) || argument.contains('\\') {
                self.padded(
                    "client_command_misread",
                    Kind::ClientCommandMisread,
                    argument,
                );
                return true;
            }
            old_end = Some(&arg[stop..stop + self.terminator.text.len()]);
        }
        if sets_delimiter {
            self.delimiter(argument, false);
            if let Some(end) = old_end {
                self.end(end);
            }
        } else {
            self.source(argument);
        }
        true
    }

    fn delimiter(&mut self, arg: &'a str, short: bool) {
        let text = self.skip_spaces(arg);
        if text.is_empty() {
            return;
        }
        let (raw, value) = parse_delimiter(text);
        let stop = if short {
            let needle = value.as_deref().unwrap_or(&self.terminator.text);
            text.find(needle).map_or(text.len(), |i| i + needle.len())
        } else {
            text.len()
        };
        let consumed = raw.len().min(stop);
        if let Some(new) = value {
            self.push(
                "delimiter_argument",
                Kind::DelimiterArgument,
                &text[..consumed],
            );
            self.terminator = Boundary::new(&new);
        } else {
            self.push(
                "client_command_rejected",
                Kind::ClientCommandRejected,
                &text[..consumed],
            );
        }
        self.padded(
            "client_command_ignored",
            Kind::ClientCommandIgnored,
            &text[consumed..stop],
        );
    }

    fn source(&mut self, arg: &'a str) {
        if !arg.starts_with(' ') {
            self.padded("client_command_rejected", Kind::ClientCommandRejected, arg);
            return;
        }
        let text = self.skip_spaces(arg);
        let name = text.trim_end_matches(|c: char| c <= ' ');
        self.push("source_file_name", Kind::SourceFileName, name);
        self.padded(
            "client_command_ignored",
            Kind::ClientCommandIgnored,
            &text[name.len()..],
        );
    }

    fn skip_spaces(&mut self, text: &'a str) -> &'a str {
        let trimmed = text.trim_start_matches(CLIENT_SPACE);
        self.push(
            "whitespace",
            Kind::Whitespace,
            &text[..text.len() - trimmed.len()],
        );
        trimmed
    }

    fn padded(&mut self, name: &'static str, kind: Kind, text: &'a str) {
        let trimmed = self.skip_spaces(text);
        let content = trimmed.trim_end_matches(CLIENT_SPACE);
        self.push(name, kind, content);
        self.push("whitespace", Kind::Whitespace, &trimmed[content.len()..]);
    }

    fn push(&mut self, name: &'static str, kind: Kind, text: &'a str) {
        if text.is_empty() {
            return;
        }
        self.tokens.push(Element::new(name, kind, text));
        self.pos += text.len();
        if kind != Kind::Whitespace {
            self.line_start = false;
        }
    }
}

fn line(rest: &str) -> &str {
    rest.split_once('\n')
        .map_or(rest, |(line, _)| line)
        .trim_end_matches('\r')
}

/// The client unescapes an unquoted argument before imposing its 15-byte
/// delimiter limit. Keep the original spelling in the token stream.
fn parse_delimiter(input: &str) -> (&str, Option<String>) {
    let (raw, mut value) = if let Some(quote @ ('\'' | '"' | '`')) = input.chars().next() {
        let Some(end) = input[1..].find(quote) else {
            return (input, None);
        };
        (&input[..end + 2], input[1..end + 1].to_owned())
    } else {
        let mut value = String::new();
        let mut chars = input.char_indices();
        let mut end = input.len();
        while let Some((idx, c)) = chars.next() {
            match c {
                ' ' => {
                    end = idx;
                    break;
                }
                '\\' => value.push(chars.next().map_or('\\', |(_, escaped)| escaped)),
                _ => value.push(c),
            }
        }
        (&input[..end], value)
    };
    if value.is_empty() || value.contains('\\') {
        return (raw, None);
    }
    const MAX_DELIMITER_BYTES: usize = 15;
    if value.len() > MAX_DELIMITER_BYTES {
        value.truncate(value.floor_char_boundary(MAX_DELIMITER_BYTES));
    }
    (raw, (!value.contains(char::is_whitespace)).then_some(value))
}
