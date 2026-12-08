//! The check of the example of an environment file: every `.env.example`,
//! `.env.sample` and `.env.template` holds to the core of the format that
//! every reader of it reads the same way.
//!
//! The programs that read an environment file (the shell, Docker, and the
//! libraries of each programming language) agree on a core and differ around
//! it: white space around `=`, `export` in front, a comment after a value, a
//! value over several lines. The example is what a contributor copies, so a
//! line that one reader takes and another refuses is a fault on somebody
//! else's computer. The tool reads the file itself and starts no program.
//!
//! A file passes when it is UTF-8 without a byte order mark, its last line
//! ends with a line break, and every line is one of these:
//!
//! - empty;
//! - a comment, with `#` as its first character;
//! - an assignment `NAME=value`: the name one word, without white space, a
//!   quote, `#` or a control character, in the form of R0017
//!   (environment-variable-names) of the organization's coding guidelines,
//!   uppercase letters, digits and underscores, no digit first, and assigned
//!   by no line before it; `=` right after the name; and the value empty, or
//!   text without white space, quotes or `#`, or text in one pair of single
//!   or double quotes that closes at the end of the line. No value holds a
//!   control character, and a backslash stands only inside single quotes,
//!   where every reader takes it as it is.
//!
//! Text before `=` that is not one word makes the line none of the three. A
//! file whose lines end with CR LF gets one finding for it, at the first such
//! line, and each line is judged as if the CR were not there.
//!
//! An older name in another form passes where it is allowed by itself: the
//! line directly above its assignment is a comment that holds the allowance
//! `nebensound:allow(R0017)` and its reason, read by the one reader of
//! allowances ([`exception::allowances`]). It cannot stand on the
//! assignment's own line, since a value takes no comment after it. The
//! allowance covers that one assignment, and every other rule of the line
//! still holds for it. Phase 0 lists every name allowed this way with its
//! reason among the exceptions ([`excepted`]). An allowance without a reason
//! is the error `allowance-without-reason`, and one that allows nothing is a
//! finding: above a line that is no assignment, among them one whose text
//! before `=` is not one word, above a name that has the form anyway, or on
//! the last line.
//!
//! Every other line is a finding at its line, and at the column of what is
//! wrong. The check changes no file.

use std::collections::BTreeMap;

use super::{BOM, Check, Finding, Session};
use crate::annotate::Coverage;
use crate::exception::{self, Exception};
use crate::finding::Rule;
use crate::marker::ReadBytes;
use crate::path::RelativePath;

/// The rule of the coding guidelines a name is held to, as they cite it.
pub const NAME_RULE: &str = "R0017 (environment-variable-names)";

/// The identifier of [`NAME_RULE`], which its allowance names.
const NAME_RULE_ID: &str = "R0017";

/// What the check makes of one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Judged {
    /// What is wrong, each at its line and column.
    pub findings: Vec<Finding>,
    /// The names in another form that an allowance lets pass, in the order of
    /// the file.
    pub allowed: Vec<Allowed>,
}

/// A name in another form than [`NAME_RULE`] gives, allowed by the comment
/// above it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allowed {
    /// The line of the assignment, from 1.
    pub line: usize,
    /// The name.
    pub name: String,
    /// The reason the allowance gives.
    pub reason: String,
}

