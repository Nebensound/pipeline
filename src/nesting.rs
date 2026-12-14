//! How many collections a file of YAML or JSON that the tool reads may hold
//! inside one another: one limit, [`LIMIT`], for every file of the
//! repository the tool reads as YAML or JSON, held while the file is read.
//!
//! The files of a pull request nobody has reviewed yet are hostile input. The
//! readers the tool links build a value by recursion, and the tool walks it
//! by recursion too (to JSON, through merge keys, for the places of its
//! values), and so does dropping it. A file nested deep enough would run each
//! of them out of stack. Behind the limit, every such walk meets at most 127
//! collections inside one another.
//!
//! The limit is the one `serde_json` holds by default, and it stays switched
//! on: where the tool reads strict JSON into a value, the reader refuses such
//! a file by itself. YAML is counted on the parser's events, which it hands
//! out one by one, before the loader, which recurses, reads the file. JSON
//! with comments and JSON5 is parsed first, by a parser that holds a limit of
//! its own far above this one, and then counted on the scanner's tokens
//! ([`read_jsonc`]). The strict JSON the JSON check reads without building a
//! value, which `serde_json` does without its limit, is counted on its bytes
//! once it parses ([`json`]). A JSON file its reader cannot read for another
//! reason gets the reader's error, wherever in the file that error lies,
//! unless the reader stops at its own limit first; a YAML file is counted
//! while it is read, so one broken before the collection that reaches the
//! limit gets the reader's error, and one broken only after it the refusal.
//!
//! A YAML file is held to two bounds more in the same count: how many values
//! its aliases expand to in total ([`ALIASED`]), and how many bytes of text
//! those values hold ([`ALIASED_BYTES`]). The loader copies the value of an
//! anchor wherever an alias names it, the text of every scalar in it as well,
//! and an anchor may hold aliases itself. So a file of a few lines with
//! aliases of aliases ("billion laughs") would grow, in memory and in every
//! walk of its value, by a factor for each line, and so would one long scalar
//! named by many aliases. Behind the bounds, what the aliases of a file add
//! to what its text holds is at most a fixed amount.

use std::collections::BTreeMap;

use jsonc_parser::errors::{ParseError, ParseErrorKind};
use jsonc_parser::tokens::Token;
use jsonc_parser::{JsonValue, ParseOptions, Scanner, ScannerOptions};
use serde::de::DeserializeOwned;
use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::{Marker, ScanError};
use yaml_rust2::{Yaml, YamlLoader};

/// How many collections (lists or mappings, arrays or objects) inside one
/// another a file is refused at: 127 may lie inside one another, and a file
/// that opens a 128th inside them is refused where it opens, an empty one as
/// well, as `serde_json` refuses it by default.
pub const LIMIT: usize = 128;

/// What the tool says of a file that opens [`LIMIT`] collections inside one
/// another, at the place where it opens the last of them.
#[must_use]
pub fn refused() -> String {
    format!(
        "{LIMIT} collections inside one another, and the tool reads at most {}",
        LIMIT - 1
    )
}

/// How many values the aliases of a YAML file may expand to in total: each
/// alias expands to the value its anchor names, counted with every value that
/// one holds, each scalar, list and mapping once, and each alias within it
/// with the values it expands to. A file whose aliases expand to more is
/// refused at the alias that passes the bound, with [`aliased`].
///
/// The bound is far above what anchors are used for, a block of settings
/// written once and named in a few places: a hundred places that each name a
/// thousand values stay within it.
pub const ALIASED: usize = 100_000;

/// How many bytes of text the values the aliases of a YAML file expand to may
/// hold in total: the text of every scalar among them, a key as well. A file
/// whose aliases expand to more is refused at the alias that passes the
/// bound, with [`aliased_bytes`].
///
/// [`ALIASED`] alone would let one long scalar, named by many aliases, be
/// copied as often: a scalar of a megabyte, named a hundred thousand times,
/// is a hundred gigabytes once loaded. With both bounds, what the aliases of
/// a file add stays at some tens of megabytes, however the file is written,
/// while a block of settings of some kilobytes may still be named in a
/// hundred places.
pub const ALIASED_BYTES: usize = 1_000_000;

/// What the tool says of a YAML file whose aliases expand to more than
/// [`ALIASED`] values, at the place of the alias that passes it. The reader
/// that names the place adds it after this text, which ends the sentence.
#[must_use]
pub fn aliased() -> String {
    format!(
        "aliases expand to more than {ALIASED} values, which the tool does not read; write the \
         values out instead of using aliases."
    )
}

/// What the tool says of a YAML file whose aliases expand to more than
/// [`ALIASED_BYTES`] bytes of text, at the place of the alias that passes it,
/// as [`aliased`] does.
#[must_use]
pub fn aliased_bytes() -> String {
    format!(
        "aliases expand to more than {ALIASED_BYTES} bytes of text, which the tool does not \
         read; write the values out instead of using aliases."
    )
}

