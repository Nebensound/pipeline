//! How deep a value of YAML or JSON that the tool reads may be nested: one
//! limit, [`LIMIT`], for every file of the repository the tool reads as YAML
//! or JSON, held while the file is read and before a value of it is built.
//!
//! The files of a pull request nobody has reviewed yet are hostile input. The
//! readers the tool links build a value by recursion, and the tool walks it
//! by recursion too (to JSON, through merge keys, for the places of its
//! values), and so does dropping it. A file nested deep enough would run each
//! of them out of stack. Behind the limit, every such walk meets a value of
//! at most [`LIMIT`] levels.
//!
//! The limit is the one `serde_json` holds by default, and it stays switched
//! on: where the tool reads strict JSON into a value, the reader refuses such
//! a file by itself. YAML is counted on the parser's events, which it hands
//! out one by one, before the loader, which recurses, reads the file; JSON
//! with comments and JSON5 on the tokens of the scanner, before the parser,
//! which recurses as well and holds a limit of its own far above this one;
//! and the strict JSON the JSON check reads without building a value, which
//! `serde_json` does without its limit, on its bytes ([`json`]).

use std::collections::BTreeMap;

use jsonc_parser::tokens::Token;
use jsonc_parser::{ParseOptions, Scanner, ScannerOptions};
use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::{Marker, ScanError};
use yaml_rust2::{Yaml, YamlLoader};

/// The most levels a value may lie deep: the document is the first level,
/// and each collection puts what it holds one level deeper. So a file may
/// nest at most 127 collections inside one another, and the 128th is
/// refused where it starts, even an empty one, as `serde_json` refuses it.
pub const LIMIT: usize = 128;

/// What the tool says of a file nested deeper than [`LIMIT`] levels, at the
/// place where the limit is passed.
#[must_use]
pub fn refused() -> String {
    format!("nested deeper than {LIMIT} levels, the most the tool reads")
}

/// Whether a YAML text stays within [`LIMIT`]: block and flow collections
/// count alike, and so does the value an alias stands for, as deep as the
/// node its anchor names. The refusal is an error at the place of the
/// collection or the alias that passes the limit, whose text is
/// [`refused`].
///
/// A text that does not parse stays within the limit up to where the parser
/// stops; the reader that loads it names the error.
///
/// # Errors
///
/// Where the text passes the limit.
pub fn yaml(text: &str) -> Result<(), ScanError> {
    match counted(text) {
        Err(error) if error.info() == refused() => Err(error),
        // The scanner holds a limit of its own, 255 flow collections inside
        // one another, and looks ahead along a line for a key before it hands
        // the parser a token: on a line that opens more, it stops before the
        // parser sees the first. The text before where it stopped opens them
        // all, so it passes this limit, and shows where.
        Err(error) if error.info() == FLOW_LIMIT => {
            let before: String = text.chars().take(error.marker().index()).collect();
            Err(counted(&before)
                .err()
                .filter(|deep| deep.info() == refused())
                .unwrap_or(ScanError::new_string(*error.marker(), refused())))
        }
        _ => Ok(()),
    }
}

/// What the scanner of `yaml-rust2` says where a line opens more than 255
/// flow collections inside one another.
const FLOW_LIMIT: &str = "recursion limit exceeded";

/// The collections of a YAML text counted on the parser's events, one by
/// one: the refusal where they pass [`LIMIT`], or the error the parser stops
/// at.
fn counted(text: &str) -> Result<(), ScanError> {
    let mut parser = Parser::new_from_str(text);
    // The collections open now; for each, its anchor and the most
    // collections it holds inside one another, itself included.
    let mut open: Vec<(usize, usize)> = Vec::new();
    // The anchors of the document so far, by the parser's number, with as
    // many collections as the node each names holds inside one another. A
    // node without an anchor is written under 0, which no alias names.
    let mut anchors: BTreeMap<usize, usize> = BTreeMap::new();
    loop {
        let (event, mark) = parser.next_token()?;
        // How many collections the node that ends here holds inside one
        // another, itself included.
        let height = match event {
            Event::StreamEnd => return Ok(()),
            Event::DocumentStart => {
                // An alias names an anchor of its own document only.
                anchors.clear();
                continue;
            }
            Event::SequenceStart(anchor, _) | Event::MappingStart(anchor, _) => {
                too_deep(open.len() + 1, mark)?;
                open.push((anchor, 1));
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let (anchor, height) = open.pop().unwrap_or_default();
                anchors.insert(anchor, height);
                height
            }
            Event::Alias(anchor) => {
                let height = anchors.get(&anchor).copied().unwrap_or(0);
                too_deep(open.len() + height, mark)?;
                height
            }
            Event::Scalar(_, _, anchor, _) => {
                anchors.insert(anchor, 0);
                0
            }
            _ => continue,
        };
        if let Some((_, holding)) = open.last_mut() {
            *holding = (*holding).max(height + 1);
        }
    }
}

