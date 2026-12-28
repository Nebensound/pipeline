//! The test cases of the checks, the version writers and the builds, and
//! running one of them against a case.
//!
//! The cases of an entry of the register lie in a folder of their own, named
//! after its category and its name: `cases/check/<name>/`,
//! `cases/version/<name>/` and `cases/build/<name>/`. The folder holds
//! `pass/<case>/` and `fail/<case>/`. Each case is a small repository of its
//! own, with its own `.nebensound/repo.toml`. To run one, the xtask copies it
//! into a fresh Git repository.
//!
//! Every case runs through the tool itself ([`direct`]), on every system:
//! before the cases of a check or a build the programs the register names for
//! it are set up ([`set_up`]), and for each case phase 0 runs with
//! `nebensound-repo check` and `plan`, the way `Declare` does. Then a check
//! runs `nebensound-repo run` once for every unit the plan starts the check
//! for, the call a job of the checks makes for each check and unit. A version
//! writer runs `nebensound-repo write-versions` once, provided a unit of the
//! plan selects the writer. A build runs `nebensound-repo build` once for
//! every unit the plan starts the build for and gives a version of the run,
//! after the version writers the unit selects, and only when they passed, as
//! the job of a build entry does. Every call works out its versions itself
//! from the history of the case, as the jobs do; none is handed the plan. A
//! passing case passes when every call succeeds, and for a build when every
//! call also names as its output `path` one regular file ([`product`]): a
//! build hands on one file, whatever it built. A passing case of a version
//! writer passes only when the writer also left the files its
//! [`EXPECTED_FILES`] folder states, and changed no other ([`left`]). A
//! failing case passes when one fails and every line of its [`FINDING`] file
//! matches a line the tool printed. Either kind fails when a line the tool
//! printed starts a command its [`FORBIDDEN`] file names.
//!
//! The lines are read the way the runner of GitHub Actions reads them
//! ([`read`]): a line inside a stretch in which the tool stopped the
//! processing of workflow commands starts none, so an annotation a case
//! expects has to stand outside such a stretch, and a line a case forbids
//! counts only outside one.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

use crate::{Error, process, say};

/// Whose test cases they are: an entry of the register, by its name there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    /// A check the tool runs.
    Check(String),
    /// A version writer.
    Version(String),
    /// A build.
    Build(String),
    /// A publish target.
    Target(String),
}

impl Owner {
    /// The category of the register it is an entry of, which names the
    /// folder its cases lie under.
    #[must_use]
    pub fn category(&self) -> &'static str {
        match self {
            Self::Check(_) => "check",
            Self::Version(_) => "version",
            Self::Build(_) => "build",
            Self::Target(_) => "target",
        }
    }

    /// Its name in the register.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Check(name) | Self::Version(name) | Self::Build(name) | Self::Target(name) => {
                name
            }
        }
    }

    /// How the owner is named in a message: `check <name>`, `version writer
    /// <name>`, `build <name>` or `publish target <name>`.
    #[must_use]
    pub fn label(&self) -> String {
        let what = match self {
            Self::Version(_) => "version writer",
            Self::Target(_) => "publish target",
            other => other.category(),
        };
        format!("{what} {}", self.name())
    }

    /// The folder that holds its `pass/` and `fail/`, in the repository at
    /// `root`: `cases/<category>/<name>/`.
    #[must_use]
    pub fn cases(&self, root: &Path) -> PathBuf {
        root.join(CASES).join(self.category()).join(self.name())
    }
}

/// The call of the tool that writes the versions of a version writer.
pub(crate) fn writer_call(writer: &str) -> Result<&'static [&'static str], Error> {
    match writer {
        "cargo" | "asciidoc" => Ok(&["write-versions"]),
        other => Err(Error::new(format!(
            "the tool writes no versions for the version writer `{other}`, so its cases and a \
             build that selects it cannot run"
        ))),
    }
}

/// What a case is told when phase 0 fails on it.
const PHASE0_FAILS: &str = "phase 0 fails on the case, so what it is a case of never runs; a \
                            case has to pass phase 0";

/// The file in a failing case that names the findings its check, version
/// writer or build must report. It is not copied into the case's repository.
///
/// Each line that is not empty and is no comment (it starts with `#`, but not
/// with `##[`) must match a whole line the tool printed, where `*` stands for
/// any text.
pub const FINDING: &str = "expected-finding";

/// The file in a case, passing or failing, that names commands no line the
/// tool prints may start, such as a workflow command that text from the
/// case's repository would start. It is not copied into the case's
/// repository either.
///
/// Each line that is no comment is a pattern, as in [`FINDING`], that no
/// command the runner reads in a line outside a stopped stretch may match,
/// taken from where the command starts ([`command`]): `::warning::x*` for the
/// newer form, `##[warning]x*` for the older one.
pub const FORBIDDEN: &str = "forbidden-line";

/// The folder in a passing case of a version writer that states the files the
/// writer must leave in the case's repository: each file below it stands at
/// the path, and holds the bytes and the executable bit, the case expects
/// after the call, and each symbolic link below it states a link with that
/// target. Every other file and link of the case's repository must stay as
/// the case commits it ([`left`]). It is not part of the case's repository.
pub const EXPECTED_FILES: &str = "expected-files";

