//! What a step of a workflow run hands the tool, and what the tool hands
//! back: the variables of the run, the files a step writes its outputs and its
//! summary to, and the log of the run.
//!
//! The calls that only a workflow run makes (`declare`, `build`, `job`,
//! `unwritten`, `gather`, `xtask`) read the run from its variables, and so do
//! `run` and `write-versions` where they resolve versions from the history:
//! the pull request, and the search path and the home of the programs.
//! The workflow names in each step what it hands in, through the step's `env`,
//! never inside a script, so that text from the event is never read as shell:
//!
//! - `NEBENSOUND_EVENT` and `NEBENSOUND_REF`: the event that started the run
//!   and the ref it runs on, as the workflow hands them in for the whole run.
//!   From them the tool decides whether the run reads versions of its own
//!   ([`off_main`]).
//! - `NEBENSOUND_PULL_REQUEST`, `NEBENSOUND_TITLE` and `NEBENSOUND_BODY`: the
//!   pull request of the run, empty when there is none. `declare` reads it,
//!   and `run`, `build`, `write-versions` and `job` where they resolve the
//!   versions from the history, so that a pull request's versions carry
//!   `-pr.<number>` without a plan handed over.
//! - `NEBENSOUND_NAME`, `NEBENSOUND_DEFAULT_BRANCH` and
//!   `NEBENSOUND_VISIBILITY`: what the event says of the repository.
//!
//! The runner sets the rest for every step: `GITHUB_OUTPUT`,
//! `GITHUB_STEP_SUMMARY`, and for a call of the API
//! `GITHUB_REPOSITORY` and `GITHUB_API_URL`; `GITHUB_TOKEN` is handed to the
//! one step that asks the API.

use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{BufRead as _, BufReader, Write};

use crate::console::{Console, Found};
use std::process::Command;

use crate::report::plural;
use crate::run::{annotation, data, property};
use crate::versions::PullRequest;

/// How a call reads the variables of the process: by name, [`None`] for one
/// that is not set. Handed in, so that a test sets the run it needs without
/// changing the variables of the process every test shares.
pub type Variables<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Whether a variable is one a step of the workflow hands the tool: every one
/// whose name starts with `NEBENSOUND_`, such as `NEBENSOUND_PULL_REQUEST`.
/// They are the tool's input, and no program that runs code of the repository
/// inherits them: a test of the repository that starts the tool would read
/// them as its own, and its code has no use for the run's pull request.
#[must_use]
pub fn handed_in(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with("NEBENSOUND_")
}

/// A variable that is set and not empty.
#[must_use]
pub fn given(variables: Variables<'_>, name: &str) -> Option<String> {
    variables(name).filter(|value| !value.is_empty())
}

/// Whether the call runs in a step on GitHub Actions: `GITHUB_ACTIONS` is
/// `true`, as the runner sets it for every step. Only there does a step of
/// the workflow save a cache after the call.
#[must_use]
pub fn on_github(variables: Variables<'_>) -> bool {
    variables("GITHUB_ACTIONS").as_deref() == Some("true")
}

/// The ref every run but a pull request's must be on to read versions of its
/// own.
pub const MAIN: &str = "refs/heads/main";

/// The branch or tag of a run that resolves no version, [`None`] for a run
/// that does: a pull request's run, a run on `main` (after a push, on the
/// schedule or started by hand) and a call outside a workflow run, where
/// `NEBENSOUND_EVENT` is empty.
///
/// The tool knows no branch: it reads the first-parent line of HEAD as the
/// line of `main`. Outside a pull request only `main` gives versions, and a run
/// on any other ref, after a push to a pre-branch or started by hand on a
/// branch or a tag, would read that ref's own commits as commits of `main` and
/// give them full versions that `main` never gives. So such a run resolves
/// none, builds nothing and publishes nothing, whatever its event.
#[must_use]
pub fn off_main(variables: Variables<'_>) -> Option<String> {
    let event = given(variables, "NEBENSOUND_EVENT")?;
    if event == "pull_request" {
        return None;
    }
    let reference = variables("NEBENSOUND_REF").unwrap_or_default();
    if reference == MAIN {
        return None;
    }
    Some(
        reference
            .strip_prefix("refs/heads/")
            .unwrap_or(&reference)
            .to_owned(),
    )
}

