//! The version writer `asciidoc`: the version of the plan in the header of
//! the unit's `AsciiDoc` documents.
//!
//! `AsciiDoc` keeps the version of a document in the attribute `revnumber`,
//! which Asciidoctor shows in the header of a page. No document in the tree
//! has to carry one, because the history is the truth. So the version a unit
//! carries at the commit at hand is written into the checkout of the run,
//! immediately before building, and never committed.
//!
//! Every unit of the plan with the writer `asciidoc` that the commit at hand
//! touches gets the version of the commit, `-pr.<number>` behind it on a pull
//! request. Any other unit gets nothing, and its documents are not read.
//!
//! The documents of a unit are the files below its path that the check
//! `asciidoc` checks, as the build `asciidoctor` takes them: a file an
//! `[[exclude]]` takes out of the check is no document. A document below two
//! units that get a version belongs to the innermost of them alone: it gets
//! that unit's version and counts for no other, which is decided before it is
//! read, so it is read and reported once. Each is read as the check reads it
//! ([`read_text`]): a symbolic link, or a file behind one, is left out with a
//! line in the log. Every document in which the writer reads a title gets the
//! version; one without gets nothing, and the log names it: it is a part other
//! documents include, or a document with no place where a version is shown.
//! Whether another document includes it is not looked at: only Asciidoctor
//! knows that, and the writer starts no program.
//!
//! The header is read by the rules of Asciidoctor ([`written`]):
//!
//! - before the title, blank lines, comment lines (`//`), comment blocks
//!   (`////`, which may hold blank lines) and attribute entries;
//! - the title: the first line after those, `= Title` or `# Title`. A title
//!   of two lines, the text underlined, is not read as one, nor is one below
//!   a line of block metadata (`[...]`, `.Title`) or a preprocessor
//!   directive; the document then counts as one without a title;
//! - attribute entries, comments and preprocessor directives, then an author
//!   line, the same again, a revision line, and the same again, up to the
//!   first blank line outside a comment block, or the first line that is none
//!   of these, which starts the body.
//!
//! An attribute entry is `:name:` or `:name: value`, its value continued on
//! the next line where a line ends in ` \` or ` +`; `:name!:` and `:!name:`
//! unset the attribute, and count as entries of it as well. A name is
//! compared the way Asciidoctor stores it: lowercased, without the characters
//! that are no letter, digit, `_` or `-`. The lines between a condition
//! (`ifdef::name[]`, `ifndef::name[]`, `ifeval::[expression]`) and its
//! `endif::` are not the writer's: an entry there is not counted, and no line
//! is added there; a condition on one line (`ifdef::name[text]`) is such a
//! line itself. An `include::` is passed over, and what it brings in is not
//! read.
//!
//! In that header:
//!
//! - the last attribute entry of `revnumber` outside every condition, set or
//!   unset, becomes `:revnumber: <version>`, its continued lines with it;
//! - a header without one gets `:revnumber: <version>` as a new line at its
//!   end. Where the header ends inside a condition, the line goes above the
//!   outermost condition open there. Where it ends after an entry whose value
//!   is still continued, which would take the line into its value, it goes
//!   above that entry.
//!
//! The entry holds over a revision line that states another number:
//! Asciidoctor takes the number of a revision line only for an attribute not
//! set before it, and an entry after it sets the attribute again. The
//! revision line itself, its date and its remark stay as they are. Nothing
//! else in the file changes. A line ends at a line feed, a carriage return
//! before it belonging to the ending, and the new line ends the way the line
//! above it ends; in a file without a final line break, the way the first
//! line of the file that has one ends, else with a line feed, and the file
//! keeps ending without one.
//!
//! Where a header ends and which entry holds is Asciidoctor's to say, and the
//! text cannot settle it everywhere. An entry of `revnumber` inside a
//! condition, or after a condition that holds a blank line, an `include::` in
//! the header that sets the attribute, an entry whose continued value is
//! still open where the header ends, and a title the writer does not read as
//! one can each leave a page with another version or none. The build
//! `asciidoctor` of a unit that selects the writer therefore asks Asciidoctor
//! and fails at every document it builds a page of to which Asciidoctor gives
//! a header with a title and whose `revnumber` is not the version of the run,
//! in the header or in the footer of its page, so none of them passes in
//! silence.
//!
//! A document that already holds what it should is not written, so a second
//! call changes nothing. Every document is read before the first one is
//! written, so only a document that cannot be written back leaves the others
//! written.

use thiserror::Error;

use super::Order;
use crate::Analysis;
use crate::files;
use crate::report::shown;
use crate::repository::{Repository, Unread, left_out, read_text};