/// The files and folders at the top of a case that are not part of its
/// repository.
const NOT_THE_REPOSITORY: &[&str] = &[FINDING, FORBIDDEN, EXPECTED_FILES, crate::double::DOUBLE];

/// Where the test cases lie, from the repository root: one folder per
/// category of the register, and in it one per entry.
pub const CASES: &str = "cases";

/// Entries under `pass/` and `fail/` that are no case and are passed over:
/// files a desktop leaves behind and Git ignores, so that the gate never sees
/// them. Counting them would fail the layout locally where the gate passes.
pub const LEFT_BEHIND: &[&str] = &[".DS_Store"];

/// What a case expects of what it is a case of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expect {
    /// It succeeds.
    Pass,
    /// It fails, and the tool prints a line matching each of these patterns.
    Fail(Vec<String>),
}

/// One case.
#[derive(Clone, Debug)]
pub struct Case {
    /// The name of its directory.
    pub name: String,
    /// Its directory.
    pub dir: PathBuf,
    /// What it expects.
    pub expect: Expect,
    /// The patterns of the commands the tool must not start (see
    /// [`FORBIDDEN`]); empty when it names none.
    pub forbidden: Vec<String>,
    /// Its folder of the files it states (see [`EXPECTED_FILES`]); none when
    /// it states none.
    pub files: Option<PathBuf>,
}

impl Case {
    /// How the case is named in a message.
    #[must_use]
    pub fn label(&self) -> String {
        match self.expect {
            Expect::Pass => format!("passing case `{}`", self.name),
            Expect::Fail(_) => format!("failing case `{}`", self.name),
        }
    }
}

/// The cases in the folder `folder`, which holds `pass/` and `fail/` (see
/// [`Owner::cases`]): the passing ones first, each kind in the order of its
/// names. A folder that does not exist holds none. What [`LEFT_BEHIND`] names
/// is passed over.
///
/// # Errors
///
/// When an entry under `pass/` or `fail/` is no case: not a directory, a
/// failing case without its findings, a passing case with some, a case
/// whose [`FORBIDDEN`] file names no command, a failing case that states
/// files, or one whose [`EXPECTED_FILES`] is no folder that holds a file.
pub fn discover(folder: &Path) -> Result<Vec<Case>, Error> {
    let mut cases = Vec::new();
    for (kind, failing) in [("pass", false), ("fail", true)] {
        let dir = folder.join(kind);
        if !dir.exists() {
            continue;
        }
        let entries = fs::read_dir(&dir)
            .map_err(|error| Error::new(format!("cannot list {}: {error}", dir.display())))?;
        let mut paths: Vec<PathBuf> = entries
            .map_while(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                !path
                    .file_name()
                    .is_some_and(|name| LEFT_BEHIND.iter().any(|left| name == *left))
            })
            .collect();
        paths.sort();
        for path in paths {
            cases.push(case(path, failing)?);
        }
    }
    Ok(cases)
}

fn case(dir: PathBuf, failing: bool) -> Result<Case, Error> {
    let name = dir
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    if !dir.is_dir() {
        return Err(Error::new(format!(
            "{} is no case: a case is a directory",
            dir.display()
        )));
    }
    let finding = fs::read_to_string(dir.join(FINDING)).ok();
    let expect = match (failing, finding) {
        (false, None) => Expect::Pass,
        (false, Some(_)) => {
            return Err(Error::new(format!(
                "the passing case {} holds {FINDING}; only a failing case names a finding",
                dir.display()
            )));
        }
        (true, finding) => {
            let patterns = patterns(&finding.unwrap_or_default());
            if patterns.is_empty() {
                return Err(Error::new(format!(
                    "the failing case {} names no finding: its {FINDING} has to name at least \
                     one",
                    dir.display()
                )));
            }
            Expect::Fail(patterns)
        }
    };
    let forbidden = match fs::read_to_string(dir.join(FORBIDDEN)) {
        Ok(text) => {
            let forbidden = patterns(&text);
            if forbidden.is_empty() {
                return Err(Error::new(format!(
                    "the case {} holds {FORBIDDEN}, and it names no command",
                    dir.display()
                )));
            }
            forbidden
        }
        Err(_) => Vec::new(),
    };
    let stated = dir.join(EXPECTED_FILES);
    let files = if fs::symlink_metadata(&stated).is_ok() {
        if failing {
            return Err(Error::new(format!(
                "the failing case {} holds {EXPECTED_FILES}; only a passing case states the files \
                 it leaves",
                dir.display()
            )));
        }
        if tree(&stated, &[])?.is_empty() {
            return Err(Error::new(format!(
                "the case {} holds {EXPECTED_FILES}, and it states no file",
                dir.display()
            )));
        }
        Some(stated)
    } else {
        None
    };
    Ok(Case {
        name,
        dir,
        expect,
        forbidden,
        files,
    })
}

/// What a path below a case's repository is, as Git records it: a file with
/// its bytes and whether it is executable, or a symbolic link with the path it
/// points to, which is never followed.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Kept {
    /// A file.
    File {
        /// What it holds.
        bytes: Vec<u8>,
        /// Whether its owner may run it, the one bit of its mode Git keeps.
        executable: bool,
    },
    /// A symbolic link, by what it points to.
    Link(PathBuf),
}

