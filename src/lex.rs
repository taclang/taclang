//! Taclang's lexer and its layout pass (docs/INTERPRETER.md "Parsing").
//!
//! The grammar writes braces and `;`; the texts write one clause per line. Both are read: a form whose header line
//! holds a `{` is read as written; any other form is read by an **offside rule** that inserts the braces and separators
//! the grammar wants:
//! - a form starts at a line at column 0 (outside braces) and runs to the next one;
//! - its body's clauses start at the body's indentation; a deeper line continues its clause;
//! - a clause keyword alone on its line whose next lines are deeper opens a block (`sequence`,
//!   `observe`, `orient`, `decide`, `act`, `assess`, `goals`, `weights`, `budget`, `do first`);
//! - a continuation line starting exactly at the clause's value column (the column of the first
//!   token after the keyword) is a sibling item (`;`), unless it starts with a connector
//!   (`and`, `or`, `|`, `else`, `:`, an operator, ...), which continues the item.
//!
//! The layout's clause separator is a token of its own (`Tok::VSemi`): it always ends a clause, where a written `;` may
//! also separate actions (`actions`).

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Ident(String),
    Num(String),
    Str(String),
    Sym(&'static str),
    /// A character (or an unclosed string) no token starts with: reported where the parser meets
    /// it, so the other forms of the same text still parse.
    Bad(String),
    /// The layout's clause separator.
    VSemi,
    Eof,
}

impl fmt::Display for Tok {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Tok::Ident(s) => write!(f, "`{s}`"),
            Tok::Num(s) => write!(f, "number {s}"),
            Tok::Str(s) => write!(f, "\"{s}\""),
            Tok::Sym(s) => write!(f, "`{s}`"),
            Tok::Bad(s) => write!(f, "`{s}` (no Taclang token)"),
            Tok::VSemi => write!(f, "the end of the clause"),
            Tok::Eof => write!(f, "the end of the text"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
    pub col: u32,
}

const SYMS: [&str; 26] = [
    "->", "<=", ">=", "!=", "{", "}", "(", ")", "[", "]", ";", ",", ":", ".", "+", "-", "*", "/",
    "<", ">", "=", "|", "%", "?", "&", "#",
];

/// Unicode spellings of the operators (a text may write `× ÷ −`, `≤ ≥ ≠`).
fn unicode_sym(c: char) -> Option<&'static str> {
    Some(match c {
        '×' => "*",
        '÷' => "/",
        '−' | '–' => "-",
        '≤' => "<=",
        '≥' => ">=",
        '≠' => "!=",
        '→' => "->",
        _ => return None,
    })
}

/// Splits `text` into tokens; `--` starts a comment to the end of the line. `first_line`: the line
/// number of the text's first line (a block inside a Markdown file).
pub fn lex(text: &str, first_line: u32) -> Vec<Token> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let ln = first_line + n as u32;
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            let col = i as u32;
            // Tabs are an error, so a text's indentation reads the same in every editor.
            if c == '\t' {
                out.push(Token {
                    tok: Tok::Bad("a tab (Taclang indents with spaces)".into()),
                    line: ln,
                    col,
                });
                i += 1;
                continue;
            }
            if c.is_whitespace() {
                i += 1;
                continue;
            }
            if c == '-' && chars.get(i + 1) == Some(&'-') {
                break;
            }
            if c.is_ascii_alphabetic() || c == '_' {
                let s: String = chars[i..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
                    .collect();
                i += s.chars().count();
                out.push(Token {
                    tok: Tok::Ident(s),
                    line: ln,
                    col,
                });
                continue;
            }
            if c.is_ascii_digit() {
                let mut j = i;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                if j + 1 < chars.len() && chars[j] == '.' && chars[j + 1].is_ascii_digit() {
                    j += 1;
                    while j < chars.len() && chars[j].is_ascii_digit() {
                        j += 1;
                    }
                }
                out.push(Token {
                    tok: Tok::Num(chars[i..j].iter().collect()),
                    line: ln,
                    col,
                });
                i = j;
                continue;
            }
            if c == '"' {
                let mut j = i + 1;
                while j < chars.len() && chars[j] != '"' {
                    j += 1;
                }
                if j >= chars.len() {
                    out.push(Token {
                        tok: Tok::Bad("\"".into()),
                        line: ln,
                        col,
                    });
                    break;
                }
                out.push(Token {
                    tok: Tok::Str(chars[i + 1..j].iter().collect()),
                    line: ln,
                    col,
                });
                i = j + 1;
                continue;
            }
            if let Some(s) = unicode_sym(c) {
                out.push(Token {
                    tok: Tok::Sym(s),
                    line: ln,
                    col,
                });
                i += 1;
                continue;
            }
            let two: String = chars[i..chars.len().min(i + 2)].iter().collect();
            if let Some(s) = SYMS.iter().find(|s| s.len() == 2 && **s == two) {
                out.push(Token {
                    tok: Tok::Sym(s),
                    line: ln,
                    col,
                });
                i += 2;
                continue;
            }
            if let Some(s) = SYMS.iter().find(|s| s.len() == 1 && s.starts_with(c)) {
                out.push(Token {
                    tok: Tok::Sym(s),
                    line: ln,
                    col,
                });
                i += 1;
                continue;
            }
            out.push(Token {
                tok: Tok::Bad(c.to_string()),
                line: ln,
                col,
            });
            i += 1;
        }
    }
    out
}