/// The writer this module is, as the register names it.
pub const ASCIIDOC: &str = "asciidoc";

/// The check whose files are the documents of a unit.
const CHECK: &str = "asciidoc";

/// The attribute that holds the version.
const REVNUMBER: &str = "revnumber";

/// The two endings of a line that continue the value of an attribute entry
/// on the next line.
const CONTINUATIONS: [&str; 2] = [" \\", " +"];

/// One reason the versions are not written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The document it is at; [`None`] for one at a unit.
    pub document: Option<String>,
    /// What is wrong, one sentence.
    pub message: String,
}

/// Why the versions could not be written into the documents: what was found,
/// each at its document or at its unit.
///
/// Its text names each finding on a line of its own, one at a document after
/// the document's path, written the way [`shown`] writes it: a file name can
/// hold a line break or another control character, and the text goes into a
/// step's log.
#[derive(Debug, Error)]
#[error("{}", listed(.0))]
pub struct WriteError(pub Vec<Finding>);

/// The findings, one line each, a finding at a document after its path.
fn listed(found: &[Finding]) -> String {
    found
        .iter()
        .map(|finding| match &finding.document {
            Some(document) => format!("{}: {}", shown(document), finding.message),
            None => finding.message.clone(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Writes the version of every unit with the writer `asciidoc` into its
/// documents and returns what it did, one line per sentence.
///
/// # Errors
///
/// Returns [`WriteError`] with every document that cannot be read or is not
/// UTF-8 and every unit that gets a version and holds no document of its own
/// in which the writer reads a title, once all of them are read, and then nothing is written; or with
/// the document that cannot be written back.
pub fn write(
    repository: &Repository,
    analysis: &Analysis,
    orders: &[Order],
) -> Result<String, WriteError> {
    let selecting: Vec<&Order> = orders
        .iter()
        .filter(|order| {
            order
                .writers
                .iter()
                .any(|writer| writer.as_str() == ASCIIDOC)
        })
        .collect();
    let mut said = Vec::new();
    let mut found = Vec::new();
    let mut changed = Vec::new();
    for order in &selecting {
        let Some(version) = &order.version else {
            said.push(format!(
                "{} is not touched by this commit, so nothing is written for it.",
                order.unit
            ));
            continue;
        };
        said.push(format!("{}: its documents get {version}.", order.unit));
        let mut titled = false;
        let mut readable = true;
        for document in files::covered(analysis, CHECK, &order.path) {
            let path = document.to_string();
            if let Some(inner) = selecting.iter().find(|other| {
                other.version.is_some()
                    && other.path != order.path
                    && order.path.contains(&other.path)
                    && other.path.contains(document)
            }) {
                said.push(format!(
                    "{} belongs to {}, which lies inside and gets a version of its own.",
                    shown(&path),
                    inner.unit
                ));
                continue;
            }
            let text = match read_text(repository.root(), &path, "AsciiDoc") {
                Ok(text) => text,
                Err(Unread::LeftOut(refused)) => {
                    said.push(left_out(&path, &refused));
                    continue;
                }
                Err(Unread::Failed(message)) => {
                    found.push(Finding {
                        document: Some(path),
                        message,
                    });
                    readable = false;
                    continue;
                }
            };
            let Some(text_with) = written(&text, version) else {
                said.push(format!(
                    "{} has no title the writer reads, so it gets no version: it is a part \
                     other documents include, or a document with no place where a version is \
                     shown.",
                    shown(&path)
                ));
                continue;
            };
            titled = true;
            if text_with != text {
                changed.push((path, text_with));
            }
        }
        if readable && !titled {
            found.push(Finding {
                document: None,
                message: format!(
                    "{} selects the version writer asciidoc, and holds no AsciiDoc document of \
                     its own in which the writer reads a title, `= Title` or `# Title` as the \
                     first line after blank lines, comments and attribute entries: there is no \
                     document to give the version to",
                    order.unit
                ),
            });
        }
    }
    if !found.is_empty() {
        return Err(WriteError(found));
    }
    if changed.is_empty() {
        said.push("Nothing to write: every document already holds its version.".to_owned());
    }
    for (path, text) in changed {
        repository.write(&path, &text).map_err(|error| {
            WriteError(vec![Finding {
                document: Some(path.clone()),
                message: format!("could not be written: {error}"),
            }])
        })?;
        said.push(format!("Wrote {}.", shown(&path)));
    }
    Ok(said.join("\n"))
}

/// The text of a document with `version` written into its header, as the
/// [module](self) describes it; the same text when it holds that already.
/// [`None`] when its header has no document title.
#[must_use]
pub fn written(text: &str, version: &str) -> Option<String> {
    let lines = lines(text);
    let mut reader = Reader {
        lines: &lines,
        at: 0,
        last: None,
        open: None,
        unclosed: false,
        header: false,
        conditions: Vec::new(),
    };
    let first = loop {
        let line = reader.peek()?;
        if line.is_empty() {
            reader.at += 1;
        } else if !reader.metadata() {
            break line;
        }
    };
    if !title(first) {
        return None;
    }
    reader.at += 1;
    reader.open = None;
    reader.header = true;
    reader.metadata_lines();
    // The author line, and after it the revision line: each the next line
    // that is not blank, the revision line only where Asciidoctor reads one.
    if reader.next_text().is_some() {
        reader.at += 1;
        reader.metadata_lines();
        if reader.next_text().is_some_and(revision) {
            reader.at += 1;
            reader.metadata_lines();
        }
    }
    let entry = format!(":{REVNUMBER}: {version}");
    Some(match reader.last {
        Some(Entry {
            value: Some(value), ..
        }) if value == version => text.to_owned(),
        Some(Entry { start, end, .. }) => format!("{}{entry}{}", &text[..start], &text[end..]),
        None => {
            let at = reader
                .conditions
                .first()
                .copied()
                .or(reader.open)
                .or_else(|| lines.get(reader.at).map(|line| line.start))
                .unwrap_or(text.len());
            let (before, after) = text.split_at(at);
            if let Some(ending) = ["\r\n", "\n"]
                .into_iter()
                .find(|ending| before.ends_with(ending))
            {
                format!("{before}{entry}{ending}{after}")
            } else {
                let ending = match text.find('\n') {
                    Some(at) if text[..at].ends_with('\r') => "\r\n",
                    _ => "\n",
                };
                format!("{before}{ending}{entry}")
            }
        }
    })
}

/// One line of a document.
struct Line<'t> {
    /// Where it starts in the text.
    start: usize,
    /// Where its text ends, before its line break.
    end: usize,
    /// Its text as Asciidoctor reads it: without the line break, without
    /// white space at its end, and on the first line without a byte order
    /// mark.
    text: &'t str,
}

/// The lines of a document, each ended by a line feed or by the end of the
/// text.
fn lines(text: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for piece in text.split_inclusive('\n') {
        let content = piece.strip_suffix('\n').unwrap_or(piece);
        let content = content.strip_suffix('\r').unwrap_or(content);
        let mut read = content.trim_end();
        if start == 0 {
            read = read.strip_prefix('\u{feff}').unwrap_or(read);
        }
        lines.push(Line {
            start,
            end: start + content.len(),
            text: read,
        });
        start += piece.len();
    }
    lines
}

/// An attribute entry of `revnumber`, from the start of its first line to
/// the end of its last, without that line's break.
struct Entry {
    start: usize,
    end: usize,
    /// The value it sets on one line; [`None`] for one that unsets the
    /// attribute or continues its value.
    value: Option<String>,
}

/// The header as it is read, line by line.
struct Reader<'l, 't> {
    lines: &'l [Line<'t>],
    /// The line to read next.
    at: usize,
    /// The last entry of `revnumber` read.
    last: Option<Entry>,
    /// Where the last line read starts when it is an attribute entry whose
    /// value is still continued: a line after it would join that value.
    open: Option<usize>,
    /// Whether the line to read next opens a comment block that is never
    /// closed, which takes the rest of the document.
    unclosed: bool,
    /// Whether the title is read: only after it does a preprocessor
    /// directive belong to the header.
    header: bool,
    /// Where each condition open at the line to read next starts, the
    /// outermost first.
    conditions: Vec<usize>,
}

impl<'t> Reader<'_, 't> {
    /// The line to read next, as Asciidoctor reads it.
    fn peek(&self) -> Option<&'t str> {
        self.lines.get(self.at).map(|line| line.text)
    }

    /// The line to read next when the header may take it as an author or a
    /// revision line: it is not blank, and opens no comment block that takes
    /// the rest of the document.
    fn next_text(&self) -> Option<&'t str> {
        self.peek()
            .filter(|line| !line.is_empty() && !self.unclosed)
    }

    /// Reads every line in a row that [`Self::metadata`] reads.
    fn metadata_lines(&mut self) {
        while self.metadata() {}
    }

    /// Reads one line that may stand anywhere in the header, with what
    /// belongs to it: a comment line, a comment block up to the line that
    /// closes it, after the title a preprocessor directive, or an attribute
    /// entry with the lines its value is continued on. Whether it read one: a comment block
    /// that is never closed takes the rest of the document, and is not read.
    fn metadata(&mut self) -> bool {
        let Some(line) = self.peek() else {
            return false;
        };
        if line.len() >= 4 && line.bytes().all(|byte| byte == b'/') {
            let Some(close) = self.lines[self.at + 1..]
                .iter()
                .position(|other| other.text == line)
            else {
                self.unclosed = true;
                return false;
            };
            self.at += close + 2;
        } else if line.starts_with("//") && !line.starts_with("///") {
            self.at += 1;
        } else if let Some(directive) = directive(line).filter(|_| self.header) {
            match directive {
                Directive::Open => self.conditions.push(self.lines[self.at].start),
                Directive::Close => {
                    self.conditions.pop();
                }
                Directive::Pass => {}
            }
            self.at += 1;
        } else if let Some((name, value)) = entry(line) {
            self.entry(name, value);
            return true;
        } else {
            return false;
        }
        self.open = None;
        true
    }

    /// Reads the attribute entry at hand, `name` with `value`, and the lines
    /// its value is continued on: each following line that is not blank,
    /// while the line before it ends in the same continuation.
    fn entry(&mut self, name: &str, value: Option<&str>) {
        let first = self.at;
        let continuation = value.and_then(|value| {
            CONTINUATIONS
                .into_iter()
                .find(|continuation| value.ends_with(continuation))
        });
        self.at += 1;
        let mut open = continuation.is_some();
        if let Some(continuation) = continuation {
            while let Some(next) = self.peek().filter(|next| !next.is_empty()) {
                self.at += 1;
                if !next.trim_start().ends_with(continuation) {
                    open = false;
                    break;
                }
            }
        }
        let start = self.lines[first].start;
        if attribute(name) == REVNUMBER && self.conditions.is_empty() {
            let unset = name.starts_with('!') || name.ends_with('!');
            self.last = Some(Entry {
                start,
                end: self.lines[self.at - 1].end,
                value: value
                    .filter(|_| !unset && continuation.is_none())
                    .map(str::to_owned),
            });
        }
        self.open = open.then_some(start);
    }
}