/// The refusal of `depth` collections inside one another, at `mark`, where
/// they are more than [`LIMIT`] allows.
fn too_deep(depth: usize, mark: Marker) -> Result<(), ScanError> {
    if depth < LIMIT {
        Ok(())
    } else {
        Err(ScanError::new_string(mark, refused()))
    }
}

/// Every document of a YAML text, as `yaml-rust2` loads it, once the text
/// stays within [`LIMIT`] ([`yaml`]).
///
/// # Errors
///
/// Where the text passes the limit or does not load.
pub fn load_yaml(text: &str) -> Result<Vec<Yaml>, ScanError> {
    yaml(text)?;
    YamlLoader::load_from_str(text)
}

/// Whether a text of strict JSON stays within [`LIMIT`], counted on its
/// bytes: every `[` and `{` outside a string. The reader of strict JSON reads
/// it in a loop of its own, without its limit, so the count is the tool's;
/// it is meant for a text that reader read, and counts its columns in bytes,
/// as that reader does.
///
/// # Errors
///
/// The place of the collection that passes the limit.
pub fn json(bytes: &[u8]) -> Result<(), TooDeep> {
    let mut depth = 0_usize;
    let mut line = 1;
    let mut line_start = 0;
    let mut string = false;
    let mut escaped = false;
    for (at, byte) in bytes.iter().enumerate() {
        if string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => string = true,
            b'[' | b'{' => {
                depth += 1;
                if depth >= LIMIT {
                    return Err(TooDeep {
                        line,
                        column: at - line_start + 1,
                    });
                }
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            b'\n' => {
                line += 1;
                line_start = at + 1;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Where a JSON value nested deeper than [`LIMIT`] levels starts in a text
/// read with `options`, as line and column from 1. Every reader of the tool
/// that takes comments or JSON5 counts with it before it parses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooDeep {
    /// The line, from 1.
    pub line: usize,
    /// The column, from 1, in characters.
    pub column: usize,
}

impl std::fmt::Display for TooDeep {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} on line {} column {}",
            refused(),
            self.line,
            self.column
        )
    }
}

/// Whether a text of JSON with comments or of JSON5, read with `options`,
/// stays within [`LIMIT`], counted on the scanner's tokens. A text the
/// scanner stops at stays within the limit up to there; the parser names
/// the error.
///
/// # Errors
///
/// The place of the collection that passes the limit.
pub fn jsonc(text: &str, options: &ParseOptions) -> Result<(), TooDeep> {
    let mut scanner = Scanner::new(
        text,
        &ScannerOptions {
            allow_single_quoted_strings: options.allow_single_quoted_strings,
            allow_hexadecimal_numbers: options.allow_hexadecimal_numbers,
            allow_unary_plus_numbers: options.allow_unary_plus_numbers,
            allow_bare_decimal_point_numbers: options.allow_bare_decimal_point_numbers,
            allow_non_finite_numbers: options.allow_non_finite_numbers,
            allow_extended_string_escapes: options.allow_extended_string_escapes,
        },
    );
    let mut depth = 0_usize;
    while let Ok(Some(token)) = scanner.scan() {
        match token {
            Token::OpenBrace | Token::OpenBracket => {
                depth += 1;
                if depth >= LIMIT {
                    let before = text.get(..scanner.token_start()).unwrap_or_default();
                    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
                    return Err(TooDeep {
                        line: before.matches('\n').count() + 1,
                        column: before.get(line_start..).unwrap_or_default().chars().count() + 1,
                    });
                }
            }
            Token::CloseBrace | Token::CloseBracket => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}
