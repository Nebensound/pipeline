//! The shell check: every `.sh` and `.bash` file is formatted the way shfmt
//! writes it and passes `ShellCheck`. Running a script belongs nowhere here.
//!
//! The parts each run even when another failed, so that one run reports every
//! finding at once.
//!
//! Neither program takes configuration from the repository. shfmt is handed
//! its style as flags ([`SHFMT`]), and a flag of its style makes it read no
//! `.editorconfig`; the style is the indentation of the `.editorconfig` the
//! pipeline keeps for itself, two spaces, and shfmt's defaults beyond it.
//! `ShellCheck` runs with `--norc`, so it reads no `.shellcheckrc` in the
//! repository, above it or in a user's home folder, and no `SHELLCHECK_OPTS`
//! either: every variable of its own is taken out of its environment.
//!
//! Every finding of `ShellCheck` counts, whatever its level, `style` and `info`
//! included. Every file of the check is handed to one call, so `ShellCheck`
//! follows a `source` to a file the check covers and to no other: it is not
//! started with `--external-sources`, which a script cannot switch on, and it
//! names a `source` it does not follow as a finding of its own (`SC1091`).
//!
//! A script tells `ShellCheck` something about itself with a directive,
//! `# shellcheck <key>=<value>`: that a check does not hold at a place
//! (`disable=`), where a sourced file lies or that it is not to be followed
//! (`source=`, `source-path=`), which shell it is written for (`shell=`), or
//! that an optional check holds (`enable=`). Every directive, of whatever kind,
//! gives its reason after a second `#` on the same line, as every exception
//! does (see the exceptions in `docs/declaration.md`), and one without a reason
//! is a finding of the tool, at its line. The tool reads a directive wherever
//! `ShellCheck` can honour one, at every `#` of a line, and does not parse the
//! shell: a line of a here-document or of a string that reads like a directive
//! needs a reason as well.
//!
//! A file that is not UTF-8 is a finding at it and is handed to neither
//! program: shfmt refuses it, and `ShellCheck` would read it without a word.

use std::ffi::OsString;
use std::process::Output;

use serde::Deserialize;

use super::{Session, Tool, ended, without_variables};
use crate::exception;

/// The flags of shfmt: list every file that is not formatted, and write
/// nothing, with the one style of the pipeline. `--indent=2` indents with two
/// spaces, as the pipeline's `.editorconfig` has it for every file it does
/// not name otherwise; being a flag of the style, it also keeps shfmt from
/// reading the repository's `.editorconfig`.
pub const SHFMT: &[&str] = &["--list", "--indent=2"];

/// The flags of `ShellCheck`: no `.shellcheckrc`, every level, and the report
/// as JSON on its standard output.
pub const SHELLCHECK: &[&str] = &["--norc", "--severity=style", "--format=json1"];

/// The report of `ShellCheck` with `--format=json1`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Report {
    /// Every finding, in every file.
    pub comments: Vec<Comment>,
}

/// One finding of `ShellCheck`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Comment {
    /// The file, as it was handed to `ShellCheck`.
    pub file: String,
    /// The line, from 1.
    pub line: u64,
    /// The column, from 1.
    pub column: u64,
    /// `error`, `warning`, `info` or `style`.
    pub level: String,
    /// The number of the rule, without its `SC`.
    pub code: u64,
    /// What is wrong.
    pub message: String,
}

impl Comment {
    /// The message of its finding: the rule, its level and what is wrong.
    #[must_use]
    pub fn finding(&self) -> String {
        format!("SC{} ({}): {}", self.code, self.level, self.message)
    }
}

/// What `ShellCheck` reported, read from what it printed on its standard
/// output; nothing when that does not read as its report.
#[must_use]
pub fn report(text: &str) -> Option<Report> {
    serde_json::from_str(text).ok()
}

/// A directive of `ShellCheck` in a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Directive<'l> {
    /// Where its `#` stands in the line, in bytes from 0.
    pub offset: usize,
    /// The directive as written, from its `#` up to the next `#`, without the
    /// white space at its end.
    pub written: &'l str,
    /// Its reason: the text after the next `#`, without the white space
    /// around it, when that holds a letter or a digit.
    pub reason: Option<&'l str>,
}