/// Clause keywords that open a block when they stand alone on their line.
const BLOCK_WORDS: [&str; 10] = [
    "sequence", "observe", "orient", "decide", "act", "assess", "goals", "weights", "budget",
    "first",
];

/// Binding declarations with a body: in layout, the header line opens a block when the lines below it are deeper.
const BODY_DECLS: [&str; 5] = ["ability", "state", "engagement", "situation", "evaluation"];

/// Tokens that continue an item when a line starts with them at the value column.
fn connector(t: &Tok) -> bool {
    match t {
        // (an assess outcome's parts continue it: `margin`, `trend`, `frees`, `propose`, `inform`.)
        Tok::Ident(s) => matches!(
            s.as_str(),
            "and"
                | "or"
                | "else"
                | "otherwise"
                | "of"
                | "over"
                | "by"
                | "then"
                | "consider"
                | "for"
                | "if"
                | "margin"
                | "trend"
                | "frees"
                | "propose"
                | "inform"
        ),
        Tok::Sym(s) => matches!(
            *s,
            "|" | ":"
                | "+"
                | "-"
                | "*"
                | "/"
                | "<"
                | "<="
                | ">"
                | ">="
                | "="
                | "!="
                | ")"
                | ","
                | "->"
                | "."
        ),
        _ => false,
    }
}

/// Does a line at the value column continue its item? It starts with a connector; an assess outcome's part (`margin`,
/// `trend`, ...) only when it does not define a name (`margin = ...` in a `where`).
fn continues(l: &[Token]) -> bool {
    let part = matches!(&l[0].tok, Tok::Ident(s) if matches!(s.as_str(), "margin" | "trend" | "frees" | "propose" | "inform"));
    connector(&l[0].tok) && !(part && l.get(1).is_some_and(|t| t.tok == Tok::Sym("=")))
}

/// One chunk of a text: a form (or what stands where a form should), its first line, its tokens
/// ready for the parser (braces and separators in place), and its source lines.
#[derive(Debug, Clone)]
pub struct Chunk {
    pub line: u32,
    pub toks: Vec<Token>,
    /// (line, message) of a `rows` that cannot be written out (`rows.rs`): the form's error.
    pub fault: Option<(u32, String)>,
}

/// Splits a lexed text into chunks at column-0 lines (outside braces) and lays each out (see the
/// module comment).
pub fn chunks(toks: &[Token]) -> Vec<Chunk> {
    // Lines of tokens.
    let mut lines: Vec<Vec<Token>> = Vec::new();
    for t in toks {
        match lines.last_mut() {
            Some(l) if l[0].line == t.line => l.push(t.clone()),
            _ => lines.push(vec![t.clone()]),
        }
    }
    let mut out: Vec<Vec<Vec<Token>>> = Vec::new();
    let mut depth: i32 = 0;
    for l in lines {
        // (A line starting with a character no token starts with, a tree diagram's `├──`, stays with the chunk above.)
        if l[0].col == 0 && depth <= 0 && !matches!(l[0].tok, Tok::Bad(_)) {
            out.push(Vec::new());
            depth = 0;
        }
        for t in &l {
            match t.tok {
                Tok::Sym("{") => depth += 1,
                Tok::Sym("}") => depth -= 1,
                _ => {}
            }
        }
        match out.last_mut() {
            Some(c) => c.push(l),
            None => out.push(vec![l]),
        }
    }
    // Each form's lines laid out, those of a `rows` once per row (`rows.rs`).
    out.into_iter().flat_map(crate::rows::chunks).collect()
}

fn braces_mode(header: &[Token]) -> bool {
    header.iter().any(|t| t.tok == Tok::Sym("{"))
}