/// The pull request of the run, as `NEBENSOUND_PULL_REQUEST`,
/// `NEBENSOUND_TITLE` and `NEBENSOUND_BODY` name it, [`None`] when the run
/// belongs to none: its number, and the message its squash merge would carry,
/// the title and, after an empty line, the description when it has one.
///
/// # Errors
///
/// Returns a sentence when the number is no whole number from 1.
pub fn pull_request(variables: Variables<'_>) -> Result<Option<PullRequest>, String> {
    let Some(number) = given(variables, "NEBENSOUND_PULL_REQUEST") else {
        return Ok(None);
    };
    let number = number
        .parse::<u64>()
        .ok()
        .filter(|number| *number > 0)
        .ok_or_else(|| {
            format!("NEBENSOUND_PULL_REQUEST is {number:?}, and the number of a pull request is a whole number from 1")
        })?;
    let mut message = variables("NEBENSOUND_TITLE").unwrap_or_default();
    if let Some(body) = given(variables, "NEBENSOUND_BODY") {
        message.push_str("\n\n");
        message.push_str(&body);
    }
    Ok(Some(PullRequest { number, message }))
}

/// Appends outputs of the step, `name=value` each, to the file
/// `GITHUB_OUTPUT` names. Outside a workflow run nobody reads them, and
/// nothing is written.
///
/// # Errors
///
/// Returns a sentence when a value holds a line break, which would end it
/// early, or the file cannot be written.
pub fn output(variables: Variables<'_>, pairs: &[(&str, &str)]) -> Result<(), String> {
    let Some(file) = given(variables, "GITHUB_OUTPUT") else {
        return Ok(());
    };
    let mut text = String::new();
    for (name, value) in pairs {
        if value.contains(['\n', '\r']) {
            return Err(format!(
                "the output {name} of the step holds a line break, so it cannot be handed on"
            ));
        }
        let _ = writeln!(text, "{name}={value}");
    }
    append(&file, &text)
        .map_err(|error| format!("the outputs of the step cannot be written to {file}: {error}"))
}

/// Appends text to the summary of the run, the file `GITHUB_STEP_SUMMARY`
/// names. Outside a workflow run there is none, and nothing is written.
///
/// # Errors
///
/// Returns a sentence when the file cannot be written.
pub fn summary(variables: Variables<'_>, text: &str) -> Result<(), String> {
    let Some(file) = given(variables, "GITHUB_STEP_SUMMARY") else {
        return Ok(());
    };
    append(&file, text)
        .map_err(|error| format!("the summary of the run cannot be written to {file}: {error}"))
}

/// How many bytes the list of the findings takes in the summary at most.
/// GitHub takes 1 MiB from a step and shows nothing of a summary that is
/// longer; the other half is left to what else the call writes there.
pub const LISTED: usize = 512 * 1024;

/// The findings of a call as a list in Markdown, for the summary of the run:
/// how many there are, and each with its message, which names its place, the
/// errors first. Empty without a finding.
///
/// GitHub shows ten error annotations of a step at most, so this is where a
/// reader sees every finding without opening the log. A finding that would
/// take the list over [`LISTED`] is left out, and the last line says how many
/// are.
///
/// The list is a block of code, so Markdown reads nothing in a message, which
/// may hold the name of a file or what a server answered, and every message
/// stands as it is. An escaped one would not do: the runner masks a secret in
/// the summary where it finds it letter for letter, and a backslash in front of
/// its punctuation would hide it from the runner and not from the reader. Only
/// a control character is written out.
#[must_use]
pub fn findings(found: &[Found]) -> String {
    if found.is_empty() {
        return String::new();
    }
    let (errors, warnings): (Vec<&Found>, Vec<&Found>) =
        found.iter().partition(|finding| finding.error);
    let counts = format!(
        "{}, {}",
        plural(errors.len(), "error", "errors"),
        plural(warnings.len(), "warning", "warnings")
    );
    let mut list = String::new();
    let mut left_out = 0;
    for finding in errors.into_iter().chain(warnings) {
        let level = if finding.error { "error" } else { "warning" };
        let message: Vec<String> = finding.message.lines().map(literal).collect();
        // The lines after the first are indented, so that none passes for a
        // finding of its own.
        let entry = format!("{level}: {}\n", message.join("\n  "));
        if list.len() + entry.len() > LISTED {
            left_out += 1;
        } else {
            list.push_str(&entry);
        }
    }
    // One longer than the longest run in the list, so nothing in it ends the
    // block.
    let longest = list.split(|character| character != '`').map(str::len).max();
    let fence = "`".repeat(longest.map_or(3, |longest| (longest + 1).max(3)));
    let mut text = format!("\n### Findings\n\n{counts}\n\n{fence}text\n{list}{fence}\n");
    if left_out > 0 {
        let _ = writeln!(
            text,
            "\n{} left out here, since the summary of a step is limited. The log names every one.",
            plural(left_out, "finding is", "findings are")
        );
    }
    text
}

