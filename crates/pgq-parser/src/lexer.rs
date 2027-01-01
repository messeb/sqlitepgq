//! Tokenizer for SQL/PGQ text (DDL and GRAPH_TABLE queries).

use crate::ParseError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokKind {
    /// Unquoted identifier or keyword.
    Ident,
    /// `"quoted"`, `` `quoted` `` or `[quoted]` identifier. `text` holds the unquoted value.
    QuotedIdent,
    /// String literal, `text` holds the raw literal including quotes (`'it''s'`).
    Str,
    /// Blob literal `x'..'` (raw text).
    Blob,
    /// Numeric literal (raw text).
    Num,
    /// Bind parameter (`?`, `?1`, `:name`, `@name`, `$name`), raw text.
    Param,
    /// Operator or punctuation, raw text.
    Punct,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tok {
    pub kind: TokKind,
    pub text: String,
    /// Byte offset of the first character.
    pub start: usize,
    /// Byte offset one past the last character.
    pub end: usize,
}

impl Tok {
    pub fn is_kw(&self, kw: &str) -> bool {
        self.kind == TokKind::Ident && self.text.eq_ignore_ascii_case(kw)
    }
    pub fn is_punct(&self, p: &str) -> bool {
        self.kind == TokKind::Punct && self.text == p
    }
    pub fn is_ident(&self) -> bool {
        matches!(self.kind, TokKind::Ident | TokKind::QuotedIdent)
    }
}

const MULTI: &[&str] = &["->>", "->", "<=", ">=", "<>", "!=", "==", "||", "<<", ">>"];

pub fn tokenize(src: &str) -> Result<Vec<Tok>, ParseError> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        // whitespace
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // comments
        if c == b'-' && b.get(i + 1) == Some(&b'-') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c == b'/' && b.get(i + 1) == Some(&b'*') {
            let start = i;
            i += 2;
            loop {
                if i + 1 >= b.len() {
                    return Err(ParseError::new(src, start, "unterminated block comment"));
                }
                if b[i] == b'*' && b[i + 1] == b'/' {
                    i += 2;
                    break;
                }
                i += 1;
            }
            continue;
        }
        let start = i;
        // blob literal
        if (c == b'x' || c == b'X') && b.get(i + 1) == Some(&b'\'') {
            i += 2;
            while i < b.len() && b[i] != b'\'' {
                i += 1;
            }
            if i >= b.len() {
                return Err(ParseError::new(src, start, "unterminated blob literal"));
            }
            i += 1;
            out.push(Tok { kind: TokKind::Blob, text: src[start..i].to_string(), start, end: i });
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'$' || b[i] >= 0x80) {
                i += 1;
            }
            out.push(Tok { kind: TokKind::Ident, text: src[start..i].to_string(), start, end: i });
            continue;
        }
        if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            if c == b'0' && matches!(b.get(i + 1), Some(b'x') | Some(b'X')) {
                i += 2;
                while i < b.len() && b[i].is_ascii_hexdigit() {
                    i += 1;
                }
            } else {
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'_') {
                    i += 1;
                }
                if i < b.len() && b[i] == b'.' {
                    i += 1;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                    let save = i;
                    i += 1;
                    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
                        i += 1;
                    }
                    if i < b.len() && b[i].is_ascii_digit() {
                        while i < b.len() && b[i].is_ascii_digit() {
                            i += 1;
                        }
                    } else {
                        i = save;
                    }
                }
            }
            out.push(Tok { kind: TokKind::Num, text: src[start..i].to_string(), start, end: i });
            continue;
        }
        match c {
            b'\'' => {
                i += 1;
                loop {
                    if i >= b.len() {
                        return Err(ParseError::new(src, start, "unterminated string literal"));
                    }
                    if b[i] == b'\'' {
                        if b.get(i + 1) == Some(&b'\'') {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                out.push(Tok { kind: TokKind::Str, text: src[start..i].to_string(), start, end: i });
            }
            b'"' | b'`' => {
                let q = c;
                i += 1;
                let mut val = String::new();
                loop {
                    if i >= b.len() {
                        return Err(ParseError::new(src, start, "unterminated quoted identifier"));
                    }
                    if b[i] == q {
                        if b.get(i + 1) == Some(&q) {
                            val.push(q as char);
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    let ch = src[i..].chars().next().unwrap();
                    val.push(ch);
                    i += ch.len_utf8();
                }
                out.push(Tok { kind: TokKind::QuotedIdent, text: val, start, end: i });
            }
            b'?' => {
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                out.push(Tok { kind: TokKind::Param, text: src[start..i].to_string(), start, end: i });
            }
            b':' | b'@' | b'$'
                if b.get(i + 1).is_some_and(|d| d.is_ascii_alphanumeric() || *d == b'_')
                    && (c != b':' || !prev_allows_label(&out)) =>
            {
                i += 1;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                out.push(Tok { kind: TokKind::Param, text: src[start..i].to_string(), start, end: i });
            }
            _ => {
                let rest = &src[i..];
                let mut matched = None;
                for m in MULTI {
                    if rest.starts_with(m) {
                        matched = Some(*m);
                        break;
                    }
                }
                let text = match matched {
                    Some(m) => m.to_string(),
                    None => {
                        let ch = rest.chars().next().unwrap();
                        if !"()[]{},.;:|+-*/%<>=!~&^".contains(ch) {
                            return Err(ParseError::new(src, start, format!("unexpected character '{ch}'")));
                        }
                        ch.to_string()
                    }
                };
                i += text.len();
                out.push(Tok { kind: TokKind::Punct, text, start, end: i });
            }
        }
    }
    Ok(out)
}

/// A `:` directly after `(`, `[`, an identifier or `|` inside a pattern is a
/// label colon, not a named parameter. Named `:param` parameters are only
/// recognised after operators / `=` / `,` etc.
fn prev_allows_label(out: &[Tok]) -> bool {
    match out.last() {
        None => false,
        Some(t) => match t.kind {
            TokKind::Ident | TokKind::QuotedIdent => !is_expr_keyword(&t.text),
            TokKind::Punct => t.text == "(" || t.text == "[" || t.text == "|",
            _ => false,
        },
    }
}

fn is_expr_keyword(s: &str) -> bool {
    const KWS: &[&str] = &[
        "and", "or", "not", "where", "when", "then", "else", "is", "in", "like", "between", "select", "on", "case",
        "glob", "match", "regexp",
    ];
    KWS.iter().any(|k| k.eq_ignore_ascii_case(s))
}