/// Whether the tool's count refuses a YAML text with `error`, for
/// [`LIMIT`], [`ALIASED`] or [`ALIASED_BYTES`], rather than the parser
/// naming an error of the text.
#[must_use]
pub fn refuses(error: &ScanError) -> bool {
    [refused(), aliased(), aliased_bytes()].contains(&error.info().to_owned())
}

/// Whether a YAML text stays below [`LIMIT`] and within [`ALIASED`] and
/// [`ALIASED_BYTES`]: block and flow collections count alike, and so does
/// the value an alias expands to, as deep as the node its anchor names and
/// with as many values and bytes of text as that node holds. The refusal is
/// an error at the place of the collection or the alias that passes the
/// limit, whose text is [`refused`], or of the alias that passes a bound,
/// whose text is [`aliased`] or [`aliased_bytes`].
///
/// A text that does not parse is counted up to where the parser stops: one
/// broken before it reaches the limit stays below it, and the reader that
/// loads it names the error; one broken only after it is refused.
///
/// # Errors
///
/// Where the text reaches the limit or passes a bound; or, on a line the
/// scanner stops at for its own limit on flow collections, the error the
/// text before that place holds, which the parser would have named.
pub fn yaml(text: &str) -> Result<(), ScanError> {
    match counted(text) {
        Err(error) if refuses(&error) => Err(error),
        // The scanner holds a limit of its own, 255 flow collections inside
        // one another, and looks ahead along a line for a key before it hands
        // the parser a token: on a line that opens more, it stops before the
        // parser sees the first. The text before where it stopped opens them
        // all, so it reaches this limit and shows where, unless it is broken
        // before that: then its error is the one the parser would have named.
        Err(error) if error.info() == FLOW_LIMIT => {
            let before: String = text.chars().take(error.marker().index()).collect();
            counted(&before)
        }
        _ => Ok(()),
    }
}

/// What the scanner of `yaml-rust2` says where a line opens more than 255
/// flow collections inside one another.
const FLOW_LIMIT: &str = "recursion limit exceeded";

/// The collections of a YAML text counted on the parser's events, one by
/// one, and the values and the bytes of text its aliases expand to: the
/// refusal where they reach [`LIMIT`] or pass [`ALIASED`] or
/// [`ALIASED_BYTES`], or the error the parser stops at.
fn counted(text: &str) -> Result<(), ScanError> {
    let mut parser = Parser::new_from_str(text);
    // The collections open now; for each, its anchor and its node's measure
    // so far.
    let mut open: Vec<(usize, Measure)> = Vec::new();
    // The anchors of the document so far, by the parser's number, with the
    // measure of the node each names. A node without an anchor is written
    // under 0, which no alias names.
    let mut anchors: BTreeMap<usize, Measure> = BTreeMap::new();
    // What the aliases of the file expand to so far.
    let mut expanded = Measure::default();
    loop {
        let (event, mark) = parser.next_token()?;
        // The measure of the node that ends here.
        let measure = match event {
            Event::StreamEnd => return Ok(()),
            Event::DocumentStart => {
                // An alias names an anchor of its own document only.
                anchors.clear();
                continue;
            }
            Event::SequenceStart(anchor, _) | Event::MappingStart(anchor, _) => {
                too_deep(open.len() + 1, mark)?;
                open.push((anchor, Measure::COLLECTION));
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let (anchor, measure) = open.pop().unwrap_or_default();
                anchors.insert(anchor, measure);
                measure
            }
            Event::Alias(anchor) => {
                // An alias of its own anchor while that is still open expands
                // to what the loader holds of it then: one value, empty.
                let measure = anchors.get(&anchor).copied().unwrap_or(Measure::EMPTY);
                too_deep(open.len() + measure.height, mark)?;
                expanded.add(measure);
                if expanded.values > ALIASED {
                    return Err(ScanError::new_string(mark, aliased()));
                }
                if expanded.bytes > ALIASED_BYTES {
                    return Err(ScanError::new_string(mark, aliased_bytes()));
                }
                measure
            }
            Event::Scalar(text, _, anchor, _) => {
                let measure = Measure {
                    bytes: text.len(),
                    ..Measure::EMPTY
                };
                anchors.insert(anchor, measure);
                measure
            }
            _ => continue,
        };
        if let Some((_, holding)) = open.last_mut() {
            holding.height = holding.height.max(measure.height + 1);
            holding.add(measure);
        }
    }
}

/// What a node of YAML holds, as the loader builds it: how many collections
/// inside one another, how many values and how many bytes of the scalars'
/// text, itself included and an alias within it counted as what it expands
/// to.
#[derive(Debug, Clone, Copy, Default)]
struct Measure {
    /// How many collections it holds inside one another, itself included.
    height: usize,
    /// How many values it holds, itself included.
    values: usize,
    /// How many bytes of text its scalars hold, its own if it is one.
    bytes: usize,
}

