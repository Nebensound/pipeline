//! Exceptions: how anything is excepted from a check of the pipeline, in one
//! model of three forms ([the reference](../docs/declaration.md#exceptions)).
//!
//! An exception stands as near as it can to what it excepts, names exactly
//! that, and gives its reason:
//!
//! 1. **A place in a file**: an allowance in a comment beside it,
//!    `nebensound:allow(<rule>)` and its reason ([`allowances`]). What stands
//!    in the parentheses is the rule the place departs from: the identifier of
//!    the organization's coding guidelines where the finding enforces one of
//!    their rules, such as `R0017`, the tool's own name otherwise, such as
//!    `todo`.
//! 2. **A whole file**: an `[[exclude]]` entry of the declaration, with `path`
//!    and `reason` ([`excluded`]).
//! 3. **Something that is no file of the repository**: an entry of the policy
//!    file of a check, with a reason, such as an advisory or a licence of a
//!    dependency in `rust-dependencies.toml`
//!    ([`crate::rust_dependencies::excepted`]).
//!
//! The three hold to the same rules: an exception without a reason is an
//! error, an exception that excepts nothing is a finding, and phase 0 lists
//! every exception that takes effect, with its reason, in one list
//! ([`report`]).
//!
//! This module holds the one reader of an allowance: every check that takes
//! one calls [`allowances`], and none recognises the directive or its reason
//! by code of its own.

use std::fmt;

use crate::model::Exclusion;
use crate::path::RelativePath;
use crate::report::shown;

/// The file of the declaration, where the exclusions stand.
const DECLARATION: &str = ".nebensound/repo.toml";

/// An exception that takes effect, as phase 0 lists it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Exception {
    /// The file it stands in, from the root of the repository.
    pub file: String,
    /// Its line in that file, from 1, where it stands at a line.
    pub line: Option<usize>,
    /// What it excepts, in words.
    pub what: String,
    /// The reason it gives.
    pub reason: String,
}

impl fmt::Display for Exception {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let place = match self.line {
            Some(line) => format!("{}:{line}", self.file),
            None => self.file.clone(),
        };
        write!(f, "{place}: {}: {}", self.what, self.reason)
    }
}

/// The directive of an allowance for `rule`: the rule a place departs from,
/// such as `todo` for a marker of an open task without an issue, or the
/// identifier of a rule of the coding guidelines, such as `R0017`.
#[must_use]
pub fn directive(rule: &str) -> String {
    format!("nebensound:allow({rule})")
}

/// Every allowance of `directive` in a line, in the order they stand: where
/// it starts, and its reason, the rest of the line without the white space
/// around it, when that holds a letter or a digit. It counts where it stands
/// as a word and is followed by white space or the end of the line.
#[must_use]
pub fn allowances<'l>(line: &'l str, directive: &str) -> Vec<(usize, Option<&'l str>)> {
    line.match_indices(directive)
        .filter_map(|(offset, _)| {
            let after = line.get(offset + directive.len()..).unwrap_or_default();
            if !starts_word(line, offset)
                || after.chars().next().is_some_and(|c| !c.is_whitespace())
            {
                return None;
            }
            let reason = after
                .chars()
                .any(char::is_alphanumeric)
                .then(|| after.trim());
            Some((offset, reason))
        })
        .collect()
}

/// The reason of an allowance as the list of exceptions shows it: up to the
/// mark that closes its comment on the line, `-->` or `*/`, where the text
/// before that mark holds a letter or a digit; else as it was read.
#[must_use]
pub fn listed_reason(reason: &str) -> &str {
    ["-->", "*/"]
        .iter()
        .filter_map(|closing| reason.find(closing))
        .min()
        .map(|end| reason[..end].trim_end())
        .filter(|before| before.chars().any(char::is_alphanumeric))
        .unwrap_or(reason)
}

/// The words of the error `allowance-without-reason` on an allowance of
/// `directive`, which says `why` the place it allows may stay.
#[must_use]
pub fn without_reason(directive: &str, why: &str) -> String {
    format!("{directive} gives no reason why {why}. Write the reason behind it, on the same line")
}

/// Whether something that starts at `offset` in `line` stands as a word: the
/// start of the line or a character that is no letter, digit or `_` before
/// it.
#[must_use]
pub fn starts_word(line: &str, offset: usize) -> bool {
    line.get(..offset)
        .unwrap_or_default()
        .chars()
        .next_back()
        .is_none_or(|before| !(before.is_alphanumeric() || before == '_'))
}

/// Whether an `[[exclude]]` entry takes out one of `files`, the files Git
/// tracks: one that takes out none excepts nothing.
pub fn takes_out<'a>(entry: &Exclusion, files: impl IntoIterator<Item = &'a RelativePath>) -> bool {
    files.into_iter().any(|file| entry.path.matches(file))
}

/// The `[[exclude]]` entries of the declaration that take out one of `files`,
/// each as an exception, in the order of the declaration.
#[must_use]
pub fn excluded(entries: &[Exclusion], files: &[&RelativePath]) -> Vec<Exception> {
    entries
        .iter()
        .filter(|entry| takes_out(entry, files.iter().copied()))
        .map(|entry| Exception {
            file: DECLARATION.to_owned(),
            line: None,
            what: format!("[[exclude]] {}", entry.path),
            reason: entry.reason.as_str().to_owned(),
        })
        .collect()
}

/// The list of the exceptions that take effect, as phase 0 reports it, in the
/// order of their files and lines: `none` when there is none.
#[must_use]
pub fn report(exceptions: &[Exception]) -> String {
    if exceptions.is_empty() {
        return "Exceptions\n\n  none".to_owned();
    }
    let mut sorted: Vec<&Exception> = exceptions.iter().collect();
    sorted.sort_by(|one, other| (&one.file, one.line).cmp(&(&other.file, other.line)));
    let mut lines = vec!["Exceptions".to_owned(), String::new()];
    for exception in sorted {
        lines.push(format!("  {}", shown(&exception.to_string())));
    }
    lines.join("\n")
}