/// The first directive of `ShellCheck` in a line, of any kind: `disable=`,
/// `enable=`, `source=`, `source-path=`, `shell=` and whatever a later
/// version adds alike. Nothing when the line holds none.
///
/// `ShellCheck` honours a directive in a comment that fills its line and in
/// one behind `then`, `do`, `{`, `(`, `$(` or `;`, so every `#` of the line is
/// read as the start of one, whatever stands before it: `shellcheck` after the
/// `#` and any white space, then white space. The tool does not parse the
/// shell, so a line of a here-document or of a string that reads like a
/// directive is taken for one as well; reading too much is the safe side.
/// Everything after the directive's `#` is its own, its reason included, so
/// the search ends at the first directive.
#[must_use]
pub fn directive(line: &str) -> Option<Directive<'_>> {
    line.match_indices('#').find_map(|(offset, _)| {
        let rest = line[offset + 1..].trim_start().strip_prefix("shellcheck")?;
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let after = line.len() - rest.len();
        let (end, reason) = match rest.find('#') {
            Some(at) => (after + at, Some(rest[at + 1..].trim())),
            None => (line.len(), None),
        };
        Some(Directive {
            offset,
            written: line[offset..end].trim_end(),
            reason: reason.filter(|reason| reason.chars().any(char::is_alphanumeric)),
        })
    })
}

/// The directives of `ShellCheck` in `text` that give no reason: the line,
/// from 1, and the column of the `#`, from 1, of each, with the directive as
/// written.
#[must_use]
pub fn reasonless(text: &str) -> Vec<(usize, usize, &str)> {
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| {
            directive(line)
                .filter(|directive| directive.reason.is_none())
                .map(|directive| (index + 1, directive.offset + 1, directive.written))
        })
        .collect()
}

/// The finding on a directive that gives no reason.
#[must_use]
pub fn without_reason(directive: &str) -> String {
    format!(
        "{}: '{directive} # <reason>'",
        exception::without_reason(
            &format!("'{directive}'"),
            "the script tells ShellCheck this here"
        )
    )
}

/// What a line shfmt printed says about one of `files`: that it is not
/// formatted, when the line is its name, or that shfmt cannot read it, at a
/// line and a column, when the line is its name followed by them and a
/// message.
#[must_use]
pub fn said<'l>(line: &'l str, files: &[&str]) -> Option<Said<'l>> {
    for file in files {
        if line == *file {
            return Some(Said::Unformatted(line));
        }
        let Some(rest) = line
            .strip_prefix(file)
            .and_then(|rest| rest.strip_prefix(':'))
        else {
            continue;
        };
        let mut parts = rest.splitn(3, ':');
        let (Some(number), Some(column), Some(message)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let digits =
            |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        if digits(number) && digits(column) {
            return Some(Said::Unreadable {
                file: &line[..file.len()],
                line: number,
                column,
                message: message.trim_start(),
            });
        }
    }
    None
}

/// What shfmt says about a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said<'l> {
    /// It is not formatted the way shfmt writes it.
    Unformatted(&'l str),
    /// shfmt cannot read it.
    Unreadable {
        /// The file.
        file: &'l str,
        /// The line, as shfmt wrote it.
        line: &'l str,
        /// The column, as shfmt wrote it.
        column: &'l str,
        /// What shfmt said.
        message: &'l str,
    },
}

/// Runs the check; whether it found nothing.
pub(super) fn run(session: &mut Session<'_, '_, '_>) -> bool {
    // A missing program is named and fails the check, and the part whose
    // program was found still runs, so that one run reports every finding.
    let shfmt = session.tool("shfmt", false);
    let shellcheck = session.tool("shellcheck", false);
    let (read, files) = read(session);
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    let formatted = shfmt.is_some_and(|shfmt| formatted(session, &shfmt, &refs));
    let linted = shellcheck.is_some_and(|shellcheck| linted(session, &shellcheck, &refs));
    read && formatted && linted
}