/// A line as it stands, only its control characters written out.
fn literal(line: &str) -> String {
    line.chars().fold(String::new(), |mut out, character| {
        if character.is_control() {
            out.extend(character.escape_debug());
        } else {
            out.push(character);
        }
        out
    })
}

/// Lists the findings of a call in the summary of the run ([`findings`]):
/// whether it could be written. When not, a finding says so, unless the call
/// has said it already.
pub fn list_findings(variables: Variables<'_>, log: &mut Log<'_>) -> bool {
    let text = findings(log.findings());
    if text.is_empty() {
        return true;
    }
    let Err(message) = summary(variables, &text) else {
        return true;
    };
    if log.findings().iter().all(|found| found.message != message) {
        log.error(&message);
    }
    false
}

fn append(file: &str, text: &str) -> std::io::Result<()> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .and_then(|mut file| file.write_all(text.as_bytes()))
}

/// A notice of the run with a title, escaped the way the runner reads it, as
/// [`annotation`] writes a finding.
#[must_use]
pub fn notice(title: &str, message: &str) -> String {
    format!("::notice title={}::{}", property(title), data(message))
}

/// Where a call writes: the console ([`Console`]), with what the calls of a
/// workflow run write through it. Text, such as what a program prints, goes
/// out through [`Console::line`] inside a stopped stretch; a finding, a
/// notice and a group are commands of the tool's own.
pub type Log<'o> = Console<'o>;

impl Console<'_> {
    /// Writes every line of a text.
    pub fn lines(&mut self, text: &str) {
        for line in text.lines() {
            self.line(line);
        }
    }

    /// Writes a finding that names no file.
    pub fn error(&mut self, message: &str) {
        self.annotate(&annotation(None, None, message));
    }

    /// Writes a finding on a file.
    pub fn error_on(&mut self, file: &str, message: &str) {
        self.annotate(&annotation(Some(file), None, message));
    }

    /// Runs a step of a call: its name, which the tool gives, opens a group
    /// of the log, which closes after it, and a step that fails says so below
    /// the group.
    pub fn step<T>(&mut self, name: &str, body: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        self.command(&format!("::group::{name}"));
        let done = body(self);
        self.command("::endgroup::");
        if done.is_none() {
            self.line(&format!("{name}: failed"));
        }
        done
    }

    /// Runs a command to its end and writes what it prints on both outputs
    /// into the log, line by line as it comes, after a line that shows the
    /// call: whether it succeeded. A program that cannot be started is written
    /// as a finding and counts as failed.
    ///
    /// Its lines are text: the stretch that opens before the first of them
    /// stays open while the program runs, and closes only when the tool
    /// writes its next command, whether the program passed or failed.
    pub fn stream(&mut self, command: Command, what: &str) -> bool {
        self.follow(command, what, &mut |_| {})
    }

    /// Runs a command as [`Console::stream`] does and hands every line it
    /// prints to `keep` as well, for a call that reads findings off them.
    pub fn follow(&mut self, mut command: Command, what: &str, keep: &mut dyn FnMut(&str)) -> bool {
        let shown: Vec<String> = std::iter::once(what.to_owned())
            .chain(
                command
                    .get_args()
                    .map(|arg| arg.to_string_lossy().into_owned()),
            )
            .collect();
        self.line(&format!("> {}", shown.join(" ")));
        let started = std::io::pipe().and_then(|(reader, writer)| {
            writer.try_clone().and_then(|copy| {
                command.stdout(copy).stderr(writer);
                command.spawn().map(|child| (reader, child))
            })
        });
        // The command holds the writing ends until it is dropped, and the
        // reading below ends only when every writing end is closed.
        drop(command);
        match started {
            Ok((reader, mut child)) => {
                for line in BufReader::new(reader).split(b'\n').map_while(Result::ok) {
                    let line = String::from_utf8_lossy(&line);
                    let line = line.trim_end_matches('\r');
                    keep(line);
                    self.line(line);
                }
                child.wait().is_ok_and(|status| status.success())
            }
            Err(error) => {
                self.error(&format!("{what} cannot be started: {error}"));
                false
            }
        }
    }

    /// Runs a command to its end and returns what it printed on standard
    /// output when it succeeded; what it printed on standard error goes into
    /// the log. A program that cannot be started, or that fails, is written
    /// into the log, and nothing is returned.
    pub fn capture(&mut self, mut command: Command, what: &str) -> Option<Vec<u8>> {
        match command.output() {
            Ok(output) => {
                self.lines(&String::from_utf8_lossy(&output.stderr));
                if output.status.success() {
                    Some(output.stdout)
                } else {
                    self.line(&format!("{what} failed ({}).", output.status));
                    None
                }
            }
            Err(error) => {
                self.error(&format!("{what} cannot be started: {error}"));
                None
            }
        }
    }
}
