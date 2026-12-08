//! Pure-Rust formatter for PostgreSQL dollar-quoted function / `DO` bodies
//! (PL/pgSQL and `LANGUAGE sql`).
//!
//! Standard SQL parsers treat `$function$ ... $function$` as a single string
//! literal. This module locates PL/pgSQL (and SQL) function bodies in PostgreSQL
//! scripts, structures PL/pgSQL control-flow blocks (`DECLARE`, `BEGIN`, `IF`,
//! `LOOP`, `EXCEPTION`, `CASE`, `END`), and delegates embedded SQL queries and
//! boolean conditions back to `sqruff`'s own PostgreSQL formatter.

use sqruff_lib_core::dialects::init::DialectKind;

use crate::core::linter::core::Linter;

/// Format any PostgreSQL dollar-quoted function / `DO` bodies inside `sql`.
///
/// Only runs when the active dialect is PostgreSQL. Any statement that `sqruff`
/// cannot parse cleanly falls back to safe whitespace normalization so user code
/// is never corrupted.
pub fn format_plpgsql_bodies(linter: &Linter, sql: &str) -> String {
    if linter.config().dialect_kind() != DialectKind::Postgres || !sql.contains('$') {
        return sql.to_string();
    }

    let uses_crlf = sql.contains("\r\n");
    let normalised = if uses_crlf {
        sql.replace("\r\n", "\n")
    } else {
        sql.to_string()
    };

    let spans = find_dollar_quoted_bodies(&normalised);
    if spans.is_empty() {
        return sql.to_string();
    }

    let cfg = FormatStyle::from_linter(linter);
    let mut out = String::with_capacity(normalised.len() + 128);
    let mut cursor = 0;

    for span in spans {
        out.push_str(&normalised[cursor..span.inner_start]);
        let body = &normalised[span.inner_start..span.inner_end];
        let formatted = match span.kind {
            BodyKind::PlPgSql => format_plpgsql_body(linter, body, &cfg),
            BodyKind::Sql => format_sql_body(linter, body),
        };
        if formatted.is_empty() {
            out.push_str(body);
        } else {
            out.push('\n');
            out.push_str(&formatted);
            if !formatted.ends_with('\n') {
                out.push('\n');
            }
        }
        cursor = span.inner_end;
    }
    out.push_str(&normalised[cursor..]);

    if uses_crlf {
        out.replace('\n', "\r\n")
    } else {
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BodyKind {
    PlPgSql,
    Sql,
}

#[derive(Debug)]
struct BodySpan {
    inner_start: usize,
    inner_end: usize,
    kind: BodyKind,
}

#[derive(Clone, Debug)]
struct FormatStyle {
    indent_unit: String,
    max_line_length: usize,
}

impl FormatStyle {
    fn from_linter(linter: &Linter) -> Self {
        let config = linter.config();
        let tab_space_size = config
            .get("tab_space_size", "indentation")
            .as_int()
            .unwrap_or(4)
            .max(1) as usize;
        let indent_unit = match config.get("indent_unit", "indentation").as_string() {
            Some("tab") => "\t".to_string(),
            _ => " ".repeat(tab_space_size),
        };
        let max_line_length = config
            .get("max_line_length", "core")
            .as_int()
            .unwrap_or(80)
            .max(40) as usize;
        Self {
            indent_unit,
            max_line_length,
        }
    }

    fn indent(&self, level: usize) -> String {
        self.indent_unit.repeat(level)
    }

    fn indent_width(&self, level: usize) -> usize {
        if self.indent_unit == "\t" {
            level * 4
        } else {
            level * self.indent_unit.len()
        }
    }
}

// ---------------------------------------------------------------------------
// Top-level SQL scanner: locate PL/pgSQL / SQL dollar-quoted bodies
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokKind {
    Word,
    Number,
    SingleQuoted,
    DoubleQuoted,
    DollarQuoted { tag_len: usize },
    LineComment,
    BlockComment,
    Label,
    LParen,
    RParen,
    Semicolon,
    Comma,
    Operator,
    Newline,
    Whitespace,
}

#[derive(Clone, Debug)]
struct Tok {
    kind: TokKind,
    start: usize,
    end: usize,
}

impl Tok {
    fn text<'a>(&self, src: &'a str) -> &'a str {
        &src[self.start..self.end]
    }

    fn is_trivia(&self) -> bool {
        matches!(
            self.kind,
            TokKind::Whitespace | TokKind::Newline | TokKind::LineComment | TokKind::BlockComment
        )
    }

    fn is_word_ci(&self, src: &str, kw: &str) -> bool {
        self.kind == TokKind::Word && self.text(src).eq_ignore_ascii_case(kw)
    }
}