pub(crate) fn layout_chunk(lines: &[Vec<Token>]) -> Vec<Token> {
    let header = &lines[0];
    // (`override query` / `override define`: laid out as the form it overrides.)
    let head = match (&header[0].tok, header.get(1).map(|t| &t.tok)) {
        (Tok::Ident(o), Some(Tok::Ident(w))) if o == "override" => w.as_str(),
        (Tok::Ident(w), _) => w.as_str(),
        _ => "",
    };
    // A query's or a define's local names (`with ...`, its lines) end its body: the body is laid out as without them,
    // then a separator, then the `with` lines by the offside rule.
    if matches!(head, "query" | "define") {
        if let Some(i) = with_line(lines) {
            let mut out = layout_chunk(&lines[..i]);
            out.push(Token {
                tok: Tok::VSemi,
                line: lines[i][0].line,
                col: lines[i][0].col,
            });
            offside(&lines[i..], &mut out);
            return out;
        }
    }
    // A `query` has no body either; its arms may stand one a line: a continuation line at the first continuation line's
    // column that starts with no connector begins the next arm (an implicit `;`).
    if head == "query" {
        let mut out: Vec<Token> = header.clone();
        let base = lines.get(1).map(|l| l[0].col);
        for (i, l) in lines.iter().enumerate().skip(1) {
            let prev = out.last().map(|t| t.tok.clone());
            if i >= 2
                && Some(l[0].col) == base
                && !connector(&l[0].tok)
                && prev != Some(Tok::Sym(";"))
            {
                out.push(Token {
                    tok: Tok::Sym(";"),
                    line: l[0].line,
                    col: l[0].col,
                });
            }
            out.extend(l.iter().cloned());
        }
        return out;
    }
    // A `define` has no body: its continuation lines are more of its expression; so a lone `fact`, `enum` or `param`.
    if braces_mode(header) || matches!(head, "define" | "fact" | "enum" | "param") {
        return lines.iter().flatten().cloned().collect();
    }
    let mut out: Vec<Token> = header.clone();
    let at = header.last().map_or((0, 0), |t| (t.line, t.col + 1));
    out.push(Token {
        tok: Tok::Sym("{"),
        line: at.0,
        col: at.1,
    });
    offside(&lines[1..], &mut out);
    let end = lines
        .last()
        .and_then(|l| l.last())
        .map_or(at, |t| (t.line, t.col + 1));
    out.push(Token {
        tok: Tok::Sym("}"),
        line: end.0,
        col: end.1,
    });
    out
}

/// A query's or define's first line below its header that starts with `with` outside brackets.
fn with_line(lines: &[Vec<Token>]) -> Option<usize> {
    let mut depth = 0i32;
    for (i, l) in lines.iter().enumerate() {
        if i > 0 && depth == 0 && matches!(&l[0].tok, Tok::Ident(w) if w == "with") {
            return Some(i);
        }
        for t in l {
            match t.tok {
                Tok::Sym("(" | "{" | "[") => depth += 1,
                Tok::Sym(")" | "}" | "]") => depth -= 1,
                _ => {}
            }
        }
    }
    None
}

/// The offside rule over `lines` (all deeper than their parent): groups at the first line's
/// indentation, each followed by a separator.
fn offside(lines: &[Vec<Token>], out: &mut Vec<Token>) {
    if lines.is_empty() {
        return;
    }
    let base = lines[0][0].col;
    let mut i = 0;
    while i < lines.len() {
        let mut j = i + 1;
        while j < lines.len() && lines[j][0].col > base {
            j += 1;
        }
        let group = &lines[i..j];
        let first = &group[0];
        let alone = |l: &Vec<Token>| match l.as_slice() {
            [t] => matches!(&t.tok, Tok::Ident(s) if BLOCK_WORDS.contains(&s.as_str())),
            [a, b] if matches!((&a.tok, &b.tok), (Tok::Ident(x), Tok::Ident(y)) if x == "do" && y == "first") => {
                true
            }
            // `ability name "title"` and its kin: a header whose body is the deeper lines below.
            [a, ..] => {
                matches!(&a.tok, Tok::Ident(s) if BODY_DECLS.contains(&s.as_str()))
                    && !braces_mode(l)
            }
            _ => false,
        };
        if alone(first) && group.len() > 1 {
            out.extend(first.iter().cloned());
            let t = first.last().expect("a token");
            out.push(Token {
                tok: Tok::Sym("{"),
                line: t.line,
                col: t.col + 1,
            });
            offside(&group[1..], out);
            let e = group.last().and_then(|l| l.last()).expect("a token");
            out.push(Token {
                tok: Tok::Sym("}"),
                line: e.line,
                col: e.col + 1,
            });
        } else {
            let value_col = first.get(1).map(|t| t.col);
            out.extend(first.iter().cloned());
            for l in &group[1..] {
                if Some(l[0].col) == value_col && !continues(l) {
                    let p = out.last().expect("a token");
                    if p.tok != Tok::Sym(";") {
                        out.push(Token {
                            tok: Tok::Sym(";"),
                            line: p.line,
                            col: p.col + 1,
                        });
                    }
                }
                out.extend(l.iter().cloned());
            }
        }
        let e = group.last().and_then(|l| l.last()).expect("a token");
        out.push(Token {
            tok: Tok::VSemi,
            line: e.line,
            col: e.col + 1,
        });
        i = j;
    }
}
