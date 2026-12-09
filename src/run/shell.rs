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
//! A place in a script that departs from a rule of `ShellCheck` says so with
//! `ShellCheck`'s own directive, `# shellcheck disable=<code>`, on the line
//! before it or at the top of the file, and the directive gives its reason
//! after a `#` on the same line, as every exception does (see the exceptions
//! in `docs/declaration.md`). A directive that
//! disables a check without a reason is a finding of the tool, at its line.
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

/// A directive of `ShellCheck` in a line that disables one of its checks: where
/// its `#` stands, and its reason, the text after the next `#` without the
/// white space around it, when that holds a letter or a digit. Nothing when
/// the line is no such directive.
///
/// The line is read as `ShellCheck` reads a directive: a comment that is all
/// of its line, `shellcheck` after its `#` and any white space, then white
/// space and the pairs of the directive, `disable=…` among them, up to the
/// next `#`.
#[must_use]
pub fn disabling(line: &str) -> Option<(usize, Option<&str>)> {
    let offset = line.len() - line.trim_start().len();
    let rest = line[offset..]
        .strip_prefix('#')?
        .trim_start()
        .strip_prefix("shellcheck")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let (pairs, reason) = match rest.split_once('#') {
        Some((pairs, reason)) => (pairs, Some(reason.trim())),
        None => (rest, None),
    };
    pairs
        .split_whitespace()
        .any(|pair| pair.starts_with("disable="))
        .then(|| {
            (
                offset,
                reason.filter(|reason| reason.chars().any(char::is_alphanumeric)),
            )
        })
}

/// The directives of `ShellCheck` in `text` that disable a check and give no
/// reason: the line, from 1, and the column of the `#`, from 1, of each,
/// with the directive as written.
#[must_use]
pub fn unexplained(text: &str) -> Vec<(usize, usize, &str)> {
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| match disabling(line) {
            Some((offset, None)) => Some((index + 1, offset + 1, line[offset..].trim_end())),
            _ => None,
        })
        .collect()
}

/// The finding on a directive that disables a check without a reason.
#[must_use]
pub fn without_reason(directive: &str) -> String {
    format!(
        "{}: '{directive} # <reason>'",
        exception::without_reason(
            &format!("'{directive}'"),
            "the check it disables does not hold here"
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
        for (line, column, directive) in unexplained(text) {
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
