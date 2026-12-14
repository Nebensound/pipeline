//! The formatting step of the C and C++ check: every file of the list is
//! formatted the way clang-format writes it, with the configuration the tool
//! read from `.clang-format` at the root ([`crate::linter_config::clang_format`]),
//! and every stretch a file switches clang-format off for carries an
//! allowance with its reason.
//!
//! clang-format gets each file on its standard input, with its path from the
//! root as the name it assumes, and the configuration the tool wrote by its
//! place, and it starts in the check's own folder outside the repository, so
//! that it looks for no configuration and reads no list of files it leaves out
//! (`.clang-format-ignore`), which it would look for from the name it assumes
//! upwards. What it writes is held against the file: a file that differs is
//! a finding at the first place it differs, its line and its column counted in
//! characters.
//!
//! A stretch switched off is one clang-format leaves as written: it starts at
//! a comment `// clang-format off`, which may go on after a `:`, or
//! `/* clang-format off */`, and ends at the matching `on`. It is an exception
//! at a place in a file, and so takes the form of every such exception: the
//! allowance `nebensound:allow(format)` and its reason in a comment, on the
//! line of the comment that switches clang-format off or on the line directly
//! above it ([`switched_off`]):
//!
//! ```c
//! // nebensound:allow(format) the table is aligned by its columns
//! // clang-format off
//! ```
//!
//! A switch without an allowance, an allowance without a reason and an
//! allowance with no switch on its line or the line below are findings. The
//! tool reads the comments line by line and does not parse the language, so a
//! string or a block comment that reads like a switch needs an allowance as
//! well.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::path::Path;

use super::super::{Finding, Session};
use super::{Paths, Programs};
use crate::exception::{self, Exception};
use crate::linter_config::Problem;
use crate::linter_config::clang_format::{self, Handed};
use crate::path::RelativePath;
use crate::repository::{NotRead, plain_file};

/// The rule a stretch clang-format leaves as written departs from, as its
/// allowance names it.
pub const RULE: &str = "format";

/// The name of the file the tool writes clang-format's configuration into,
/// in the check's folder.
const STYLE: &str = "clang-format.yaml";

/// The comment that switches clang-format off for the lines after it, as a
/// comment to the end of the line; it may go on after a `:`.
const OFF_LINE: &str = "// clang-format off";

/// The same as a block comment, which clang-format takes only whole.
const OFF_BLOCK: &str = "/* clang-format off */";

/// A stretch an allowance lets stay as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allowed {
    /// The line of the allowance, from 1.
    pub line: usize,
    /// Its reason.
    pub reason: String,
}

/// What the check makes of the switches in a file: what is wrong, and the
/// stretches an allowance lets stay.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Switches {
    /// The findings, each at its line and column.
    pub findings: Vec<Finding>,
    /// The allowances that take effect.
    pub allowed: Vec<Allowed>,
}

/// Where a line switches clang-format off: the column of the comment, from 1,
/// counted in characters.
#[must_use]
pub fn switch(line: &str) -> Option<usize> {
    let block = line.find(OFF_BLOCK);
    let comment = line.match_indices("//").map(|(at, _)| at).find(|at| {
        let rest = &line[*at..];
        rest == OFF_LINE || rest.starts_with(&format!("{OFF_LINE}:"))
    });
    let at = match (block, comment) {
        (Some(block), Some(comment)) => block.min(comment),
        (found, None) | (None, found) => found?,
    };
    Some(line[..at].chars().count() + 1)
}

/// The switches of a file and their allowances (see the module).
#[must_use]
pub fn switched_off(text: &str) -> Switches {
    let directive = exception::directive(RULE);
    let lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut switches = Switches::default();
    // The allowances that let a switch stay or name what they lack.
    let mut used = BTreeSet::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(column) = switch(line) else {
            continue;
        };
        let near = [Some(index), index.checked_sub(1)];
        let allowance = near.into_iter().flatten().find_map(|at| {
            exception::allowances(lines[at], &directive)
                .first()
                .map(|(_, reason)| (at, *reason))
        });
        match allowance {
            Some((at, Some(reason))) => {
                used.insert(at);
                switches.allowed.push(Allowed {
                    line: at + 1,
                    reason: exception::listed_reason(reason).to_owned(),
                });
            }
            Some((at, None)) => {
                used.insert(at);
            }
            None => switches.findings.push(Finding {
                position: Some((index + 1, column)),
                message: format!(
                    "clang-format is switched off here without an allowance: write \
                     `{directive}` and the reason in a comment on this line or the line above, \
                     or let clang-format format the stretch"
                ),
            }),
        }
    }
    for (index, line) in lines.iter().enumerate() {
        for (offset, reason) in exception::allowances(line, &directive) {
            let column = line[..offset].chars().count() + 1;
            if !used.contains(&index) {
                switches.findings.push(Finding {
                    position: Some((index + 1, column)),
                    message: format!(
                        "{directive} lets nothing stay: no comment on its line or the line below \
                         switches clang-format off. Remove it, or move it onto the line of such \
                         a comment or the line directly above it"
                    ),
                });
            } else if reason.is_none() {
                switches.findings.push(Finding {
                    position: Some((index + 1, column)),
                    message: exception::without_reason(
                        &directive,
                        "clang-format may leave the stretch as written",
                    ),
                });
            }
        }
    }
    switches.findings.sort_by_key(|finding| finding.position);
    switches
}