impl Kept {
    /// How it is named in a message.
    fn describe(&self) -> String {
        match self {
            Self::File {
                executable: true, ..
            } => "an executable file".to_owned(),
            Self::File { .. } => "a file".to_owned(),
            Self::Link(target) => format!("a link to `{}`", target.display()),
        }
    }

    /// How `there` differs from `self`, which the case states: for two files
    /// of other bytes the first line that differs, else what each is.
    fn against(&self, there: &Self) -> String {
        match (self, there) {
            (Self::File { bytes: stated, .. }, Self::File { bytes: found, .. })
                if stated != found =>
            {
                difference(stated, found)
            }
            _ => format!(
                "it is {}, where the case states {}",
                there.describe(),
                self.describe()
            ),
        }
    }
}

/// What the path `path` is; none for a folder.
///
/// # Errors
///
/// When it cannot be read.
fn kept(path: &Path) -> Result<Option<Kept>, Error> {
    fs::symlink_metadata(path)
        .and_then(|metadata| {
            if metadata.file_type().is_symlink() {
                fs::read_link(path).map(|target| Some(Kept::Link(target)))
            } else if metadata.is_dir() {
                Ok(None)
            } else {
                fs::read(path).map(|bytes| {
                    Some(Kept::File {
                        bytes,
                        executable: executable(&metadata),
                    })
                })
            }
        })
        .map_err(|error| Error::new(format!("cannot read {}: {error}", path.display())))
}

/// Whether the owner of a file may run it, the bit Git keeps of its mode.
#[cfg(unix)]
fn executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    metadata.permissions().mode() & 0o100 != 0
}

/// Windows keeps no such bit.
#[cfg(not(unix))]
fn executable(_: &fs::Metadata) -> bool {
    false
}

/// Every file and symbolic link below the folder `root`, by its path from
/// there with `/` between the parts, with what it is ([`Kept`]). What `skip`
/// names at the top is passed over, and so is what [`LEFT_BEHIND`] names
/// anywhere. A link is not followed, also where it points to a folder.
///
/// # Errors
///
/// When a folder cannot be listed or an entry cannot be read.
fn tree(root: &Path, skip: &[&str]) -> Result<BTreeMap<String, Kept>, Error> {
    let mut files = BTreeMap::new();
    let mut folders = vec![(root.to_path_buf(), String::new())];
    while let Some((folder, prefix)) = folders.pop() {
        let entries = fs::read_dir(&folder)
            .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            .map_err(|error| Error::new(format!("cannot list {}: {error}", folder.display())))?;
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if (prefix.is_empty() && skip.contains(&name.as_str()))
                || LEFT_BEHIND.contains(&name.as_str())
            {
                continue;
            }
            let path = format!("{prefix}{name}");
            match kept(&entry.path())? {
                Some(kept) => {
                    files.insert(path, kept);
                }
                None => folders.push((entry.path(), format!("{path}/"))),
            }
        }
    }
    Ok(files)
}

/// Whether what a version writer left in the case's repository `workspace` is
/// what the case in the folder `case` states: every file and link its
/// [`EXPECTED_FILES`] folder `stated` holds, with those bytes, that mode or
/// that target, every other one the case commits as the case holds it, and
/// nothing else. Nothing when it is, else everything that differs, with how.
///
/// The folder `stated` is no part of the repository, so the repository
/// holding it is a difference like any other: the writer could have read it.
///
/// # Errors
///
/// When a file of the case or of the repository cannot be read.
pub fn left(case: &Path, stated: &Path, workspace: &Path) -> Result<Option<String>, Error> {
    let mut expected: BTreeMap<String, (Kept, bool)> = tree(case, NOT_THE_REPOSITORY)?
        .into_iter()
        .map(|(path, kept)| (path, (kept, false)))
        .collect();
    for (path, kept) in tree(stated, &[])? {
        expected.insert(path, (kept, true));
    }
    let mut found = tree(
        workspace,
        &[".git", FINDING, FORBIDDEN, crate::double::DOUBLE],
    )?;
    let mut problems = Vec::new();
    for (path, (kept, is_stated)) in &expected {
        let unstated = if *is_stated {
            ""
        } else {
            ", and the case states no change to it"
        };
        match found.remove(path) {
            None => problems.push(format!("`{path}` is gone{unstated}")),
            Some(there) if there == *kept => {}
            Some(there) => problems.push(format!(
                "`{path}` is not as the case states it{unstated}: {}",
                kept.against(&there)
            )),
        }
    }
    problems.extend(
        found
            .keys()
            .map(|path| format!("`{path}` was written, and the case states no such file")),
    );
    Ok((!problems.is_empty()).then(|| {
        format!(
            "what the writer leaves differs from what the case states in {EXPECTED_FILES}: {}",
            problems.join("; ")
        )
    }))
}

/// Where the bytes `there` first part from the bytes `stated`, by line: a line
/// ends after its line feed, and each is shown as Rust writes a string, so
/// that a carriage return or a missing line feed shows.
#[must_use]
pub fn difference(stated: &[u8], there: &[u8]) -> String {
    let stated = String::from_utf8_lossy(stated);
    let there = String::from_utf8_lossy(there);
    let mut stated = stated.split_inclusive('\n');
    let mut there = there.split_inclusive('\n');
    let mut number = 0;
    loop {
        number += 1;
        match (stated.next(), there.next()) {
            (Some(expected), Some(line)) if expected == line => {}
            (Some(expected), Some(line)) => {
                return format!("line {number} reads {line:?}, where the case states {expected:?}");
            }
            (Some(expected), None) => {
                return format!(
                    "it ends before line {number}, which the case states as {expected:?}"
                );
            }
            (None, Some(line)) => {
                return format!("line {number} reads {line:?}, past the end the case states");
            }
            (None, None) => {
                return "the two differ only in bytes that are no UTF-8".to_owned();
            }
        }
    }
}

