//! `rows A .. B`: a form, or an arm, written once for the whole numbers A to B; a `#` between letters is the number
//! (`cs#`, `def_c#_kind`). The copies are written out on the laid-out tokens, before the parser, so the parser and all
//! after it see the written forms. Every copy keeps the line of its `rows`.

use crate::lex::{layout_chunk, Chunk, Tok, Token};

const NUMBERS: &str = "rows wants two whole numbers, the smaller first, at most 100 rows";
const SAME: &str = "the rows are all the same: nothing in them has a #";
const OUTSIDE: &str = "# stands only below `rows A .. B`";

/// (line, message) of a `rows` that cannot be written out.
type Fault = (u32, &'static str);

/// The chunks of one form's lines: one, or one per row.
pub fn chunks(lines: Vec<Vec<Token>>) -> Vec<Chunk> {
    let line = lines[0][0].line;
    let faulty = |(at, msg): Fault, toks: Vec<Token>| Chunk {
        line,
        toks,
        fault: Some((at, msg.into())),
    };
    if !is_word(&lines[0][0], "rows") {
        let toks = layout_chunk(&lines);
        return vec![match arms(&toks) {
            Ok(toks) => Chunk {
                line,
                toks,
                fault: None,
            },
            Err(f) => faulty(f, toks),
        }];
    }
    let range = range(&lines[0]).filter(|_| lines[0].len() > 5);
    let Some((a, b)) = range else {
        return vec![faulty((line, NUMBERS), layout_chunk(&lines))];
    };
    let mut rest = lines;
    rest[0].drain(..5);
    let laid = layout_chunk(&rest);
    if !laid.iter().any(is_hash) {
        return vec![faulty((line, SAME), laid)];
    }
    (a..=b)
        .map(|n| {
            let mut toks = numbered(&laid, n);
            for t in &mut toks {
                t.line = line;
            }
            match arms(&toks) {
                Ok(toks) => Chunk {
                    line,
                    toks,
                    fault: None,
                },
                Err((_, msg)) => faulty((line, msg), toks),
            }
        })
        .collect()
}

fn is_word(t: &Token, word: &str) -> bool {
    matches!(&t.tok, Tok::Ident(w) if w == word)
}

fn is_hash(t: &Token) -> bool {
    t.tok == Tok::Sym("#")
}

/// `rows A .. B` at the start of `toks`.
fn range(toks: &[Token]) -> Option<(u32, u32)> {
    let [_, a, d, e, b, ..] = toks else {
        return None;
    };
    if d.tok != Tok::Sym(".") || e.tok != Tok::Sym(".") {
        return None;
    }
    let whole = |t: &Token| match &t.tok {
        Tok::Num(n) => n.parse::<u32>().ok(),
        _ => None,
    };
    let (a, b) = (whole(a)?, whole(b)?);
    (a <= b && b - a < 100).then_some((a, b))
}

/// Writes out every `rows A .. B: arm`: the arm up to its `;` (or the end of its clause or bracket), once per number,
/// separated by `;`.
fn arms(toks: &[Token]) -> Result<Vec<Token>, Fault> {
    let mut toks = toks.to_vec();
    // (`takes T rows r` is another `rows`: no number follows it.)
    while let Some(at) = toks
        .windows(2)
        .position(|w| is_word(&w[0], "rows") && matches!(w[1].tok, Tok::Num(_)))
    {
        let line = toks[at].line;
        let (a, b) = range(&toks[at..])
            .filter(|_| toks.get(at + 5).is_some_and(|t| t.tok == Tok::Sym(":")))
            .ok_or((line, NUMBERS))?;
        let start = at + 6;
        let mut depth = 0i32;
        let mut end = start;
        while let Some(t) = toks.get(end) {
            match t.tok {
                Tok::Sym("(" | "[" | "{") => depth += 1,
                Tok::Sym(")" | "]" | "}") => depth -= 1,
                Tok::Sym(";") | Tok::VSemi if depth == 0 => break,
                Tok::Eof => break,
                _ => {}
            }
            if depth < 0 {
                break;
            }
            end += 1;
        }
        let arm = &toks[start..end];
        if !arm.iter().any(is_hash) {
            return Err((line, SAME));
        }
        let mut copies: Vec<Token> = Vec::new();
        for n in a..=b {
            if n > a {
                copies.push(Token {
                    tok: Tok::Sym(";"),
                    line,
                    col: toks[at].col,
                });
            }
            copies.extend(numbered(arm, n).into_iter().map(|t| Token { line, ..t }));
        }
        toks.splice(at..end, copies);
    }
    match toks.iter().find(|t| is_hash(t)) {
        Some(t) => Err((t.line, OUTSIDE)),
        None => Ok(toks),
    }
}

/// The tokens with `#` as the number `n`: what touches a `#` is one word with it (`def_c#_kind`).
fn numbered(toks: &[Token], n: u32) -> Vec<Token> {
    let width = |t: &Token| match &t.tok {
        Tok::Ident(s) | Tok::Num(s) => s.chars().count() as u32,
        _ => 1,
    };
    let mut out = Vec::with_capacity(toks.len());
    let mut i = 0;
    while i < toks.len() {
        let first = &toks[i];
        let (word, mut text, mut hashed) = match &first.tok {
            Tok::Ident(s) => (true, s.clone(), false),
            Tok::Num(s) => (false, s.clone(), false),
            Tok::Sym("#") => (false, n.to_string(), true),
            _ => {
                out.push(first.clone());
                i += 1;
                continue;
            }
        };
        let mut end = first.col + width(first);
        let mut j = i + 1;
        while let Some(t) = toks.get(j).filter(|t| t.line == first.line && t.col == end) {
            match &t.tok {
                Tok::Sym("#") => {
                    text += &n.to_string();
                    hashed = true;
                }
                Tok::Num(s) if hashed => text += s,
                Tok::Ident(s) if word && hashed => text += s,
                _ => break,
            }
            end += width(t);
            j += 1;
        }
        if hashed {
            out.push(Token {
                tok: if word {
                    Tok::Ident(text)
                } else {
                    Tok::Num(text)
                },
                line: first.line,
                col: first.col,
            });
            i = j;
        } else {
            out.push(first.clone());
            i += 1;
        }
    }
    out
}