/// Reads every file of the check: whether each is UTF-8 and every directive
/// in it that disables a check gives its reason, and the files that are
/// handed to the programs, those that are UTF-8.
fn read(session: &mut Session<'_, '_, '_>) -> (bool, Vec<String>) {
    let mut passed = true;
    let mut files = Vec::new();
    for file in session.files.clone() {
        let Some(bytes) = session.contents(&file) else {
            passed = false;
            continue;
        };
        let text = match super::utf8(&bytes, "shell") {
            Ok(text) => text,
            Err(finding) => {
                session.finding(&file, &finding);
                passed = false;
                continue;
            }
        };
        for (line, column, directive) in reasonless(text) {
            session.log.error(
                Some(&file),
                Some((&line.to_string(), Some(&column.to_string()))),
                &without_reason(directive),
            );
            passed = false;
        }
        files.push(file);
    }
    (passed, files)
}

/// shfmt over the files, in as many calls as the command line needs: whether
/// every one is formatted the way it writes it.
fn formatted(session: &mut Session<'_, '_, '_>, shfmt: &Tool, files: &[&str]) -> bool {
    if files.is_empty() {
        return true;
    }
    let args: Vec<OsString> = SHFMT.iter().map(OsString::from).collect();
    let ran = session.over(shfmt, &args, files, "shfmt");
    let mut found = false;
    for line in ran.text.lines() {
        session.log.line(line);
        match said(line, files) {
            Some(Said::Unformatted(file)) => {
                session.log.error(
                    Some(file),
                    None,
                    "not formatted the way shfmt writes it; 'shfmt --write --indent=2' fixes it",
                );
                found = true;
            }
            Some(Said::Unreadable {
                file,
                line,
                column,
                message,
            }) => {
                session.log.error(
                    Some(file),
                    Some((line, Some(column))),
                    &format!("shfmt cannot read it: {message}"),
                );
                found = true;
            }
            None => {}
        }
    }
    if !ran.success && !found {
        session.log.error(
            None,
            None,
            "shfmt failed and named no file; its output stands in the log",
        );
    }
    ran.success && !found
}

/// `ShellCheck` over the files, all of them in one call as far as the command
/// line allows, so that it follows a `source` from one to another: whether it
/// found nothing.
fn linted(session: &mut Session<'_, '_, '_>, shellcheck: &Tool, files: &[&str]) -> bool {
    let mut passed = true;
    for chunk in super::chunks(files) {
        let mut command = session.command(&shellcheck.executable, &shellcheck.search_path);
        without_variables(&mut command, "SHELLCHECK_");
        command.args(SHELLCHECK).arg("--").args(&chunk);
        let Some(output) = session.output(command, "ShellCheck") else {
            passed = false;
            continue;
        };
        passed &= judged(session, &output);
    }
    passed
}

/// The findings of one call of `ShellCheck`, read off its report: whether it
/// found nothing and ended without an error.
fn judged(session: &mut Session<'_, '_, '_>, output: &Output) -> bool {
    let out = String::from_utf8_lossy(&output.stdout);
    session.log.lines(&out);
    session.log.lines(&String::from_utf8_lossy(&output.stderr));
    let Some(report) = report(&out) else {
        session.log.error(
            None,
            None,
            &format!(
                "ShellCheck gave no report; it ended {}, and its output stands in the log",
                ended(output.status)
            ),
        );
        return false;
    };
    for comment in &report.comments {
        let line = comment.line.to_string();
        let column = comment.column.to_string();
        session.log.error(
            Some(&comment.file),
            Some((&line, Some(&column))),
            &comment.finding(),
        );
    }
    // ShellCheck ends with 0 when it found nothing and with 1 when it found
    // something. Any other end, or one that does not fit its report, means
    // that it could not check every file.
    let clean = report.comments.is_empty();
    match output.status.code() {
        Some(0) if clean => true,
        Some(1) if !clean => false,
        _ => {
            session.log.error(
                None,
                None,
                &format!(
                    "ShellCheck ended {} with {} finding(s) in its report, so it did not check \
                     every file; its output stands in the log",
                    ended(output.status),
                    report.comments.len()
                ),
            );
            false
        }
    }
}