/// What a line is, as far as an allowance above it cares.
#[derive(Clone, Copy)]
enum Line<'t> {
    /// An assignment of this name, and whether the name has the form.
    Assignment(&'t str, bool),
    /// An allowance, with its reason when it gives one.
    Allowance(Option<&'t str>),
    /// Anything else.
    Other,
}

/// Runs the check; whether it found nothing.
pub(super) fn run(session: &mut Session<'_, '_, '_>) -> bool {
    session.log.line(&format!(
        "Every line is empty, a comment or an assignment NAME=value that every reader of an \
         environment file reads the same way, with a name in the form of {NAME_RULE}"
    ));
    let files = session.files.clone();
    let mut passed = true;
    for file in &files {
        let Some(bytes) = session.contents(file) else {
            passed = false;
            continue;
        };
        for finding in &judged(&bytes).findings {
            session.finding(file, finding);
            passed = false;
        }
    }
    passed
}

/// The names an allowance lets pass in every file the check covers, each as
/// an exception, for the list of phase 0. A file that cannot be read is
/// passed over: the check says why when it runs.
#[must_use]
pub fn excepted<'a>(
    files: impl IntoIterator<Item = (&'a RelativePath, &'a Coverage)>,
    read: &ReadBytes<'_>,
) -> Vec<Exception> {
    let directive = exception::directive(NAME_RULE_ID);
    files
        .into_iter()
        .filter(|(_, coverage)| {
            matches!(coverage, Coverage::Covered(check) if check.as_str() == Check::Dotenv.name())
        })
        .filter_map(|(path, _)| read(path).ok().map(|bytes| (path, bytes)))
        .flat_map(|(path, bytes)| {
            judged(&bytes)
                .allowed
                .into_iter()
                .map(|allowed| Exception {
                    file: path.to_string(),
                    line: Some(allowed.line - 1),
                    what: format!("{directive} for the name {:?}", allowed.name),
                    reason: allowed.reason,
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// What the check makes of the example of an environment file: what is wrong,
/// each finding at its line and column, and the names an allowance lets pass.
#[must_use]
pub fn judged(bytes: &[u8]) -> Judged {
    let mut judged = Judged::default();
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            // The part before the first byte that is not UTF-8 is, so the
            // place of that byte can be counted in characters.
            let read = String::from_utf8_lossy(&bytes[..error.valid_up_to()]);
            let line = read.matches('\n').count() + 1;
            let column = column_after(read.rsplit('\n').next().unwrap_or_default());
            judged.findings.push(Finding {
                position: Some((line, column)),
                message: format!("not a valid environment file: it is not UTF-8 ({error})"),
            });
            return judged;
        }
    };
    let findings = &mut judged.findings;
    let text = match text.strip_prefix(BOM) {
        Some(rest) => {
            findings.push(Finding {
                position: Some((1, 1)),
                message: "the file starts with a byte order mark, which not every reader passes \
                          over, so the first name would carry it; save the file without one"
                    .to_owned(),
            });
            rest
        }
        None => text,
    };
    let (body, ended) = match text.strip_suffix('\n') {
        Some(body) => (body, true),
        None => (text, text.is_empty()),
    };
    if body.is_empty() && ended {
        return judged;
    }
    let directive = exception::directive(NAME_RULE_ID);
    let mut assigned: BTreeMap<&str, usize> = BTreeMap::new();
    // The allowance on the line before, with its line and its reason.
    let mut pending: Option<(usize, Option<&str>)> = None;
    let mut number = 0;
    let mut crlf = false;
    let last = body.split('\n').count();
    for line in body.split('\n') {
        number += 1;
        let line = without_cr(line, ended || number < last, &mut crlf, number, findings);
        let allowance = pending.take();
        let allowed = allowance.is_some_and(|(_, reason)| reason.is_some());
        let mut lines = Lines {
            line,
            number,
            findings,
        };
        let what = lines.judge(allowed, &mut assigned, &directive);
        if let Some((at, reason)) = allowance {
            match (what, reason) {
                (Line::Assignment(_, true), _) => findings.push(pointless(
                    at,
                    &format!("the name on the line below has the form of {NAME_RULE} already"),
                )),
                (Line::Assignment(name, false), Some(reason)) => judged.allowed.push(Allowed {
                    line: number,
                    name: name.to_owned(),
                    reason: reason.to_owned(),
                }),
                (Line::Assignment(_, false), None) => {}
                (Line::Allowance(_) | Line::Other, _) => {
                    findings.push(pointless(at, "the line below is no assignment NAME=value"));
                }
            }
        }
        if let Line::Allowance(reason) = what {
            pending = Some((number, reason));
        }
    }
    if let Some((at, _)) = pending {
        findings.push(pointless(at, "no line follows it"));
    }
    if !ended {
        findings.push(Finding {
            position: Some((
                number,
                column_after(body.rsplit('\n').next().unwrap_or_default()),
            )),
            message: "the last line has no line end, and a reader may drop it or join it to \
                      what comes after; end it with a line break"
                .to_owned(),
        });
    }
    judged
}

/// The line without the CR before its LF. Such a CR is said once, at the first
/// line that ends with one (`crlf` says whether it was), and the line is
/// judged without it; a CR at the end of a last line without a line end
/// (`ends` false) is part of that line.
fn without_cr<'t>(
    line: &'t str,
    ends: bool,
    crlf: &mut bool,
    number: usize,
    findings: &mut Vec<Finding>,
) -> &'t str {
    match line.strip_suffix('\r') {
        Some(stripped) if ends => {
            if !*crlf {
                *crlf = true;
                findings.push(Finding {
                    position: Some((number, column_after(stripped))),
                    message: "the line ends with CR LF, and the shell keeps the CR in the value \
                              while other readers drop it; save the file with LF line ends"
                        .to_owned(),
                });
            }
            stripped
        }
        _ => line,
    }
}

/// The finding on an allowance on line `at` that allows nothing, and why.
fn pointless(at: usize, why: &str) -> Finding {
    let directive = exception::directive(NAME_RULE_ID);
    Finding {
        position: Some((at, 1)),
        message: format!(
            "{directive} lets nothing stay: {why}. Remove it, or move it onto the line directly \
             above the assignment of a name in another form than {NAME_RULE} gives"
        ),
    }
}

/// One line of a file being judged, and where its findings go.
struct Lines<'t, 'f> {
    /// The line, without its line end.
    line: &'t str,
    /// Its number, from 1.
    number: usize,
    /// The findings of the file.
    findings: &'f mut Vec<Finding>,
}

impl<'t> Lines<'t, '_> {
    /// A finding at a byte offset in the line.
    fn at(&mut self, offset: usize, message: String) {
        self.findings.push(Finding {
            position: Some((self.number, column(self.line, offset))),
            message,
        });
    }

    /// The finding on a line that is none of the three.
    fn none(&mut self, offset: usize) {
        self.at(
            offset,
            "the line is no empty line, no comment with # as its first character, and no \
             assignment NAME=value"
                .to_owned(),
        );
    }

    /// A comment: an allowance where it holds one, with the error
    /// `allowance-without-reason` where that gives no reason. The first
    /// allowance of the comment counts; one comment allows one assignment.
    fn comment(&mut self, directive: &str) -> Line<'t> {
        let Some(&(offset, reason)) = exception::allowances(self.line, directive).first() else {
            return Line::Other;
        };
        if reason.is_none() {
            let why = format!("the name below may stay in another form than {NAME_RULE} gives");
            self.at(
                offset,
                format!(
                    "{}: {}",
                    Rule::AllowanceWithoutReason.code(),
                    exception::without_reason(directive, &why)
                ),
            );
        }
        Line::Allowance(reason)
    }

    /// Judges the line, with the names the lines before it assign, each with
    /// its line, and says what it is. `allowed` says whether an allowance with
    /// a reason stands above it.
    fn judge(
        &mut self,
        allowed: bool,
        assigned: &mut BTreeMap<&'t str, usize>,
        directive: &str,
    ) -> Line<'t> {
        let line = self.line;
        if line.starts_with('#') {
            return self.comment(directive);
        }
        if line.is_empty() {
            return Line::Other;
        }
        if line.starts_with(char::is_whitespace) {
            self.none(0);
            return Line::Other;
        }
        // `export` in front is the shell's, and is said apart; what follows it
        // is judged as the line it would be without it.
        let mut start = 0;
        if let Some(rest) = line.strip_prefix("export")
            && rest.starts_with(char::is_whitespace)
        {
            self.at(
                0,
                "export in front of an assignment is read by the shell and not by every other \
                 reader; write NAME=value alone"
                    .to_owned(),
            );
            start = line.len() - rest.trim_start().len();
        }
        let rest = &line[start..];
        let Some(equals) = rest.find('=') else {
            self.none(start);
            return Line::Other;
        };
        let written = &rest[..equals];
        let name = written.trim_end();
        // A name is one word first; only a word is held to R0017, and only
        // that question can an allowance answer.
        if !is_word(name) {
            self.none(start);
            return Line::Other;
        }
        if name.len() < written.len() {
            self.at(
                start + name.len(),
                "white space between the name and =, which not every reader takes; write = \
                 right after the name"
                    .to_owned(),
            );
        }
        let formed = is_name(name);
        if !formed && !allowed {
            self.at(
                start,
                format!(
                    "the name {name:?} breaks {NAME_RULE}: the name of an environment variable \
                     holds only uppercase letters, digits and underscores, and does not start \
                     with a digit. Rename it, or allow an older name by itself with the comment \
                     \"# {directive} <reason>\" directly above it"
                ),
            );
        }
        let after = start + equals + 1;
        let value = line[after..].trim_start();
        let value_at = line.len() - value.len();
        if value_at > after {
            self.at(
                after,
                "white space after =, which not every reader takes; write the value right \
                 after ="
                    .to_owned(),
            );
        }
        if let Some((offset, message)) = value_finding(value) {
            self.at(value_at + offset, message);
        }
        match assigned.get(name) {
            Some(earlier) => {
                let earlier = *earlier;
                self.at(
                    start,
                    format!(
                        "{name:?} is assigned already on line {earlier}, and readers differ in \
                         which value they keep; assign it once"
                    ),
                );
            }
            None => {
                assigned.insert(name, self.number);
            }
        }
        Line::Assignment(name, formed)
    }
}