/// The patterns of a [`FINDING`] or [`FORBIDDEN`] file: every line that is not
/// empty and is no comment, without white space at either end. A comment
/// starts with `#`, but not with `##[`, which starts the older form of a
/// workflow command.
fn patterns(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && (!line.starts_with('#') || line.starts_with("##[")))
        .map(str::to_owned)
        .collect()
}

/// How the runner of GitHub Actions takes a line of a step's log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    /// It stops or resumes the processing of workflow commands.
    Switch,
    /// It stands inside a stopped stretch and starts nothing.
    Stopped,
    /// It is read as it is: it may start a command.
    Live,
}

/// The workflow commands the runner of GitHub Actions knows in every step,
/// `stop-commands` among them. A name it does not know starts no command, and
/// the runner compares names without regard to case.
pub const COMMANDS: &[&str] = &[
    "add-mask",
    "add-matcher",
    "add-path",
    "debug",
    "echo",
    "endgroup",
    "error",
    "group",
    "notice",
    "remove-matcher",
    "save-state",
    "set-env",
    "set-output",
    "stop-commands",
    "warning",
];

/// A command the runner reads in a line: its name, its data, and the line
/// from where the command starts.
struct Parsed<'l> {
    name: &'l str,
    data: &'l str,
    text: &'l str,
}

/// The command the runner reads in a line when the names `known` accepts are
/// commands, the way it parses one. First the newer form: past white space
/// the line starts with `::`, another `::` follows, and the name runs to the
/// first space before it. Only when that reads no known name, the older form:
/// from the first `##[` in the line, a `]` follows, and the name runs to the
/// first space before it.
fn parse<'l>(line: &'l str, known: &dyn Fn(&str) -> bool) -> Option<Parsed<'l>> {
    let newer = line.trim_start();
    if let Some((info, data)) = newer
        .strip_prefix("::")
        .and_then(|rest| rest.split_once("::"))
    {
        let name = info.split(' ').next().unwrap_or_default();
        if known(name) {
            return Some(Parsed {
                name,
                data,
                text: newer,
            });
        }
    }
    let older = &line[line.find("##[")?..];
    let (info, data) = older[3..].split_once(']')?;
    let name = info.split(' ').next().unwrap_or_default();
    known(name).then_some(Parsed {
        name,
        data,
        text: older,
    })
}

/// Whether `name` is one of the [`COMMANDS`].
fn known(name: &str) -> bool {
    COMMANDS
        .iter()
        .any(|command| command.eq_ignore_ascii_case(name))
}

/// Every line of a log, with how the runner takes it.
///
/// A line that reads as the command `stop-commands` (see [`command`]) stops
/// the processing of workflow commands, with its data as the token. While it
/// is stopped, the token is a command name as well; a line that reads as that
/// command resumes the processing, and every other line starts nothing.
#[must_use]
pub fn read(log: &[String]) -> Vec<(Read, &str)> {
    let mut stopped: Option<String> = None;
    log.iter()
        .map(|line| {
            let read = if let Some(token) = &stopped {
                let is_token = |name: &str| name.eq_ignore_ascii_case(token);
                let names = |name: &str| known(name) || is_token(name);
                if parse(line, &names).is_some_and(|parsed| is_token(parsed.name)) {
                    stopped = None;
                    Read::Switch
                } else {
                    Read::Stopped
                }
            } else if let Some(parsed) = parse(line, &known)
                .filter(|parsed| parsed.name.eq_ignore_ascii_case("stop-commands"))
            {
                stopped = Some(parsed.data.to_owned());
                Read::Switch
            } else {
                Read::Live
            };
            (read, line.as_str())
        })
        .collect()
}

/// The command the runner reads in a line outside a stopped stretch, from
/// where it starts; [`None`] when the line starts none. In the newer form it
/// starts at the `::` the line starts with past white space, and in the older
/// form, which the runner reads only when the newer one names no known
/// command ([`COMMANDS`]), at the first `##[`. So a line read in the newer
/// form is read in no other: `::error file=a##[warning]b::m` is the command
/// `error`, and its `##[warning]` starts nothing.
#[must_use]
pub fn command(line: &str) -> Option<&str> {
    parse(line, &known).map(|parsed| parsed.text)
}

/// What a log holds besides the lines that stop and resume the processing of
/// workflow commands: every line as it was printed, in order.
#[must_use]
pub fn printed(log: &[String]) -> Vec<&str> {
    read(log)
        .into_iter()
        .filter(|(read, _)| *read != Read::Switch)
        .map(|(_, line)| line)
        .collect()
}

/// Whether a line matches a pattern of a [`FINDING`] file: the whole line,
/// with `*` standing for any text.
#[must_use]
pub fn matches(pattern: &str, line: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = line.strip_prefix(first) else {
        return false;
    };
    let others: Vec<&str> = parts.collect();
    let Some((last, middle)) = others.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        let Some(index) = rest.find(part) else {
            return false;
        };
        rest = &rest[index + part.len()..];
    }
    rest.ends_with(last)
}