/// Where `written` first differs from `formatted`: the line and the column,
/// from 1, counted in characters; [`None`] where they are the same.
#[must_use]
pub fn first_difference(written: &str, formatted: &str) -> Option<(usize, usize)> {
    let at = written
        .char_indices()
        .zip(formatted.chars())
        .find(|((_, one), other)| one != other)
        .map(|((at, _), _)| at)
        .or_else(|| {
            (written.chars().count() != formatted.chars().count()).then(|| {
                written
                    .char_indices()
                    .nth(formatted.chars().count())
                    .map_or(written.len(), |(at, _)| at)
            })
        })?;
    let before = &written[..at];
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count()
        + 1;
    Some((line, column))
}

/// The stretches an allowance lets stay as written in every file the check
/// covers, each as an exception, for the list of phase 0. A file that cannot
/// be read, or is not UTF-8, is passed over: the check says why when it runs.
#[must_use]
pub fn excepted<'a>(
    files: impl IntoIterator<Item = (&'a RelativePath, &'a crate::annotate::Coverage)>,
    read: &crate::marker::ReadBytes<'_>,
) -> Vec<Exception> {
    let directive = exception::directive(RULE);
    files
        .into_iter()
        .filter(|(_, coverage)| {
            matches!(coverage, crate::annotate::Coverage::Covered(check)
                if check.as_str() == super::super::Check::Cpp.name())
        })
        .filter_map(|(path, _)| {
            let bytes = read(path).ok()?;
            String::from_utf8(bytes).ok().map(|text| (path, text))
        })
        .flat_map(|(path, text)| {
            switched_off(&text)
                .allowed
                .into_iter()
                .map(|allowed| Exception {
                    file: path.to_string(),
                    line: Some(allowed.line),
                    what: format!("{directive} for a stretch clang-format leaves as written"),
                    reason: allowed.reason,
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// clang-format's configuration as the tool reads it from the repository:
/// what it hands clang-format, and every problem with it.
pub(super) fn configuration(session: &Session<'_, '_, '_>) -> (Handed, Vec<Problem>) {
    let packages = &session.context.packages;
    let tracked: Vec<&RelativePath> = packages.tracked.iter().collect();
    let kept: BTreeSet<&RelativePath> = packages.kept.iter().collect();
    let read = packages.repository.reader();
    clang_format::read_in(
        session.context.register,
        &tracked,
        &|file| kept.contains(file),
        &read,
    )
}

/// The entry of the check's folder that holds the configuration the tool
/// wrote, where it wrote one.
#[must_use]
pub fn entries(handed: &Handed) -> Vec<(String, Option<Vec<u8>>)> {
    handed
        .style
        .iter()
        .map(|style| (STYLE.to_owned(), Some(style.clone().into_bytes())))
        .collect()
}

/// The step: whether the configuration reads, every file is formatted and
/// every switch allowed.
pub(super) fn check(
    session: &mut Session<'_, '_, '_>,
    paths: &Paths,
    programs: &Programs,
    (handed, problems): &(Handed, Vec<Problem>),
) -> bool {
    let mut passed = problems.is_empty();
    for problem in problems {
        session
            .log
            .error(Some(&problem.file.to_string()), None, &problem.message);
    }
    let style: OsString = if handed.style.is_some() {
        session
            .log
            .line("clang-format formats with the configuration the tool read from .clang-format.");
        super::prefixed("--style=file:", &paths.temp.join(STYLE))
    } else {
        session
            .log
            .line("clang-format formats with its own default, the LLVM style.");
        OsString::from("--style=LLVM")
    };
    let files = session.files.clone();
    for file in &files {
        passed &= formatted(session, paths, programs, &style, file);
    }
    passed
}

/// What a file of the repository holds, and the file opened for clang-format
/// to read on its standard input, once [`plain_file`] has let it through.
fn opened(root: &Path, file: &str) -> Result<(Vec<u8>, File), NotRead> {
    plain_file(root, file).and_then(|path| {
        fs::read(&path)
            .and_then(|bytes| File::open(&path).map(|input| (bytes, input)))
            .map_err(NotRead::Io)
    })
}

/// One file: whether clang-format writes it as it is, and whether every
/// switch in it is allowed.
fn formatted(
    session: &mut Session<'_, '_, '_>,
    paths: &Paths,
    programs: &Programs,
    style: &OsString,
    file: &str,
) -> bool {
    let (bytes, input) = match opened(&paths.root, file) {
        Ok(opened) => opened,
        Err(error) => {
            session
                .log
                .error(Some(file), None, &format!("cannot be read: {error}"));
            return false;
        }
    };
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            session.log.error(
                Some(file),
                None,
                &format!("clang-format reads C and C++ as UTF-8, and this is not: {error}"),
            );
            return false;
        }
    };
    let switches = switched_off(&text);
    let mut passed = switches.findings.is_empty();
    for finding in &switches.findings {
        session.finding(file, finding);
    }
    let tool = &programs.clang_format;
    // In the check's own folder, so that clang-format finds no file of its own
    // below the name it assumes: it looks for a `.clang-format-ignore` from
    // there upwards, and leaves every file such a list names as written.
    let mut command = super::command(&tool.executable, &paths.temp, &tool.search_path);
    command
        .arg(style)
        .arg(format!("--assume-filename={file}"))
        .stdin(input);
    let Some(output) = session.output(command, "clang-format") else {
        return false;
    };
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    session.log.lines(&said);
    if !output.status.success() {
        session.log.error(
            Some(file),
            None,
            &format!(
                "clang-format cannot format it ({}); its message stands in the log",
                super::super::ended(output.status)
            ),
        );
        return false;
    }
    let written = String::from_utf8_lossy(&output.stdout);
    if let Some((line, column)) = first_difference(&text, &written) {
        session.finding(
            file,
            &Finding {
                position: Some((line, column)),
                message: "not formatted the way clang-format writes it: it first differs here"
                    .to_owned(),
            },
        );
        passed = false;
    }
    passed
}