fn lex(src: &str) -> Vec<Tok> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut toks = Vec::new();

    while i < len {
        let b = bytes[i];

        // Newline
        if b == b'\n' {
            toks.push(Tok {
                kind: TokKind::Newline,
                start: i,
                end: i + 1,
            });
            i += 1;
            continue;
        }
        if b == b'\r' {
            let end = if i + 1 < len && bytes[i + 1] == b'\n' {
                i + 2
            } else {
                i + 1
            };
            toks.push(Tok {
                kind: TokKind::Newline,
                start: i,
                end,
            });
            i = end;
            continue;
        }

        // Horizontal whitespace
        if b == b' ' || b == b'\t' {
            let start = i;
            while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') {
                i += 1;
            }
            toks.push(Tok {
                kind: TokKind::Whitespace,
                start,
                end: i,
            });
            continue;
        }

        // Line comment: -- ...
        if b == b'-' && i + 1 < len && bytes[i + 1] == b'-' {
            let start = i;
            i += 2;
            while i < len && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
            toks.push(Tok {
                kind: TokKind::LineComment,
                start,
                end: i,
            });
            continue;
        }

        // Block comment: /* ... */ (PostgreSQL supports nested block comments)
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            let mut depth = 1usize;
            while i < len && depth > 0 {
                if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            toks.push(Tok {
                kind: TokKind::BlockComment,
                start,
                end: i,
            });
            continue;
        }

        // PL/pgSQL label: <<ident>>
        if b == b'<' && i + 1 < len && bytes[i + 1] == b'<' {
            let mut j = i + 2;
            if j < len && (bytes[j].is_ascii_alphabetic() || bytes[j] == b'_') {
                while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                    j += 1;
                }
                if j + 1 < len && bytes[j] == b'>' && bytes[j + 1] == b'>' {
                    toks.push(Tok {
                        kind: TokKind::Label,
                        start: i,
                        end: j + 2,
                    });
                    i = j + 2;
                    continue;
                }
            }
        }

        // Escape string literal: E'...' / e'...'
        if (b == b'E' || b == b'e') && i + 1 < len && bytes[i + 1] == b'\'' {
            let start = i;
            i += 2;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else if bytes[i] == b'\'' {
                    i += 1;
                    if i < len && bytes[i] == b'\'' {
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            toks.push(Tok {
                kind: TokKind::SingleQuoted,
                start,
                end: i,
            });
            continue;
        }

        // Single-quoted string literal: '...'
        if b == b'\'' {
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\'' {
                    i += 1;
                    if i < len && bytes[i] == b'\'' {
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            toks.push(Tok {
                kind: TokKind::SingleQuoted,
                start,
                end: i,
            });
            continue;
        }

        // Double-quoted identifier: "..."
        if b == b'"' {
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'"' {
                    i += 1;
                    if i < len && bytes[i] == b'"' {
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            toks.push(Tok {
                kind: TokKind::DoubleQuoted,
                start,
                end: i,
            });
            continue;
        }

        // Dollar-quoted string: $tag$...$tag$
        if b == b'$' {
            if let Some(tag_end) = scan_dollar_tag(bytes, i) {
                let tag = &src[i..tag_end];
                if let Some(rel_close) = src[tag_end..].find(tag) {
                    let close_end = tag_end + rel_close + tag.len();
                    toks.push(Tok {
                        kind: TokKind::DollarQuoted { tag_len: tag.len() },
                        start: i,
                        end: close_end,
                    });
                    i = close_end;
                    continue;
                }
            }
        }

        // Parentheses, semicolon, comma
        if b == b'(' {
            toks.push(Tok {
                kind: TokKind::LParen,
                start: i,
                end: i + 1,
            });
            i += 1;
            continue;
        }
        if b == b')' {
            toks.push(Tok {
                kind: TokKind::RParen,
                start: i,
                end: i + 1,
            });
            i += 1;
            continue;
        }
        if b == b';' {
            toks.push(Tok {
                kind: TokKind::Semicolon,
                start: i,
                end: i + 1,
            });
            i += 1;
            continue;
        }
        if b == b',' {
            toks.push(Tok {
                kind: TokKind::Comma,
                start: i,
                end: i + 1,
            });
            i += 1;
            continue;
        }

        // Numbers (including scientific notation like 1e28 and decimals)
        if b.is_ascii_digit() {
            let start = i;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < len && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                i += 1;
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
                let mut j = i + 1;
                if j < len && (bytes[j] == b'+' || bytes[j] == b'-') {
                    j += 1;
                }
                if j < len && bytes[j].is_ascii_digit() {
                    i = j;
                    while i < len && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            toks.push(Tok {
                kind: TokKind::Number,
                start,
                end: i,
            });
            continue;
        }

        // Words (ASCII or Unicode identifiers/keywords)
        if b.is_ascii_alphabetic() || b == b'_' || b >= 0x80 {
            let start = i;
            let ch = src[i..].chars().next().unwrap();
            i += ch.len_utf8();
            while i < len {
                let c = src[i..].chars().next().unwrap();
                if c.is_alphanumeric() || c == '_' || c == '$' {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            toks.push(Tok {
                kind: TokKind::Word,
                start,
                end: i,
            });
            continue;
        }

        // Multi-char operators
        let start = i;
        let two = if i + 1 < len { &bytes[i..i + 2] } else { &[] };
        let three = if i + 2 < len { &bytes[i..i + 3] } else { &[] };
        if matches!(three, b"->>" | b"#>>") {
            i += 3;
        } else if matches!(
            two,
            b":="
                | b"::"
                | b"||"
                | b">="
                | b"<="
                | b"<>"
                | b"!="
                | b"->"
                | b"#>"
                | b"@>"
                | b"<@"
                | b"?&"
                | b"?|"
                | b"=>"
                | b".."
        ) {
            i += 2;
        } else {
            let ch = src[i..].chars().next().unwrap();
            i += ch.len_utf8();
        }
        toks.push(Tok {
            kind: TokKind::Operator,
            start,
            end: i,
        });
    }

    toks
}

fn scan_dollar_tag(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'$') {
        return None;
    }
    let mut i = start + 1;
    if i < bytes.len() && bytes[i] == b'$' {
        return Some(i + 1);
    }
    if i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
        i += 1;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'$' {
            return Some(i + 1);
        }
    }
    None
}

fn find_dollar_quoted_bodies(src: &str) -> Vec<BodySpan> {
    let toks = lex(src);
    let mut spans = Vec::new();

    // Split top-level tokens into `;`-delimited statements.
    let mut stmt_start = 0;
    let mut paren_depth = 0usize;

    for idx in 0..=toks.len() {
        let is_end =
            idx == toks.len() || (paren_depth == 0 && toks[idx].kind == TokKind::Semicolon);

        if idx < toks.len() {
            match toks[idx].kind {
                TokKind::LParen => paren_depth += 1,
                TokKind::RParen => paren_depth = paren_depth.saturating_sub(1),
                _ => {}
            }
        }

        if is_end {
            let stmt = &toks[stmt_start..idx];
            inspect_statement_for_body(src, stmt, &mut spans);
            stmt_start = idx + 1;
        }
    }

    spans
}

fn inspect_statement_for_body(src: &str, stmt: &[Tok], out: &mut Vec<BodySpan>) {
    let sig: Vec<&Tok> = stmt.iter().filter(|t| !t.is_trivia()).collect();
    if sig.is_empty() {
        return;
    }

    // Check for `DO [LANGUAGE plpgsql] $tag$ ... $tag$`
    if sig[0].is_word_ci(src, "DO") {
        let mut lang: Option<&str> = None;
        for w in sig.windows(2) {
            if w[0].is_word_ci(src, "LANGUAGE") {
                lang = Some(w[1].text(src).trim_matches('\''));
            }
        }
        let kind = match lang {
            None => Some(BodyKind::PlPgSql),
            Some(l) if l.eq_ignore_ascii_case("plpgsql") => Some(BodyKind::PlPgSql),
            Some(l) if l.eq_ignore_ascii_case("sql") => Some(BodyKind::Sql),
            _ => None,
        };
        if let Some(kind) = kind {
            for t in &sig {
                if let TokKind::DollarQuoted { tag_len } = t.kind {
                    out.push(BodySpan {
                        inner_start: t.start + tag_len,
                        inner_end: t.end - tag_len,
                        kind,
                    });
                    break;
                }
            }
        }
        return;
    }

    // Check for `CREATE [OR REPLACE] FUNCTION / PROCEDURE ... LANGUAGE plpgsql|sql ... AS $tag$...$tag$`
    let is_create_routine = sig[0].is_word_ci(src, "CREATE")
        && sig
            .iter()
            .take(5)
            .any(|t| t.is_word_ci(src, "FUNCTION") || t.is_word_ci(src, "PROCEDURE"));
    if !is_create_routine {
        return;
    }

    let mut lang: Option<&str> = None;
    for w in sig.windows(2) {
        if w[0].is_word_ci(src, "LANGUAGE") {
            lang = Some(w[1].text(src).trim_matches('\''));
        }
    }
    let kind = match lang {
        Some(l) if l.eq_ignore_ascii_case("plpgsql") => BodyKind::PlPgSql,
        Some(l) if l.eq_ignore_ascii_case("sql") => BodyKind::Sql,
        _ => return,
    };

    for w in sig.windows(2) {
        if w[0].is_word_ci(src, "AS") {
            if let TokKind::DollarQuoted { tag_len } = w[1].kind {
                out.push(BodySpan {
                    inner_start: w[1].start + tag_len,
                    inner_end: w[1].end - tag_len,
                    kind,
                });
                break;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Formatting `LANGUAGE sql` body directly with sqruff
// ---------------------------------------------------------------------------

fn format_sql_body(linter: &Linter, body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    format_sql_with_sqruff(linter, trimmed)
        .unwrap_or_else(|| trimmed.to_string())
        .trim_end_matches('\n')
        .to_string()
}

// ---------------------------------------------------------------------------
// Formatting `LANGUAGE plpgsql` body
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum Block {
    Declare {
        base: usize,
    },
    Begin {
        base: usize,
        in_exception: bool,
        in_when: bool,
    },
    If {
        base: usize,
    },
    Loop {
        base: usize,
    },
    Case {
        base: usize,
        in_when: bool,
    },
}

impl Block {
    fn body_indent(&self) -> usize {
        match *self {
            Block::Declare { base } => base + 1,
            Block::Begin {
                base,
                in_exception,
                in_when,
            } => {
                if in_exception {
                    if in_when { base + 2 } else { base + 1 }
                } else {
                    base + 1
                }
            }
            Block::If { base } | Block::Loop { base } => base + 1,
            Block::Case { base, in_when } => {
                if in_when {
                    base + 2
                } else {
                    base + 1
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PrevKind {
    Start,
    BlockOpen,
    Comment,
    SimpleStmt,
    MultiLineOrBlockEnd,
}

fn format_plpgsql_body(linter: &Linter, body: &str, cfg: &FormatStyle) -> String {
    let toks = lex(body);
    let len = toks.len();
    let mut i = 0;

    let mut blocks: Vec<Block> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let mut prev = PrevKind::Start;

    let current_indent =
        |blocks: &[Block]| -> usize { blocks.last().map_or(0, Block::body_indent) };

    while i < len {
        // Skip whitespace and newlines.
        while i < len && matches!(toks[i].kind, TokKind::Whitespace | TokKind::Newline) {
            i += 1;
        }
        if i >= len {
            break;
        }

        // Standalone comments.
        if matches!(toks[i].kind, TokKind::LineComment | TokKind::BlockComment) {
            let level = current_indent(&blocks);
            if matches!(prev, PrevKind::SimpleStmt | PrevKind::MultiLineOrBlockEnd) {
                lines.push(String::new());
            }
            let comment = toks[i].text(body).trim_end();
            for c_line in comment.lines() {
                let c_trim = c_line.trim();
                if c_trim.is_empty() {
                    lines.push(String::new());
                } else {
                    lines.push(format!("{}{}", cfg.indent(level), c_trim));
                }
            }
            prev = PrevKind::Comment;
            i += 1;
            continue;
        }

        // PL/pgSQL label: <<label>>
        if toks[i].kind == TokKind::Label {
            let level = current_indent(&blocks);
            lines.push(format!("{}{}", cfg.indent(level), toks[i].text(body)));
            prev = PrevKind::BlockOpen;
            i += 1;
            continue;
        }

        // Inside DECLARE section: either `BEGIN` ends DECLARE, or read a variable declaration until `;`.
        if matches!(blocks.last(), Some(Block::Declare { .. })) {
            if toks[i].is_word_ci(body, "BEGIN") {
                if let Some(Block::Declare { base }) = blocks.pop() {
                    lines.push(format!("{}BEGIN", cfg.indent(base)));
                    blocks.push(Block::Begin {
                        base,
                        in_exception: false,
                        in_when: false,
                    });
                    prev = PrevKind::BlockOpen;
                    i += 1;
                    continue;
                }
            }
            let level = current_indent(&blocks);
            let start = toks[i].start;
            let (end_idx, end_byte) = consume_until_semicolon(&toks, i);
            let decl = &body[start..end_byte];
            let formatted = format_declaration(decl);
            lines.push(format!("{}{}", cfg.indent(level), formatted));
            prev = PrevKind::SimpleStmt;
            i = end_idx;
            continue;
        }

        // `DECLARE`
        if toks[i].is_word_ci(body, "DECLARE") {
            let base = current_indent(&blocks);
            if matches!(prev, PrevKind::SimpleStmt | PrevKind::MultiLineOrBlockEnd) {
                lines.push(String::new());
            }
            lines.push(format!("{}DECLARE", cfg.indent(base)));
            blocks.push(Block::Declare { base });
            prev = PrevKind::BlockOpen;
            i += 1;
            continue;
        }

        // `BEGIN` (block start, not `BEGIN WORK;` / `BEGIN TRANSACTION;` / `BEGIN;`)
        if toks[i].is_word_ci(body, "BEGIN") {
            let next = peek_sig(&toks, i + 1);
            let is_tx = next.is_some_and(|n| {
                n.kind == TokKind::Semicolon
                    || n.is_word_ci(body, "WORK")
                    || n.is_word_ci(body, "TRANSACTION")
            });
            if !is_tx {
                let base = current_indent(&blocks);
                if matches!(prev, PrevKind::SimpleStmt | PrevKind::MultiLineOrBlockEnd) {
                    lines.push(String::new());
                }
                lines.push(format!("{}BEGIN", cfg.indent(base)));
                blocks.push(Block::Begin {
                    base,
                    in_exception: false,
                    in_when: false,
                });
                prev = PrevKind::BlockOpen;
                i += 1;
                continue;
            }
        }

        // `EXCEPTION`
        if toks[i].is_word_ci(body, "EXCEPTION") {
            if let Some(Block::Begin {
                base,
                in_exception,
                in_when,
            }) = blocks.last_mut()
            {
                let b = *base;
                *in_exception = true;
                *in_when = false;
                lines.push(format!("{}EXCEPTION", cfg.indent(b)));
                prev = PrevKind::BlockOpen;
                i += 1;
                continue;
            }
        }

        // `WHEN ... THEN` (inside `EXCEPTION` or PL/pgSQL `CASE`)
        if toks[i].is_word_ci(body, "WHEN") {
            let base_opt = match blocks.last_mut() {
                Some(Block::Begin {
                    base,
                    in_exception: true,
                    in_when,
                }) => {
                    *in_when = true;
                    Some(*base + 1)
                }
                Some(Block::Case { base, in_when }) => {
                    *in_when = true;
                    Some(*base + 1)
                }
                _ => None,
            };
            if let Some(when_level) = base_opt {
                if let Some((cond_start, cond_end, next_i)) =
                    consume_until_keyword(body, &toks, i + 1, "THEN")
                {
                    let cond = normalize_inline_expr(&body[cond_start..cond_end]);
                    lines.push(format!("{}WHEN {} THEN", cfg.indent(when_level), cond));
                    prev = PrevKind::BlockOpen;
                    i = next_i;
                    continue;
                }
            }
        }

        // `IF <cond> THEN`
        if toks[i].is_word_ci(body, "IF") {
            if let Some((cond_start, cond_end, next_i)) =
                consume_until_keyword(body, &toks, i + 1, "THEN")
            {
                let base = current_indent(&blocks);
                if matches!(prev, PrevKind::MultiLineOrBlockEnd) {
                    lines.push(String::new());
                }
                let cond_raw = body[cond_start..cond_end].trim();
                emit_cond_header(linter, "IF", "THEN", cond_raw, base, cfg, &mut lines);
                blocks.push(Block::If { base });
                prev = PrevKind::BlockOpen;
                i = next_i;
                continue;
            }
        }

        // `ELSIF` / `ELSEIF`
        if toks[i].is_word_ci(body, "ELSIF") || toks[i].is_word_ci(body, "ELSEIF") {
            if let Some((cond_start, cond_end, next_i)) =
                consume_until_keyword(body, &toks, i + 1, "THEN")
            {
                let base = match blocks.last() {
                    Some(Block::If { base }) => *base,
                    _ => current_indent(&blocks).saturating_sub(1),
                };
                let cond_raw = body[cond_start..cond_end].trim();
                emit_cond_header(linter, "ELSIF", "THEN", cond_raw, base, cfg, &mut lines);
                prev = PrevKind::BlockOpen;
                i = next_i;
                continue;
            }
        }

        // `ELSE`
        if toks[i].is_word_ci(body, "ELSE") {
            let else_level = match blocks.last_mut() {
                Some(Block::If { base }) => *base,
                Some(Block::Case { base, in_when }) => {
                    *in_when = true;
                    *base + 1
                }
                _ => current_indent(&blocks).saturating_sub(1),
            };
            lines.push(format!("{}ELSE", cfg.indent(else_level)));
            prev = PrevKind::BlockOpen;
            i += 1;
            continue;
        }

        // `LOOP`
        if toks[i].is_word_ci(body, "LOOP") {
            let base = current_indent(&blocks);
            if matches!(prev, PrevKind::MultiLineOrBlockEnd) {
                lines.push(String::new());
            }
            lines.push(format!("{}LOOP", cfg.indent(base)));
            blocks.push(Block::Loop { base });
            prev = PrevKind::BlockOpen;
            i += 1;
            continue;
        }

        // `WHILE <cond> LOOP`
        if toks[i].is_word_ci(body, "WHILE") {
            if let Some((cond_start, cond_end, next_i)) =
                consume_until_keyword(body, &toks, i + 1, "LOOP")
            {
                let base = current_indent(&blocks);
                if matches!(prev, PrevKind::MultiLineOrBlockEnd) {
                    lines.push(String::new());
                }
                let cond_raw = body[cond_start..cond_end].trim();
                emit_cond_header(linter, "WHILE", "LOOP", cond_raw, base, cfg, &mut lines);
                blocks.push(Block::Loop { base });
                prev = PrevKind::BlockOpen;
                i = next_i;
                continue;
            }
        }

        // `FOR ... LOOP` / `FOREACH ... LOOP`
        if toks[i].is_word_ci(body, "FOR") || toks[i].is_word_ci(body, "FOREACH") {
            let kw = if toks[i].is_word_ci(body, "FOREACH") {
                "FOREACH"
            } else {
                "FOR"
            };
            if let Some((hdr_start, hdr_end, next_i)) =
                consume_until_keyword(body, &toks, i + 1, "LOOP")
            {
                let base = current_indent(&blocks);
                if matches!(prev, PrevKind::MultiLineOrBlockEnd) {
                    lines.push(String::new());
                }
                let header = normalize_inline_expr(&body[hdr_start..hdr_end]);
                lines.push(format!("{}{} {} LOOP", cfg.indent(base), kw, header));
                blocks.push(Block::Loop { base });
                prev = PrevKind::BlockOpen;
                i = next_i;
                continue;
            }
        }

        // PL/pgSQL `CASE` statement (at statement start)
        if toks[i].is_word_ci(body, "CASE") {
            let base = current_indent(&blocks);
            if matches!(prev, PrevKind::MultiLineOrBlockEnd) {
                lines.push(String::new());
            }
            // Optional selector expression before `WHEN`
            if let Some((sel_start, sel_end, when_idx)) =
                find_keyword_before(body, &toks, i + 1, "WHEN")
            {
                let sel = body[sel_start..sel_end].trim();
                if sel.is_empty() {
                    lines.push(format!("{}CASE", cfg.indent(base)));
                } else {
                    lines.push(format!(
                        "{}CASE {}",
                        cfg.indent(base),
                        normalize_inline_expr(sel)
                    ));
                }
                blocks.push(Block::Case {
                    base,
                    in_when: false,
                });
                prev = PrevKind::BlockOpen;
                i = when_idx;
                continue;
            }
        }

        // `END [IF | LOOP | CASE] [label] [;]`
        if toks[i].is_word_ci(body, "END") {
            let next = peek_sig(&toks, i + 1);
            if let Some(n) = next {
                if n.is_word_ci(body, "IF") {
                    let base = pop_matching(&mut blocks, |b| matches!(b, Block::If { .. }))
                        .unwrap_or_else(|| current_indent(&blocks).saturating_sub(1));
                    let (end_idx, _) = consume_until_semicolon(&toks, i);
                    lines.push(format!("{}END IF;", cfg.indent(base)));
                    prev = PrevKind::MultiLineOrBlockEnd;
                    i = end_idx;
                    continue;
                }
                if n.is_word_ci(body, "LOOP") {
                    let base = pop_matching(&mut blocks, |b| matches!(b, Block::Loop { .. }))
                        .unwrap_or_else(|| current_indent(&blocks).saturating_sub(1));
                    let start = toks[i].start;
                    let (end_idx, end_byte) = consume_until_semicolon(&toks, i);
                    let raw = normalize_end_clause(&body[start..end_byte], "END LOOP");
                    lines.push(format!("{}{}", cfg.indent(base), raw));
                    prev = PrevKind::MultiLineOrBlockEnd;
                    i = end_idx;
                    continue;
                }
                if n.is_word_ci(body, "CASE") {
                    let base = pop_matching(&mut blocks, |b| matches!(b, Block::Case { .. }))
                        .unwrap_or_else(|| current_indent(&blocks).saturating_sub(1));
                    let (end_idx, _) = consume_until_semicolon(&toks, i);
                    lines.push(format!("{}END CASE;", cfg.indent(base)));
                    prev = PrevKind::MultiLineOrBlockEnd;
                    i = end_idx;
                    continue;
                }
            }

            // Block-closing `END [label][;]`
            let base = pop_matching(&mut blocks, |b| matches!(b, Block::Begin { .. })).unwrap_or(0);
            let mut j = i + 1;
            let mut label: Option<&str> = None;
            let mut has_semi = false;
            while j < len && matches!(toks[j].kind, TokKind::Whitespace | TokKind::Newline) {
                j += 1;
            }
            if j < len && toks[j].kind == TokKind::Word {
                label = Some(toks[j].text(body));
                j += 1;
                while j < len && matches!(toks[j].kind, TokKind::Whitespace | TokKind::Newline) {
                    j += 1;
                }
            }
            if j < len && toks[j].kind == TokKind::Semicolon {
                has_semi = true;
                j += 1;
            }
            let mut end_str = String::from("END");
            if let Some(lbl) = label {
                end_str.push(' ');
                end_str.push_str(lbl);
            }
            if has_semi {
                end_str.push(';');
            }
            lines.push(format!("{}{}", cfg.indent(base), end_str));
            prev = PrevKind::MultiLineOrBlockEnd;
            i = j;
            continue;
        }

        // Regular `;`-terminated statement
        let level = current_indent(&blocks);
        let start = toks[i].start;
        let (end_idx, end_byte) = consume_until_semicolon(&toks, i);
        let stmt_raw = body[start..end_byte].trim();

        let formatted = format_plpgsql_statement(linter, stmt_raw, level, cfg);
        let is_multiline = formatted.contains('\n');

        if is_multiline && matches!(prev, PrevKind::SimpleStmt | PrevKind::MultiLineOrBlockEnd) {
            lines.push(String::new());
        } else if !is_multiline && matches!(prev, PrevKind::MultiLineOrBlockEnd) {
            lines.push(String::new());
        }

        for line in formatted.lines() {
            if line.trim().is_empty() {
                lines.push(String::new());
            } else {
                lines.push(format!("{}{}", cfg.indent(level), line));
            }
        }

        prev = if is_multiline {
            PrevKind::MultiLineOrBlockEnd
        } else {
            PrevKind::SimpleStmt
        };
        i = end_idx;
    }

    // Trim leading/trailing blank lines and collapse consecutive blank lines.
    let mut cleaned: Vec<String> = Vec::with_capacity(lines.len());
    for line in lines {
        let is_blank = line.trim().is_empty();
        if is_blank {
            if cleaned.last().is_some_and(|l| !l.is_empty()) {
                cleaned.push(String::new());
            }
        } else {
            cleaned.push(line);
        }
    }
    while cleaned.last().is_some_and(|l| l.is_empty()) {
        cleaned.pop();
    }

    cleaned.join("\n")
}

fn pop_matching(blocks: &mut Vec<Block>, pred: impl Fn(&Block) -> bool) -> Option<usize> {
    if let Some(pos) = blocks.iter().rposition(pred) {
        let popped = blocks.remove(pos);
        // Also drop any unclosed inner blocks above it (defensive).
        blocks.truncate(pos);
        let base = match popped {
            Block::Declare { base }
            | Block::Begin { base, .. }
            | Block::If { base }
            | Block::Loop { base }
            | Block::Case { base, .. } => base,
        };
        Some(base)
    } else {
        None
    }
}

fn peek_sig(toks: &[Tok], mut idx: usize) -> Option<&Tok> {
    while idx < toks.len() {
        if !toks[idx].is_trivia() {
            return Some(&toks[idx]);
        }
        idx += 1;
    }
    None
}

fn consume_until_semicolon(toks: &[Tok], mut idx: usize) -> (usize, usize) {
    let mut paren = 0usize;
    while idx < toks.len() {
        match toks[idx].kind {
            TokKind::LParen => paren += 1,
            TokKind::RParen => paren = paren.saturating_sub(1),
            TokKind::Semicolon if paren == 0 => {
                let end_byte = toks[idx].end;
                return (idx + 1, end_byte);
            }
            _ => {}
        }
        idx += 1;
    }
    let end_byte = toks.last().map_or(0, |t| t.end);
    (toks.len(), end_byte)
}

/// Consume tokens until top-level keyword `target` (respecting parentheses and
/// nested SQL `CASE ... END`). Returns `(content_start_byte, content_end_byte,
/// index_after_target)`.
fn consume_until_keyword(
    src: &str,
    toks: &[Tok],
    start_idx: usize,
    target: &str,
) -> Option<(usize, usize, usize)> {
    let mut idx = start_idx;
    while idx < toks.len() && matches!(toks[idx].kind, TokKind::Whitespace | TokKind::Newline) {
        idx += 1;
    }
    if idx >= toks.len() {
        return None;
    }
    let content_start = toks[idx].start;
    let mut paren = 0usize;
    let mut case_depth = 0usize;

    while idx < toks.len() {
        match toks[idx].kind {
            TokKind::LParen => paren += 1,
            TokKind::RParen => paren = paren.saturating_sub(1),
            TokKind::Word if paren == 0 => {
                if case_depth == 0 && toks[idx].is_word_ci(src, target) {
                    let content_end = toks[idx].start;
                    return Some((content_start, content_end, idx + 1));
                }
                if toks[idx].is_word_ci(src, "CASE") {
                    case_depth += 1;
                } else if toks[idx].is_word_ci(src, "END") {
                    case_depth = case_depth.saturating_sub(1);
                }
            }
            TokKind::Semicolon if paren == 0 => return None,
            _ => {}
        }
        idx += 1;
    }
    None
}

/// Like `consume_until_keyword`, but returns the index OF `target` (does not consume it).
fn find_keyword_before(
    src: &str,
    toks: &[Tok],
    start_idx: usize,
    target: &str,
) -> Option<(usize, usize, usize)> {
    let (s, e, after) = consume_until_keyword(src, toks, start_idx, target)?;
    Some((s, e, after - 1))
}

// ---------------------------------------------------------------------------
// Statement & condition formatters delegating to `sqruff`
// ---------------------------------------------------------------------------

/// Collapse redundant whitespace/newlines in a SQL snippet before passing it to
/// `sqruff`, while preserving string literals, quoted identifiers, dollar-quoted
/// literals, and comments (including newlines after `--` line comments).
///
/// Because `sqruff` preserves existing line breaks in places like `func(\n)` or
/// `THEN\n  TRUE`, collapsing stale breaks first lets `sqruff` reflow cleanly
/// according to `max_line_length` and layout rules.
fn collapse_sql_newlines(sql: &str) -> String {
    let toks = lex(sql);
    let mut out = String::with_capacity(sql.len());
    let mut pending_space = false;
    let mut pending_newline = false;
    let mut after_line_comment = false;

    for tok in &toks {
        match tok.kind {
            TokKind::Whitespace => {
                if !out.is_empty() {
                    pending_space = true;
                }
            }
            TokKind::Newline => {
                if after_line_comment {
                    out.push('\n');
                    after_line_comment = false;
                    pending_space = false;
                    pending_newline = false;
                } else if !out.is_empty() {
                    pending_newline = true;
                    pending_space = true;
                }
            }
            TokKind::LineComment => {
                if pending_newline {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                } else if pending_space && !out.ends_with('\n') {
                    out.push(' ');
                }
                out.push_str(tok.text(sql));
                after_line_comment = true;
                pending_space = false;
                pending_newline = false;
            }
            TokKind::BlockComment => {
                if pending_newline {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                } else if pending_space && !out.ends_with('\n') {
                    out.push(' ');
                }
                out.push_str(tok.text(sql));
                pending_space = true;
                pending_newline = false;
            }
            _ => {
                if after_line_comment {
                    out.push('\n');
                    after_line_comment = false;
                } else if pending_space && !out.is_empty() && !out.ends_with('\n') {
                    out.push(' ');
                }
                out.push_str(tok.text(sql));
                pending_space = false;
                pending_newline = false;
            }
        }
    }

    out
}

fn format_sql_with_sqruff(linter: &Linter, sql: &str) -> Option<String> {
    let collapsed = collapse_sql_newlines(sql);
    let linted = linter.lint_string(&collapsed, None, true).ok()?;
    if linted.has_parse_or_templating_errors() {
        return None;
    }
    let fixed = linted.fix_string();
    let trimmed = fixed.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn emit_cond_header(
    linter: &Linter,
    open_kw: &str,
    close_kw: &str,
    cond_raw: &str,
    base: usize,
    cfg: &FormatStyle,
    lines: &mut Vec<String>,
) {
    let formatted_cond = format_sql_condition(linter, cond_raw);
    let indent = cfg.indent(base);
    let base_width = cfg.indent_width(base);

    if !formatted_cond.contains('\n') {
        let single = format!("{open_kw} {formatted_cond} {close_kw}");
        if base_width + single.len() <= cfg.max_line_length {
            lines.push(format!("{indent}{single}"));
            return;
        }
    }

    // Hanging layout for parenthesized conditions such as
    // `EXISTS (SELECT ...)`: keep the opening keyword on the first line and
    // the trailing keyword on the closing `)` line, instead of spending two
    // extra lines on `IF` / `THEN`.
    let cond_lines: Vec<&str> = formatted_cond.lines().collect();
    let hanging = cond_lines.len() > 1
        && is_hanging_condition_start(cond_lines[0])
        && cond_lines
            .last()
            .map(|l| l.trim_end() == ")")
            .unwrap_or(false);
    if hanging {
        let last_idx = cond_lines.len() - 1;
        for (idx, c_line) in cond_lines.iter().enumerate() {
            if idx == 0 {
                lines.push(format!("{indent}{open_kw} {c_line}"));
            } else if idx == last_idx {
                lines.push(format!("{indent}{c_line} {close_kw}"));
            } else {
                lines.push(format!("{indent}{c_line}"));
            }
        }
        return;
    }

    lines.push(format!("{indent}{open_kw}"));
    let inner_indent = cfg.indent(base + 1);
    for c_line in formatted_cond.lines() {
        if c_line.trim().is_empty() {
            lines.push(String::new());
        } else {
            lines.push(format!("{inner_indent}{c_line}"));
        }
    }
    lines.push(format!("{indent}{close_kw}"));
}

/// Whether a multi-line condition can use the compact hanging layout
/// (`IF EXISTS (` ... `) THEN`).
fn is_hanging_condition_start(first_line: &str) -> bool {
    let line = first_line.trim_start();
    line.starts_with("EXISTS (") || line.starts_with("NOT EXISTS (") || line.starts_with('(')
}

fn format_sql_condition(linter: &Linter, cond_raw: &str) -> String {
    let clean_in = dedent_block(cond_raw);
    let wrapper = format!("SELECT 1 WHERE {};", clean_in.trim());
    if let Some(fixed) = format_sql_with_sqruff(linter, &wrapper) {
        if let Some(after_where) = strip_select_one_where(&fixed) {
            let trimmed_end = after_where.trim_end_matches(';').trim_end();
            if !trimmed_end.contains('\n') {
                return trimmed_end.trim().to_string();
            }
            if trimmed_end.starts_with('\n') {
                return dedent_block(trimmed_end);
            }
            if let Some((first, rest)) = trimmed_end.split_once('\n') {
                return format!("{}\n{}", first.trim(), dedent_block(rest));
            }
        }
    }
    normalize_inline_expr(cond_raw)
}

fn strip_select_one_where(fixed: &str) -> Option<&str> {
    let toks = lex(fixed);
    let sig: Vec<&Tok> = toks.iter().filter(|t| !t.is_trivia()).collect();
    if sig.len() >= 3
        && sig[0].is_word_ci(fixed, "SELECT")
        && sig[1].text(fixed) == "1"
        && sig[2].is_word_ci(fixed, "WHERE")
    {
        return Some(&fixed[sig[2].end..]);
    }
    None
}

fn dedent_block(s: &str) -> String {
    let s = s.trim_start_matches('\n');
    let min_indent = s
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    s.lines()
        .map(|l| {
            if l.len() >= min_indent {
                &l[min_indent..]
            } else {
                l.trim_start()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_plpgsql_statement(
    linter: &Linter,
    stmt_raw: &str,
    level: usize,
    cfg: &FormatStyle,
) -> String {
    let toks = lex(stmt_raw);
    let sig: Vec<&Tok> = toks.iter().filter(|t| !t.is_trivia()).collect();
    if sig.is_empty() {
        return String::new();
    }

    let first = sig[0];

    // 1. `RETURN QUERY <sql>;` (excluding `RETURN QUERY EXECUTE ...`)
    if first.is_word_ci(stmt_raw, "RETURN")
        && sig.len() >= 3
        && sig[1].is_word_ci(stmt_raw, "QUERY")
        && !sig[2].is_word_ci(stmt_raw, "EXECUTE")
    {
        let query_part = stmt_raw[sig[2].start..].trim();
        let formatted_query = format_sql_with_sqruff(linter, query_part)
            .unwrap_or_else(|| normalize_inline_expr(query_part));
        let first_line = formatted_query.lines().next().unwrap_or("").trim_end();
        let prefix_width = cfg.indent_width(level) + "RETURN QUERY ".len();
        if !formatted_query.contains('\n') {
            if prefix_width + formatted_query.len() <= cfg.max_line_length {
                return format!("RETURN QUERY {formatted_query}");
            }
            return format!("RETURN QUERY\n{formatted_query}");
        }
        if prefix_width + first_line.len() <= cfg.max_line_length {
            let rest = formatted_query
                .split_once('\n')
                .map(|(_, rest)| rest)
                .unwrap_or("");
            return format!("RETURN QUERY {first_line}\n{rest}");
        }
        return format!("RETURN QUERY\n{formatted_query}");
    }

    // 2. `PERFORM <expr>;` -> format as `SELECT <expr>;`, then restore `PERFORM`
    if first.is_word_ci(stmt_raw, "PERFORM") {
        let rest = &stmt_raw[first.end..];
        let as_select = format!("SELECT{rest}");
        if let Some(fixed) = format_sql_with_sqruff(linter, &as_select) {
            if let Some(rest_fixed) = fixed
                .strip_prefix("SELECT")
                .or_else(|| fixed.strip_prefix("select"))
            {
                return format!("PERFORM{rest_fixed}");
            }
        }
        return normalize_inline_expr(stmt_raw);
    }

    // 3. `SELECT ... INTO [STRICT] <targets> FROM ...;`
    if first.is_word_ci(stmt_raw, "SELECT") {
        if let Some(formatted) = try_format_select_into(linter, stmt_raw) {
            return formatted;
        }
        if let Some(fixed) = format_sql_with_sqruff(linter, stmt_raw) {
            return fixed;
        }
        return normalize_inline_expr(stmt_raw);
    }

    // 4. Standard SQL statements (`WITH`, `INSERT`, `UPDATE`, `DELETE`, `MERGE`, DDL)
    if [
        "WITH", "INSERT", "UPDATE", "DELETE", "MERGE", "CREATE", "ALTER", "DROP", "TRUNCATE",
        "VALUES",
    ]
    .iter()
    .any(|kw| first.is_word_ci(stmt_raw, kw))
    {
        if let Some(fixed) = format_sql_with_sqruff(linter, stmt_raw) {
            return fixed;
        }
        return normalize_inline_expr(stmt_raw);
    }

    // 5. Variable assignment `<lhs> := <rhs>;`
    if let Some((lhs, rhs)) = split_assignment(stmt_raw, &toks) {
        let clean_lhs = normalize_inline_expr(lhs);
        let rhs_no_semi = rhs.trim().trim_end_matches(';').trim();
        let wrapper = format!("SELECT {rhs_no_semi};");
        let clean_rhs = format_sql_with_sqruff(linter, &wrapper)
            .and_then(|f| {
                let f = f.trim_end_matches(';');
                f.strip_prefix("SELECT")
                    .or_else(|| f.strip_prefix("select"))
                    .map(|r| r.trim().to_string())
            })
            .filter(|r| !r.contains('\n'))
            .unwrap_or_else(|| normalize_inline_expr(rhs_no_semi));
        return format!("{clean_lhs} := {clean_rhs};");
    }

    // 6. All other PL/pgSQL statements (`RAISE`, `RETURN`, `EXIT`, `CONTINUE`, `EXECUTE`, ...)
    normalize_inline_expr(stmt_raw)
}

/// Handle PL/pgSQL `SELECT <exprs> INTO [STRICT] <vars> [FROM ...];`.
fn try_format_select_into(linter: &Linter, stmt_raw: &str) -> Option<String> {
    let toks = lex(stmt_raw);
    let mut paren = 0usize;
    let mut into_idx: Option<usize> = None;
    let mut into_end_idx: Option<usize> = None;

    for (idx, tok) in toks.iter().enumerate() {
        match tok.kind {
            TokKind::LParen => paren += 1,
            TokKind::RParen => paren = paren.saturating_sub(1),
            TokKind::Word if paren == 0 => {
                if into_idx.is_none() && tok.is_word_ci(stmt_raw, "INTO") {
                    into_idx = Some(idx);
                } else if into_idx.is_some()
                    && [
                        "FROM",
                        "WHERE",
                        "GROUP",
                        "HAVING",
                        "ORDER",
                        "LIMIT",
                        "FOR",
                        "UNION",
                        "INTERSECT",
                        "EXCEPT",
                    ]
                    .iter()
                    .any(|kw| tok.is_word_ci(stmt_raw, kw))
                {
                    into_end_idx = Some(idx);
                    break;
                }
            }
            TokKind::Semicolon if paren == 0 && into_idx.is_some() => {
                into_end_idx = Some(idx);
                break;
            }
            _ => {}
        }
    }

    let into_tok_idx = into_idx?;
    let end_tok_idx = into_end_idx?;

    let into_start = toks[into_tok_idx].start;
    let into_end = toks[end_tok_idx].start;
    let into_clause = normalize_inline_expr(&stmt_raw[into_start..into_end]);

    // Build standard SQL without the PL/pgSQL `INTO ...` clause.
    let without_into = format!(
        "{} {}",
        stmt_raw[..into_start].trim_end(),
        stmt_raw[into_end..].trim_start()
    );
    let fixed = format_sql_with_sqruff(linter, &without_into)?;

    // Re-insert `INTO ...` cleanly before top-level `FROM` (or before `;`).
    let f_toks = lex(&fixed);
    let mut f_paren = 0usize;
    let mut insert_pos = fixed.rfind(';').unwrap_or(fixed.len());
    for tok in &f_toks {
        match tok.kind {
            TokKind::LParen => f_paren += 1,
            TokKind::RParen => f_paren = f_paren.saturating_sub(1),
            TokKind::Word if f_paren == 0 && tok.is_word_ci(&fixed, "FROM") => {
                insert_pos = tok.start;
                break;
            }
            _ => {}
        }
    }

    let before = fixed[..insert_pos].trim_end();
    let after = fixed[insert_pos..].trim_start();
    if after.starts_with(';') {
        Some(format!("{before}\n{into_clause}{after}"))
    } else {
        Some(format!("{before}\n{into_clause}\n{after}"))
    }
}

fn split_assignment<'a>(stmt: &'a str, toks: &[Tok]) -> Option<(&'a str, &'a str)> {
    let mut paren = 0usize;
    for tok in toks {
        match tok.kind {
            TokKind::LParen => paren += 1,
            TokKind::RParen => paren = paren.saturating_sub(1),
            TokKind::Operator if paren == 0 && tok.text(stmt) == ":=" => {
                return Some((&stmt[..tok.start], &stmt[tok.end..]));
            }
            _ => {}
        }
    }
    None
}

fn format_declaration(decl: &str) -> String {
    normalize_inline_expr(decl)
}

fn normalize_end_clause(raw: &str, prefix: &str) -> String {
    let toks = lex(raw);
    let sig: Vec<&Tok> = toks.iter().filter(|t| !t.is_trivia()).collect();
    // `END LOOP [label];` -> sig[0]=END, sig[1]=LOOP, optional label, `;`
    let mut out = prefix.to_string();
    for t in sig.iter().skip(2) {
        if t.kind == TokKind::Semicolon {
            out.push(';');
        } else {
            out.push(' ');
            out.push_str(t.text(raw));
        }
    }
    out
}

/// Normalize whitespace & operator spacing in a single-line PL/pgSQL fragment
/// while preserving strings, quoted identifiers, and comments verbatim.
fn normalize_inline_expr(raw: &str) -> String {
    let toks = lex(raw);
    let mut out = String::with_capacity(raw.len() + 8);
    let mut prev_kind: Option<&TokKind> = None;
    let mut prev_text = "";

    for tok in &toks {
        if matches!(tok.kind, TokKind::Whitespace | TokKind::Newline) {
            continue;
        }
        let text = tok.text(raw);

        let need_space = match (prev_kind, &tok.kind) {
            (None, _) => false,
            (_, TokKind::Semicolon | TokKind::Comma | TokKind::RParen) => false,
            (Some(TokKind::LParen), _) => false,
            (Some(TokKind::Operator), _) if prev_text == "." || prev_text == "::" => false,
            (_, TokKind::Operator) if text == "." || text == "::" => false,
            // Function call `foo(` vs keyword before `(` like `IN (`, `EXISTS (`, `NOT (`
            (Some(TokKind::Word), TokKind::LParen) => matches!(
                prev_text.to_ascii_uppercase().as_str(),
                "IN" | "NOT" | "AND" | "OR" | "EXISTS" | "VALUES" | "USING" | "OVER" | "ON"
            ),
            // Unary minus after operator / paren / comma / keyword
            (Some(TokKind::Operator), _)
                if prev_text == "-"
                    && matches!(tok.kind, TokKind::Number | TokKind::Word | TokKind::LParen) =>
            {
                true
            }
            _ => true,
        };

        if need_space {
            out.push(' ');
        }
        out.push_str(text);
        prev_kind = Some(&tok.kind);
        prev_text = text;
    }

    out
}

// ---------------------------------------------------------------------------
// Syntax highlighting support
// ---------------------------------------------------------------------------

/// Token classes emitted for a dollar-quoted body, for LSP semantic tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyTokenKind {
    Keyword,
    Type,
    Number,
    String,
    Comment,
    Operator,
    Variable,
}

/// A classified byte range inside a dollar-quoted body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BodyToken {
    pub start: usize,
    pub end: usize,
    pub kind: BodyTokenKind,
}

/// Classify a PL/pgSQL / SQL function body for syntax highlighting.
///
/// The ranges are byte offsets into `body` (the text between the dollar-quote
/// delimiters). Only words that are PL/pgSQL / SQL keywords or built-in type
/// names are returned; other identifiers are left to the editor theme.
pub fn highlight_tokens(body: &str) -> Vec<BodyToken> {
    use std::collections::HashSet;
    use std::sync::OnceLock;

    static KEYWORDS: OnceLock<HashSet<&'static str>> = OnceLock::new();
    static TYPES: OnceLock<HashSet<&'static str>> = OnceLock::new();

    let keywords = KEYWORDS.get_or_init(|| PLPGSQL_KEYWORDS.split_whitespace().collect());
    let types = TYPES.get_or_init(|| PLPGSQL_TYPES.split_whitespace().collect());

    let mut tokens = Vec::new();
    for tok in lex(body) {
        let kind = match tok.kind {
            TokKind::Word => {
                let word = tok.text(body);
                let upper = word.to_ascii_uppercase();
                if keywords.contains(upper.as_str()) {
                    BodyTokenKind::Keyword
                } else if types.contains(upper.as_str()) {
                    BodyTokenKind::Type
                } else {
                    continue;
                }
            }
            TokKind::Number => BodyTokenKind::Number,
            TokKind::SingleQuoted | TokKind::DollarQuoted { .. } => BodyTokenKind::String,
            TokKind::DoubleQuoted => BodyTokenKind::Variable,
            TokKind::LineComment | TokKind::BlockComment => BodyTokenKind::Comment,
            TokKind::Operator => BodyTokenKind::Operator,
            TokKind::Label => BodyTokenKind::Keyword,
            TokKind::LParen
            | TokKind::RParen
            | TokKind::Semicolon
            | TokKind::Comma
            | TokKind::Newline
            | TokKind::Whitespace => continue,
        };
        tokens.push(BodyToken {
            start: tok.start,
            end: tok.end,
            kind,
        });
    }
    tokens
}

const PLPGSQL_KEYWORDS: &str = "\
ALL AND ANY ARRAY AS ASC ASSERT BEGIN BETWEEN BOTH BY CALL CASE CAST CHECK CLOSE COLLATE \
COLUMN COMMIT CONSTRAINT CONTINUE CREATE CURSOR DEALLOCATE DECLARE DEFAULT DELETE DESC \
DIAGNOSTICS DISTINCT DO ELSE ELSEIF ELSIF END ESCAPE EXCEPTION EXECUTE EXISTS EXIT EXPLAIN \
FALSE FETCH FILTER FOR FOREACH FROM FULL FUNCTION GET GRANT GROUP HAVING IF ILIKE IMMEDIATE \
IN INDEX INNER INSERT INTO IS JOIN LANGUAGE LATERAL LEFT LIKE LIMIT LOOP NATURAL NOT NOTICE \
NOTHING NULL OFFSET ON OPEN OR ORDER OUTER OVER PARTITION PERFORM PRIMARY PROCEDURE QUERY \
RAISE RECORD REFERENCES RETURN RETURNING RETURNS REVERSE REVOKE RIGHT ROLLBACK ROW ROWS \
SAVEPOINT SELECT SET SHARE SIMILAR STACKED STRICT TABLE THEN TO TRANSACTION TRIGGER TRUE \
TRUNCATE UNION UNIQUE UPDATE USING VALUES VIEW WHEN WHERE WHILE WITH WORK";

const PLPGSQL_TYPES: &str = "\
BIGINT BIGSERIAL BIT BOOLEAN BOX BYTEA CHAR CHARACTER CIDR CIRCLE DATE DECIMAL DOUBLE FLOAT \
FLOAT4 FLOAT8 INET INT INT2 INT4 INT8 INTEGER INTERVAL JSON JSONB LINE LSEG MACADDR MONEY \
NAME NUMERIC OID PATH PG_LSN POINT POLYGON PRECISION REAL REGCLASS REGPROC REGTYPE SERIAL \
SMALLINT SMALLSERIAL TEXT TIME TIMESTAMP TIMESTAMPTZ TSQUERY TSVECTOR UUID VARBIT VARCHAR \
VOID XML";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::FluffConfig;

    fn pg_linter() -> Linter {
        let cfg = FluffConfig::from_source(
            "[sqruff]\ndialect = postgres\nmax_line_length = 100\n\
             [sqruff:indentation]\nindent_unit = space\ntab_space_size = 2\n\
             [sqruff:rules:capitalisation.keywords]\ncapitalisation_policy = upper\n\
             [sqruff:rules:capitalisation.types]\nextended_capitalisation_policy = lower\n",
            None,
        );
        Linter::new(cfg, None, None, false).unwrap()
    }

    #[test]
    fn formats_make_snapshot_and_is_idempotent() {
        let sql = r#"CREATE OR REPLACE FUNCTION order_sync.make_snapshot() RETURNS TABLE (batch_id uuid,
                                                                     snapshot_at timestamp with time zone,
                                                                     total integer,
                                                                     chunk integer) LANGUAGE plpgsql
SET lock_timeout TO '5s'
SET statement_timeout TO '120s'
SET work_mem TO '8MB' AS $function$
    DECLARE b uuid:=gen_random_uuid(); n integer; sz bigint; previous_cutoff timestamptz; lower_bound timestamptz; upper_bound timestamptz;
    BEGIN
     PERFORM pg_advisory_xact_lock(73124,881);
     IF EXISTS(SELECT 1 FROM order_sync.runs r WHERE r.status='staging' AND r.lease_until>now()) THEN RAISE EXCEPTION 'An order sync snapshot is still active; wait or investigate'; END IF;
     SELECT c.cutoff INTO STRICT previous_cutoff FROM order_sync.sync_cursor c WHERE c.singleton;
     upper_bound := clock_timestamp();
     IF upper_bound <= previous_cutoff THEN RAISE EXCEPTION 'Source clock has not advanced beyond the committed sync cursor'; END IF;
     lower_bound := previous_cutoff - interval '1 hour';
     DELETE FROM order_sync.runs r WHERE r.lease_until < now();
     INSERT INTO order_sync.runs(batch_id,snapshot_at,cursor_base) VALUES(b,upper_bound,previous_cutoff);
     -- One INSERT SELECT establishes the consistent source view; no full JSON aggregation.
     WITH src AS MATERIALIZED (
      SELECT row_number() OVER(ORDER BY t."recordId") AS seq,to_jsonb(t)||jsonb_build_object('recordPdtFace',t."recordPdtFace"::text,'jybPdtValue',t."jybPdtValue"::text,'jybOrderAmount',t."jybOrderAmount"::text,'jybDiscountAmount',t."jybDiscountAmount"::text) AS payload
      FROM (SELECT o.* FROM public.order_records o WHERE o."_updated_at">=lower_bound AND o."_updated_at"<upper_bound LIMIT 100001) t WHERE CASE WHEN (t."recordPdtFace" IS NULL OR (abs(t."recordPdtFace") < 1e28::numeric AND round(t."recordPdtFace",10)=t."recordPdtFace")) AND (t."jybPdtValue" IS NULL OR (abs(t."jybPdtValue") < 1e28::numeric AND round(t."jybPdtValue",10)=t."jybPdtValue")) AND (t."jybOrderAmount" IS NULL OR (abs(t."jybOrderAmount") < 1e28::numeric AND round(t."jybOrderAmount",10)=t."jybOrderAmount")) AND (t."jybDiscountAmount" IS NULL OR (abs(t."jybDiscountAmount") < 1e28::numeric AND round(t."jybDiscountAmount",10)=t."jybDiscountAmount")) THEN true ELSE order_sync.fail_numeric() END
     )
     INSERT INTO order_sync.rows(batch_id,seq,payload,bytes)
     SELECT b,s.seq,s.payload,octet_length(s.payload::text) FROM src s;
     SELECT count(*),sum(r.bytes) INTO n,sz FROM order_sync.rows r WHERE r.batch_id=b;
     IF n>100000 OR sz>536870912 OR EXISTS(SELECT 1 FROM order_sync.rows r WHERE r.batch_id=b AND (r.bytes<=0 OR r.bytes>262144)) THEN RAISE EXCEPTION 'Snapshot capacity guard: >100000 rows, >512MiB or row >256KiB'; END IF;
     -- Empty increments finish locally and never call the transfer child or MSSQL.
     IF n=0 THEN
      IF NOT EXISTS (SELECT 1 FROM public.order_records) THEN RAISE EXCEPTION 'Empty source refused'; END IF;
      UPDATE order_sync.runs r SET total=0,status='success',lease_until=now() WHERE r.batch_id=b;
      RETURN;
     END IF;
     -- Pair a 200-row band with a 256KiB cumulative-byte band.
     -- A group spans less than 256KiB of cumulative endpoints plus at most one 256KiB row.
     WITH bands AS (
      SELECT r.seq,(r.seq-1)/200 AS row_band,
      floor((sum(r.bytes::bigint) OVER(ORDER BY r.seq ROWS UNBOUNDED PRECEDING)-1)/262144) AS byte_band
      FROM order_sync.rows r WHERE r.batch_id=b
     ), numbered AS (
      SELECT x.seq,dense_rank() OVER(ORDER BY x.row_band,x.byte_band)::integer AS chunk_id FROM bands x
     )
     UPDATE order_sync.rows r SET chunk=x.chunk_id FROM numbered x WHERE r.batch_id=b AND r.seq=x.seq;
     IF EXISTS(SELECT 1 FROM order_sync.rows r WHERE r.batch_id=b GROUP BY r.chunk HAVING count(*)>200 OR sum(r.bytes)>524288) THEN RAISE EXCEPTION 'Internal chunk bounds failed'; END IF;
     UPDATE order_sync.runs r SET total=n WHERE r.batch_id=b;
     RETURN QUERY SELECT b,r.snapshot_at,n,x.chunk FROM order_sync.runs r
     CROSS JOIN (SELECT DISTINCT z.chunk FROM order_sync.rows z WHERE z.batch_id=b) x
     WHERE r.batch_id=b ORDER BY x.chunk;
    END $function$;
"#;

        let linter = pg_linter();
        let outer1 = linter.lint_string(sql, None, true).unwrap().fix_string();
        let pass1 = format_plpgsql_bodies(&linter, &outer1);

        let outer2 = linter.lint_string(&pass1, None, true).unwrap().fix_string();
        let pass2 = format_plpgsql_bodies(&linter, &outer2);

        println!("=== FORMATTED ===\n{pass1}\n=================");
        assert_eq!(pass1, pass2, "PL/pgSQL formatting must be idempotent");
        assert!(pass1.contains("DECLARE\n  b uuid := gen_random_uuid();"));
        assert!(pass1.contains("INTO STRICT previous_cutoff"));
        assert!(pass1.contains("INTO n, sz"));
        assert!(pass1.contains("PERFORM pg_advisory_xact_lock(73124, 881);"));
        assert!(pass1.contains("RETURN QUERY SELECT"));
    }

    #[test]
    fn highlights_body_keywords_types_and_literals() {
        let body = "DECLARE\n  n integer := 1;\nBEGIN\n  -- note\n  IF EXISTS (SELECT 1 FROM t) THEN\n    RAISE EXCEPTION 'x';\n  END IF;\nEND";
        let tokens = highlight_tokens(body);
        let text = |token: &BodyToken| &body[token.start..token.end];
        let kinds: Vec<(&str, BodyTokenKind)> = tokens
            .iter()
            .map(|token| (text(token), token.kind))
            .collect();

        assert!(kinds.contains(&("DECLARE", BodyTokenKind::Keyword)));
        assert!(kinds.contains(&("integer", BodyTokenKind::Type)));
        assert!(kinds.contains(&("1", BodyTokenKind::Number)));
        assert!(kinds.contains(&("-- note", BodyTokenKind::Comment)));
        assert!(kinds.contains(&("'x'", BodyTokenKind::String)));
        assert!(kinds.contains(&("RAISE", BodyTokenKind::Keyword)));
        // Plain identifiers are left to the editor theme.
        assert!(!kinds.iter().any(|(word, _)| *word == "t"));
    }

    #[test]
    fn preserves_regular_dollar_quoted_string_literals() {
        let linter = pg_linter();
        let sql = "SELECT $tag$not a function; IF a THEN b;$tag$;\n";
        let out = format_plpgsql_bodies(&linter, sql);
        assert_eq!(out, sql);
    }

    #[test]
    fn formats_do_block_and_exception_handler() {
        let linter = pg_linter();
        let sql = "DO $$ DECLARE x int:=1; BEGIN IF x=1 THEN PERFORM pg_sleep(1); END IF; EXCEPTION WHEN others THEN RAISE NOTICE 'err: %', SQLERRM; END; $$;\n";
        let out = format_plpgsql_bodies(&linter, sql);
        assert!(out.contains("DECLARE\n  x int := 1;"));
        assert!(out.contains("EXCEPTION\n  WHEN others THEN\n    RAISE NOTICE 'err: %', SQLERRM;"));
        assert_eq!(out, format_plpgsql_bodies(&linter, &out));
    }

    #[test]
    fn collapses_overwrapped_calls_and_preserves_line_comments() {
        let linter = pg_linter();
        let sql = r#"CREATE OR REPLACE FUNCTION demo() RETURNS void LANGUAGE plpgsql AS $function$
BEGIN
  WITH src AS MATERIALIZED (
    SELECT
      -- 保留注释
      row_number(
      )
        OVER (ORDER BY t."recordId"
        ) AS seq,
      to_jsonb(
        t
      ) || jsonb_build_object(
        'recordPdtFace', t."recordPdtFace"::text
      ) AS payload
    FROM (
      SELECT
        o.*
      FROM
        public.order_records o
      WHERE
        o."_updated_at" >= lower_bound
        AND o."_updated_at" < upper_bound
      LIMIT 100001
    ) t
    WHERE
      CASE
        WHEN (
          t."recordPdtFace" IS NULL
          OR (
            abs(
              t."recordPdtFace"
            ) < 1e28::numeric
            AND round(
              t."recordPdtFace", 10
            ) = t."recordPdtFace"
          )
        )
          THEN
            TRUE
        ELSE
          order_sync.fail_numeric(
          )
      END
  )
  INSERT INTO order_sync.rows (batch_id, seq, payload, bytes)
  SELECT b, s.seq, s.payload, octet_length(s.payload::text) FROM src s;
END
$function$;
"#;
        let pass1 = format_plpgsql_bodies(&linter, sql);
        let pass2 = format_plpgsql_bodies(&linter, &pass1);
        println!("=== REFLOWED ===\n{pass1}\n================");
        assert_eq!(pass1, pass2, "reflowed PL/pgSQL must be idempotent");
        assert!(pass1.contains("row_number() OVER (ORDER BY t.\"recordId\") AS seq,"));
        assert!(pass1.contains("to_jsonb(t)"));
        assert!(pass1.contains("abs(t.\"recordPdtFace\") < 1e28::numeric"));
        assert!(pass1.contains("round(t.\"recordPdtFace\", 10) = t.\"recordPdtFace\""));
        assert!(pass1.contains("THEN TRUE"));
        assert!(pass1.contains("ELSE order_sync.fail_numeric()"));
        assert!(pass1.contains("-- 保留注释\n"));
    }

    #[test]
    fn hangs_exists_condition_and_return_query() {
        let linter = pg_linter();
        let sql = r#"CREATE OR REPLACE FUNCTION order_sync.make_snapshot() RETURNS TABLE (batch_id uuid, snapshot_at timestamp with time zone, total integer, chunk integer) LANGUAGE plpgsql AS $function$
DECLARE b uuid := gen_random_uuid(); n integer;
BEGIN
  IF EXISTS(SELECT 1 FROM order_sync.rows r WHERE r.batch_id = b GROUP BY r.chunk HAVING count(*) > 200 OR sum(r.bytes) > 524288) THEN
    RAISE EXCEPTION 'Internal chunk bounds failed';
  END IF;

  UPDATE order_sync.runs r SET total = n WHERE r.batch_id = b;

  RETURN QUERY SELECT b, r.snapshot_at, n, x.chunk FROM order_sync.runs r CROSS JOIN (SELECT DISTINCT z.chunk FROM order_sync.rows z WHERE z.batch_id = b) x WHERE r.batch_id = b ORDER BY x.chunk;
END
$function$;
"#;
        let pass1 = format_plpgsql_bodies(&linter, sql);
        let pass2 = format_plpgsql_bodies(&linter, &pass1);
        println!("=== HANGING ===\n{pass1}\n===============");
        assert_eq!(pass1, pass2, "hanging layout must be idempotent");
        assert!(pass1.contains("  IF EXISTS (\n"), "IF must hug EXISTS");
        assert!(
            pass1.contains("\n  ) THEN\n"),
            "THEN must hug closing paren"
        );
        assert!(!pass1.contains("  IF\n"), "IF must not sit on its own line");
        assert!(pass1.contains("RETURN QUERY SELECT b, r.snapshot_at, n, x.chunk\n"));
        assert!(pass1.contains("UPDATE order_sync.runs r SET total = n WHERE r.batch_id = b;"));
    }
}