/// Judges a run against what the case expects and the commands it forbids
/// (see [`FORBIDDEN`]): nothing when it went as expected, else what went
/// wrong.
///
/// The log is read as the runner reads it ([`read`]). A pattern of a
/// [`FINDING`] file that starts with `::` names an annotation, which has to
/// stand outside a stopped stretch to take effect; any other pattern may match
/// a line anywhere. A forbidden command counts only outside a stopped stretch.
#[must_use]
pub fn judge(
    expect: &Expect,
    forbidden: &[String],
    success: bool,
    log: &[String],
) -> Option<String> {
    let read = read(log);
    let started: Vec<String> = read
        .iter()
        .filter(|(read, _)| *read == Read::Live)
        .filter_map(|(_, line)| command(line))
        .filter_map(|command| {
            forbidden
                .iter()
                .find(|pattern| matches(pattern, command))
                .map(|pattern| format!("`{command}` (`{pattern}`)"))
        })
        .collect();
    if !started.is_empty() {
        return Some(format!(
            "it starts a command the case forbids: {}",
            started.join(", ")
        ));
    }
    match expect {
        Expect::Pass if success => None,
        Expect::Pass => Some("it fails on a case that is meant to pass".to_owned()),
        Expect::Fail(_) if success => Some(
            "it passes a case that is meant to fail, so it lets the mistake through".to_owned(),
        ),
        Expect::Fail(patterns) => {
            let missing: Vec<&str> = patterns
                .iter()
                .filter(|pattern| {
                    !read.iter().any(|(read, line)| {
                        let counts = match read {
                            Read::Live => true,
                            Read::Stopped => !pattern.starts_with("::"),
                            Read::Switch => false,
                        };
                        counts && matches(pattern, line)
                    })
                })
                .map(String::as_str)
                .collect();
            if missing.is_empty() {
                None
            } else {
                Some(format!(
                    "it fails, but without the finding the case names: no line matches {}",
                    missing
                        .iter()
                        .map(|pattern| format!("`{pattern}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            }
        }
    }
}

/// The paths of the units a plan of phase 0 starts `check` for.
///
/// # Errors
///
/// When the plan is no plan.
pub fn units(plan: &str, check: &str) -> Result<Vec<String>, Error> {
    let plan: serde_json::Value = serde_json::from_str(plan)
        .map_err(|error| Error::new(format!("the plan of phase 0 is no JSON: {error}")))?;
    let Some(units) = plan["units"].as_array() else {
        return Err(Error::new("the plan of phase 0 names no units".to_owned()));
    };
    Ok(units
        .iter()
        .filter(|unit| {
            unit["checks"]
                .as_array()
                .is_some_and(|checks| checks.iter().any(|name| name.as_str() == Some(check)))
        })
        .filter_map(|unit| unit["path"].as_str().map(str::to_owned))
        .collect())
}

/// The paths of the units of a plan of phase 0 that select the version
/// writer `writer`.
///
/// # Errors
///
/// When the plan is no plan.
pub fn writers(plan: &str, writer: &str) -> Result<Vec<String>, Error> {
    let plan: serde_json::Value = serde_json::from_str(plan)
        .map_err(|error| Error::new(format!("the plan of phase 0 is no JSON: {error}")))?;
    let Some(units) = plan["versions"].as_array() else {
        return Err(Error::new(
            "the plan of phase 0 names no versions".to_owned(),
        ));
    };
    Ok(units
        .iter()
        .filter(|unit| {
            unit["writers"]
                .as_array()
                .is_some_and(|writers| writers.iter().any(|name| name.as_str() == Some(writer)))
        })
        .filter_map(|unit| unit["path"].as_str().map(str::to_owned))
        .collect())
}

/// One unit a plan of phase 0 starts a build for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Built {
    /// Where it lives.
    pub path: String,
    /// The version writers it selects, which write its version before it
    /// builds.
    pub writers: Vec<String>,
}

/// The units a plan of phase 0 starts the build `build` for, each with the
/// version writers it selects, the way `Declare` names them: a unit whose
/// build is `build` and whose entry under `versions`, the one of the same
/// kind and name, gives it a version of this run. A unit the commit does not
/// touch has the version `null` there and builds nothing, also where a
/// version writer gives it its current version for a dependent.
///
/// # Errors
///
/// When the plan is no plan.
pub fn builds(plan: &str, build: &str) -> Result<Vec<Built>, Error> {
    let plan: serde_json::Value = serde_json::from_str(plan)
        .map_err(|error| Error::new(format!("the plan of phase 0 is no JSON: {error}")))?;
    let Some(units) = plan["units"].as_array() else {
        return Err(Error::new("the plan of phase 0 names no units".to_owned()));
    };
    let versions = plan["versions"].as_array().cloned().unwrap_or_default();
    Ok(units
        .iter()
        .filter(|unit| unit["build"].as_str() == Some(build))
        .filter_map(|unit| {
            let path = unit["path"].as_str()?.to_owned();
            let version = versions.iter().find(|version| {
                version["kind"] == unit["kind"] && version["name"] == unit["name"]
            })?;
            version["version"].as_str()?;
            let writers = version["writers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|writer| writer.as_str().map(str::to_owned))
                .collect();
            Some(Built { path, writers })
        })
        .collect())
}

/// Where the cases run.
#[derive(Clone, Copy, Debug)]
pub struct Direct<'a> {
    /// The tool of this commit.
    pub tool: &'a Path,
    /// The root of this repository, where the cases lie.
    pub root: &'a Path,
    /// The environment every call of the tool starts from (see
    /// [`process::environment`]).
    pub env: &'a [(OsString, OsString)],
    /// The git that makes the repository of a case.
    pub git: &'a OsString,
    /// Where each case gets a directory of its own.
    pub scratch: &'a Path,
    /// Whether [`set_up`] may install a runtime that is missing or too old,
    /// with `--with-runtimes`: in a run on GitHub Actions only ([`on_github`]),
    /// never on a developer's computer.
    pub with_runtimes: bool,
}

/// Whether the environment `env` is that of a run on GitHub Actions, which
/// sets `GITHUB_ACTIONS` to `true` for every step.
#[must_use]
pub fn on_github(env: &[(OsString, OsString)]) -> bool {
    env.iter()
        .any(|(name, value)| name == "GITHUB_ACTIONS" && value == "true")
}

/// Sets up the programs of the check or the build `owner` before its cases
/// run: `nebensound-repo setup --pinned <name>` on the repository at `root`,
/// what the call of a job of the checks or of the builds does first. It
/// installs the pinned version of every program the register names
/// for the check or build where it is missing; for a build that calls none,
/// such as `cargo-package`, it installs nothing. So the cases do not depend
/// on which ran before them.
///
/// A runtime one of those programs needs is the computer's when it is new
/// enough. On a developer's computer the call goes without `--with-runtimes`,
/// so no runtime is installed unless someone agrees. In a run on GitHub
/// Actions ([`Direct::with_runtimes`]) it goes with `--with-runtimes`, as the
/// call of a job does, so that a runtime the runner image lacks
/// or carries too old is installed in the version the register pins, and the
/// cases do not depend on the image. Nothing when it went well, else what went
/// wrong. What the tool prints is folded into a group.
pub fn set_up(
    bench: Direct<'_>,
    root: &Path,
    owner: &Owner,
    out: &mut dyn Write,
) -> Option<String> {
    // A version writer calls no program of the register: what it runs is the
    // tool alone. Nor does a publish target: the tool carries it out, and the
    // builds its cases take the artifacts of set up their programs in each
    // case ([`programs`]).
    let name = match owner {
        Owner::Check(name) | Owner::Build(name) => name.as_str(),
        Owner::Version(_) | Owner::Target(_) => return None,
    };
    let label = owner.label();
    say(out, &format!("::group::{label}, the programs it calls\n"));
    let done = programs(bench, root, name, out);
    say(out, "::endgroup::\n");
    match done {
        Ok(None) => None,
        Ok(Some(failed)) => Some(format!(
            "{failed}, so its cases run with the programs that are there"
        )),
        Err(error) => Some(format!("the programs it calls cannot be set up: {error}")),
    }
}

/// Sets up the programs of the check or the build `name`, as [`set_up`] does,
/// without a group of its own: nothing when it went well, else the call that
/// failed.
///
/// # Errors
///
/// When the tool cannot be started.
pub fn programs(
    bench: Direct<'_>,
    root: &Path,
    name: &str,
    out: &mut dyn Write,
) -> Result<Option<String>, Error> {
    let args: &[&str] = if bench.with_runtimes {
        &["setup", "--pinned", "--with-runtimes", name]
    } else {
        &["setup", "--pinned", name]
    };
    let (passed, _) = tool(bench, (root, bench.scratch), args, out)?;
    Ok((!passed).then(|| format!("`nebensound-repo {}` failed", args.join(" "))))
}

/// Runs the case of `owner` through the tool: nothing when it went as
/// expected, else what went wrong. Everything the run prints is folded into a
/// group.
///
/// Phase 0 runs as `Declare` runs it on GitHub, with the name, default branch
/// and visibility a case declares for, the visibility by the audience its
/// declaration names: `check`, and `plan` for the units.
/// Then the tool does what the call of a job does, as a workflow run calls
/// it, so that the findings are annotations: `run` checks every unit the plan
/// starts the check for; `write-versions` writes the versions; `build` builds
/// every unit the plan starts the build for, after the version writers it
/// selects. Each works out the versions itself from the history of the case.
/// What the tool prints is shown with `    | ` in front, as a step's output
/// is.
///
/// # Errors
///
/// When the case cannot be run at all.
pub fn direct(
    bench: Direct<'_>,
    owner: &Owner,
    case: &Case,
    out: &mut dyn Write,
) -> Result<Option<String>, Error> {
    say(
        out,
        &format!("::group::{}, {}\n", owner.label(), case.label()),
    );
    let verdict = through_the_tool(bench, owner, case, out);
    say(out, "::endgroup::\n");
    verdict
}

fn through_the_tool(
    bench: Direct<'_>,
    owner: &Owner,
    case: &Case,
    out: &mut dyn Write,
) -> Result<Option<String>, Error> {
    if let Some(problem) = statement(owner, case) {
        return Ok(Some(problem));
    }
    let (temp, workspace) = fresh(bench.scratch, bench.git, case)?;
    let runner = temp.path().join("runner");
    let visibility = format!("--visibility={}", visibility(&workspace));
    let phase0 = ["check", "--name=case", "--default-branch=main", &visibility];
    if !tool(bench, (&workspace, &runner), &phase0, out)?.0 {
        return Ok(Some(PHASE0_FAILS.to_owned()));
    }
    // The tool writes the plan as text, which in a workflow run stands in a
    // stopped stretch: the plan is what it printed, without the lines that
    // stop and resume the processing.
    let plan = printed(&tool(bench, (&workspace, &runner), &["plan"], out)?.1).join("\n");
    if let Owner::Target(target) = owner {
        let at = crate::target::At {
            bench,
            workspace: &workspace,
            runner: &runner,
        };
        return crate::target::run(&at, target, case, &plan, out);
    }
    let runs = match tool_runs(owner, &plan)? {
        Ok(runs) => runs,
        Err(never) => return Ok(Some(never)),
    };
    let mut success = true;
    let mut log = Vec::new();
    let mut outputs = Vec::new();
    for (index, (writers, call)) in runs.into_iter().enumerate() {
        // The writers first; the call only when every one of them passed, as
        // the job of a build entry builds only after its versions were
        // written.
        let mut written = true;
        for writer in &writers {
            let args = writer_call(writer)?;
            let (passed, lines) = tool(bench, (&workspace, &runner), args, out)?;
            written &= passed;
            log.extend(lines);
        }
        if !written {
            success = false;
            continue;
        }
        // Each call writes the outputs of its step into a file of its own,
        // as each step of a job does.
        let output = runner.join(format!("output-{index}"));
        let args: Vec<&str> = call.iter().map(String::as_str).collect();
        let variables = [("GITHUB_OUTPUT", output.as_os_str())];
        let (passed, lines) = tool_with(bench, (&workspace, &runner), &args, &variables, out)?;
        success &= passed;
        log.extend(lines);
        outputs.push((call.last().cloned().unwrap_or_default(), output));
    }
    let verdict = judge(&case.expect, &case.forbidden, success, &log);
    if verdict.is_some() || case.expect != Expect::Pass {
        return Ok(verdict);
    }
    if let Some(stated) = &case.files {
        return left(&case.dir, stated, &workspace);
    }
    if !matches!(owner, Owner::Build(_)) {
        return Ok(None);
    }
    Ok(outputs
        .iter()
        .find_map(|(unit, output)| product(unit, output)))
}

/// How GitHub would show the repository of the case in `workspace`, by the
/// audience its declaration names: `private` for `internal` and `customer`,
/// `public` for `public` and for a case whose declaration names none, so that
/// phase 0 holds the audience to what it says.
fn visibility(workspace: &Path) -> &'static str {
    let text =
        fs::read_to_string(workspace.join(".nebensound").join("repo.toml")).unwrap_or_default();
    let declaration = text.parse::<toml::Table>().unwrap_or_default();
    let audience = declaration
        .get("repo")
        .and_then(|repo| repo.get("audience"))
        .and_then(toml::Value::as_str);
    if matches!(audience, Some("internal" | "customer")) {
        "private"
    } else {
        "public"
    }
}

/// Why a case states what it is not to state, or does not state what it has
/// to; nothing when it holds. A passing case of a version writer states the
/// files the writer leaves ([`EXPECTED_FILES`]), and no other case states
/// files.
fn statement(owner: &Owner, case: &Case) -> Option<String> {
    let writes = matches!(owner, Owner::Version(_)) && case.expect == Expect::Pass;
    match (writes, &case.files) {
        (true, None) => Some(format!(
            "the passing case states no file the writer leaves, so a writer that writes nothing \
             or the wrong thing would pass it; a passing case of a version writer states them \
             in {EXPECTED_FILES}"
        )),
        (false, Some(_)) => Some(format!(
            "the case holds {EXPECTED_FILES}, and only a passing case of a version writer states \
             the files it leaves"
        )),
        _ => None,
    }
}

/// Why what the build of the unit `unit` names as its output `path`, in the
/// outputs of its step `output`, is not one regular file; nothing when it is.
/// A symbolic link is none either: the step that hands the product on would
/// upload what it names.
#[must_use]
pub fn product(unit: &str, output: &Path) -> Option<String> {
    let Some(path) = outputs(output).remove("path") else {
        return Some(format!(
            "the build of `{unit}` names no output `path`, so it hands on nothing; a build \
             hands on one file"
        ));
    };
    if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
        return None;
    }
    Some(format!(
        "the build of `{unit}` names {path} as its output `path`, which is not one regular \
         file; a build hands on one file"
    ))
}

/// The outputs a call wrote into the file `output`, the one `GITHUB_OUTPUT`
/// names, each `<name>=<value>` on a line of its own; none when it wrote none.
#[must_use]
pub fn outputs(output: &Path) -> BTreeMap<String, String> {
    fs::read_to_string(output)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

/// One run of the tool for a case: the version writers before it, then the
/// arguments of the call itself.
type ToolRun = (Vec<String>, Vec<String>);

/// The runs of the tool `owner` asks for on the plan of phase 0, each with the
/// version writers before it and the call itself, or why it never runs.
fn tool_runs(owner: &Owner, plan: &str) -> Result<Result<Vec<ToolRun>, String>, Error> {
    Ok(Ok(match owner {
        Owner::Check(check) => {
            let units = units(plan, check)?;
            if units.is_empty() {
                return Ok(Err(format!(
                    "no unit of the case starts the check `{check}`, so the check never runs"
                )));
            }
            units
                .into_iter()
                .map(|unit| {
                    let args = vec!["run".to_owned(), check.clone(), "--".to_owned(), unit];
                    (Vec::new(), args)
                })
                .collect()
        }
        Owner::Version(writer) => {
            if writers(plan, writer)?.is_empty() {
                return Ok(Err(format!(
                    "no unit of the case selects the version writer `{writer}`, so it never \
                     writes"
                )));
            }
            let args = writer_call(writer)?
                .iter()
                .map(|arg| (*arg).to_owned())
                .collect();
            vec![(Vec::new(), args)]
        }
        // A publish target runs through `crate::target`, never here.
        Owner::Build(build) | Owner::Target(build) => {
            let units = builds(plan, build)?;
            if units.is_empty() {
                return Ok(Err(format!(
                    "no unit of the case starts the build `{build}` with a version of the run, so \
                     the build never runs"
                )));
            }
            units
                .into_iter()
                .map(|built| {
                    let args = vec![
                        "build".to_owned(),
                        build.clone(),
                        "--".to_owned(),
                        built.path,
                    ];
                    (built.writers, args)
                })
                .collect()
        }
    }))
}

/// One call of the tool on the repository `workspace`, in the environment of
/// a workflow run whose temporary folder (`RUNNER_TEMP`) is `temp`, the
/// case's own, so that what a build leaves there for the step after it goes
/// with the case: whether it succeeded, and every line it printed.
pub(crate) fn tool(
    bench: Direct<'_>,
    (workspace, temp): (&Path, &Path),
    args: &[&str],
    out: &mut dyn Write,
) -> Result<(bool, Vec<String>), Error> {
    tool_with(bench, (workspace, temp), args, &[], out)
}

/// [`tool`] with these variables beside those of the run.
pub(crate) fn tool_with(
    bench: Direct<'_>,
    (workspace, temp): (&Path, &Path),
    args: &[&str],
    variables: &[(&str, &OsStr)],
    out: &mut dyn Write,
) -> Result<(bool, Vec<String>), Error> {
    say(out, &format!("  > nebensound-repo {}\n", args.join(" ")));
    let mut command = Command::new(bench.tool);
    command
        .arg("-C")
        .arg(workspace)
        .args(args)
        .env_clear()
        .envs(bench.env.iter().map(|(name, value)| (name, value)))
        .env("CI", "true")
        .env("GITHUB_ACTIONS", "true")
        .env("RUNNER_TEMP", temp)
        // The findings of a case are none of the run that runs it.
        .env("GITHUB_STEP_SUMMARY", "")
        .envs(variables.iter().copied())
        .current_dir(workspace);
    process::stream(command, out)
}

/// A directory of its own for a case, in `scratch`, and in it the case as a
/// fresh Git repository, with everything but its [`FINDING`], [`FORBIDDEN`]
/// and [`EXPECTED_FILES`] committed, and the directory the tool takes for
/// `RUNNER_TEMP`. The directory goes when what is returned is dropped.
fn fresh(scratch: &Path, git: &OsString, case: &Case) -> Result<(TempDir, PathBuf), Error> {
    let temp = tempfile::tempdir_in(scratch).map_err(|error| {
        Error::new(format!(
            "cannot make a directory for the case in {}: {error}",
            scratch.display()
        ))
    })?;
    let workspace = temp.path().join("workspace");
    prepare(git, &case.dir, &workspace, &temp.path().join("runner"))?;
    Ok((temp, workspace))
}

/// Copies a case into a fresh Git repository, with everything but its
/// [`FINDING`], [`FORBIDDEN`] and [`crate::double::DOUBLE`] committed, and
/// makes the directory the tool takes for `RUNNER_TEMP`. Its
/// [`EXPECTED_FILES`] is not even copied: the writer would find the files
/// stated there in the repository.
fn prepare(git: &OsString, case: &Path, workspace: &Path, runner: &Path) -> Result<(), Error> {
    let os = |text: &str| OsString::from(text);
    let git = |args: &[&str]| {
        let mut all = vec![os("-C"), workspace.into()];
        all.extend(args.iter().map(|arg| os(arg)));
        (git.clone(), all)
    };
    let steps = [
        (os("mkdir"), vec![os("-p"), workspace.into(), runner.into()]),
        (
            os("cp"),
            vec![os("-R"), case.join(".").into(), workspace.into()],
        ),
        (
            os("rm"),
            vec![os("-rf"), workspace.join(EXPECTED_FILES).into()],
        ),
        git(&["-c", "init.defaultBranch=main", "init", "--quiet"]),
        git(&[
            "add",
            "--all",
            "--",
            ".",
            &format!(":(exclude){FINDING}"),
            &format!(":(exclude){FORBIDDEN}"),
            &format!(":(exclude){}", crate::double::DOUBLE),
        ]),
        git(&[
            "-c",
            "user.name=xtask",
            "-c",
            "user.email=xtask@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "--no-verify",
            "--allow-empty",
            "--message",
            "The case",
        ]),
    ];
    steps
        .iter()
        .try_for_each(|(program, args)| crate::quietly(program, args))
}