/// What is wrong with a value, at its offset in bytes from the start of the
/// value; [`None`] for a value every reader reads the same way.
fn value_finding(value: &str) -> Option<(usize, String)> {
    let quote = value
        .chars()
        .next()
        .filter(|first| matches!(first, '"' | '\''));
    if let Some(quote) = quote {
        let Some(closing) = value[1..].find(quote).map(|offset| offset + 1) else {
            return Some((
                0,
                format!(
                    "the value opens a quote ({quote}) and does not close it on this line; a \
                     value stays on one line, in one pair of quotes"
                ),
            ));
        };
        let inside = &value[1..closing];
        let refused = inside
            .char_indices()
            .find(|&(_, found)| found.is_control() || (quote == '"' && found == '\\'));
        if let Some((offset, found)) = refused {
            return Some((1 + offset, refused_message(found)));
        }
        let end = closing + 1;
        return (end < value.len()).then(|| {
            (
                end,
                "the value goes on after its closing quote, and readers differ in what they make \
                 of the rest; end the line with the quote"
                    .to_owned(),
            )
        });
    }
    let (offset, found) = value.char_indices().find(|&(_, found)| {
        found.is_whitespace() || found.is_control() || matches!(found, '#' | '"' | '\'' | '\\')
    })?;
    let message = if found.is_whitespace() {
        "the value holds white space outside quotes, where readers differ in where it ends; put \
         the value in quotes"
            .to_owned()
    } else if found == '#' {
        "the value holds # outside quotes, which some readers take as the start of a comment; \
         put the value in quotes"
            .to_owned()
    } else if matches!(found, '"' | '\'') {
        "the value holds a quote after its start, and readers differ in what it means there; put \
         the whole value in one pair of quotes"
            .to_owned()
    } else {
        refused_message(found)
    };
    Some((offset, message))
}