impl Measure {
    /// A scalar without text: no collection, one value.
    const EMPTY: Self = Self {
        height: 0,
        values: 1,
        bytes: 0,
    };

    /// A collection that holds nothing yet.
    const COLLECTION: Self = Self {
        height: 1,
        values: 1,
        bytes: 0,
    };

    /// Adds the values and the bytes of `other`, which this node holds or
    /// an alias expands to; the height is the caller's.
    fn add(&mut self, other: Self) {
        self.values = self.values.saturating_add(other.values);
        self.bytes = self.bytes.saturating_add(other.bytes);
    }
}

/// The refusal of `depth` collections inside one another, at `mark`, where
/// they reach [`LIMIT`].
fn too_deep(depth: usize, mark: Marker) -> Result<(), ScanError> {
    if depth < LIMIT {
        Ok(())
    } else {
        Err(ScanError::new_string(mark, refused()))
    }
}

/// Every document of a YAML text, as `yaml-rust2` loads it, once the text
/// stays below [`LIMIT`] and within [`ALIASED`] and [`ALIASED_BYTES`]
/// ([`yaml`]).
///
/// # Errors
///
/// Where the text reaches the limit, passes a bound or does not load.
pub fn load_yaml(text: &str) -> Result<Vec<Yaml>, ScanError> {
    yaml(text)?;
    YamlLoader::load_from_str(text)
}

/// Whether a text of strict JSON stays below [`LIMIT`], counted on its
/// bytes: every `[` and `{` outside a string. The reader of strict JSON reads
/// it in a loop of its own, without its limit, so the count is the tool's;
/// it is meant for a text that reader read, and counts its columns in bytes,
/// as that reader does.
///
/// It counts bytes, not the tokens of the scanner [`read_jsonc`] counts on,
/// since that scanner reads text only, and the reader of strict JSON passes
/// a string that holds bytes that are no UTF-8.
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

/// Where a text of JSON opens the collection that reaches [`LIMIT`], as line
/// and column from 1. The column counts as the reader of the text counts it
/// for its own errors: in bytes for strict JSON ([`json`]), in characters for
/// JSON with comments and JSON5 ([`read_jsonc`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooDeep {
    /// The line, from 1.
    pub line: usize,
    /// The column, from 1.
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

/// Why a text of JSON with comments or of JSON5 is not read.
#[derive(Debug)]
pub enum Unread {
    /// It reaches [`LIMIT`], at this place.
    TooDeep(TooDeep),
    /// It is broken before that: the parser's error.
    Broken(ParseError),
}

impl std::fmt::Display for Unread {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooDeep(deep) => deep.fmt(formatter),
            Self::Broken(error) => error.fmt(formatter),
        }
    }
}

/// The value of a text of JSON with comments or of JSON5, read with
/// `options`, once it stays below [`LIMIT`]; [`None`] for a text that holds
/// none.
///
/// The parser reads first, and holds a limit of its own, 512 collections
/// inside one another, where it stops without running out of stack. A text
/// it reads, or stops at for that limit, is then counted on the scanner's
/// tokens, so that the refusal stands where the text reaches this limit. A
/// text it stops at for anything else gets the parser's error, wherever in
/// the text that error lies, also after the place where it reaches this
/// limit.
///
/// # Errors
///
/// The place where the text reaches the limit, or the parser's error.
pub fn read_jsonc<'t>(
    text: &'t str,
    options: &ParseOptions,
) -> Result<Option<JsonValue<'t>>, Unread> {
    match jsonc_parser::parse_to_value(text, options) {
        Ok(value) => counted_jsonc(text, options)
            .map(|()| value)
            .map_err(Unread::TooDeep),
        Err(error) if matches!(error.kind(), ParseErrorKind::NestingDepthExceeded) => {
            Err(counted_jsonc(text, options)
                .err()
                .map_or(Unread::Broken(error), Unread::TooDeep))
        }
        Err(error) => Err(Unread::Broken(error)),
    }
}

/// The value of a text of JSON with comments or of JSON5, read with
/// `options` into `T` once [`read_jsonc`] reads it.
///
/// # Errors
///
/// The place where the text reaches the limit, or the parser's error, also
/// for a value that is no `T`.
pub fn read_jsonc_as<T: DeserializeOwned>(text: &str, options: &ParseOptions) -> Result<T, Unread> {
    read_jsonc(text, options)?;
    jsonc_parser::parse_to_serde_value(text, options).map_err(Unread::Broken)
}

/// Whether a text the parser of JSON with comments read, or stopped at for
/// its own limit, stays below [`LIMIT`], counted on the scanner's tokens.
fn counted_jsonc(text: &str, options: &ParseOptions) -> Result<(), TooDeep> {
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