/// The name and the value of an attribute entry, `:name:` or `:name: value`,
/// as Asciidoctor reads one: the name, after a `!` that unsets it, starts
/// with a letter, a digit or `_` and holds no colon, and the value stands
/// after a space or a tab.
fn entry(line: &str) -> Option<(&str, Option<&str>)> {
    let (name, after) = line.strip_prefix(':')?.split_once(':')?;
    name.strip_prefix('!')
        .unwrap_or(name)
        .chars()
        .next()
        .filter(|first| first.is_alphanumeric() || *first == '_')?;
    if after.is_empty() {
        return Some((name, None));
    }
    let value = after.strip_prefix([' ', '\t'])?;
    Some((name, Some(value.trim_start_matches([' ', '\t']))))
}

/// The attribute an entry's name stands for: lowercased, without the
/// characters that are no letter, digit, `_` or `-`, among them a `!` that
/// unsets it.
fn attribute(name: &str) -> String {
    name.chars()
        .filter(|character| character.is_alphanumeric() || matches!(character, '_' | '-'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// What a preprocessor directive does to the conditions open around it.
enum Directive {
    /// It opens a condition: `ifdef::name[]`, `ifndef::name[]` or
    /// `ifeval::[expression]`.
    Open,
    /// It closes the innermost one: `endif::name[]`.
    Close,
    /// It opens none: an `include::` or a condition on one line,
    /// `ifdef::name[text]`, which is itself a line of the condition.
    Pass,
}

/// The preprocessor directive a line is, if it is one.
fn directive(line: &str) -> Option<Directive> {
    let starts = |names: &[&str]| names.iter().any(|name| line.starts_with(name));
    if !line.ends_with(']') {
        None
    } else if starts(&["endif::"]) {
        Some(Directive::Close)
    } else if starts(&["ifeval::"]) || (starts(&["ifdef::", "ifndef::"]) && line.ends_with("[]")) {
        Some(Directive::Open)
    } else if starts(&["ifdef::", "ifndef::", "include::"]) {
        Some(Directive::Pass)
    } else {
        None
    }
}

/// Whether a line is the title of a document: `=` or `#`, then a space or a
/// tab, then text.
fn title(line: &str) -> bool {
    line.strip_prefix(['=', '#'])
        .is_some_and(|rest| rest.starts_with([' ', '\t']) && !rest.trim().is_empty())
}

/// Whether Asciidoctor reads a line as a revision line: every line does but
/// one that starts with a colon and in which every comma is followed by a
/// colon.
fn revision(line: &str) -> bool {
    !line.starts_with(':')
        || line
            .match_indices(',')
            .any(|(at, _)| !line[at + 1..].starts_with(':'))
}