/// The finding on a character no value holds where it stands: a control
/// character anywhere, a backslash outside single quotes.
fn refused_message(found: char) -> String {
    if found == '\\' {
        "the value holds a backslash outside single quotes, which some readers take as the start \
         of an escape and others as it is; put the value in single quotes"
            .to_owned()
    } else {
        format!(
            "the value holds the control character U+{:04X}, which some readers keep and others \
             drop or end the value at; write the value without it",
            u32::from(found)
        )
    }
}

/// Whether the text before `=` is one word, as a name has to be before it is
/// held to [`NAME_RULE`]: not empty, and without white space, a quote, `#` or
/// a control character.
fn is_word(text: &str) -> bool {
    !text.is_empty()
        && !text.chars().any(|found| {
            found.is_whitespace() || found.is_control() || matches!(found, '"' | '\'' | '#')
        })
}

/// Whether a name has the form of [`NAME_RULE`]: uppercase letters, digits
/// and underscores, no digit first.
fn is_name(name: &str) -> bool {
    name.bytes()
        .next()
        .is_some_and(|first| !first.is_ascii_digit())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

/// The column of a byte offset in a line, counted in characters from 1.
fn column(line: &str, offset: usize) -> usize {
    line[..offset].chars().count() + 1
}

/// The column right after the end of a line.
fn column_after(line: &str) -> usize {
    line.chars().count() + 1
}
