//! `nebensound-repo run`: one check over the files it covers in one unit, the
//! way its building block runs it.
//!
//! The Rust, the Python and the C and C++ check are the ones that run code of
//! the repository: the Rust check builds and tests a Cargo workspace with the
//! Rust toolchain, which rustup provides ([`rust`](mod@rust)), the Python
//! check installs and tests a uv project with the interpreter uv provides
//! ([`python`](mod@python)), and the C and C++ check builds and tests a
//! `CMake` project with Clang from the computer ([`cpp`]). Each goes its own
//! way. What follows holds for the others.
//!
//! The files are those `files` names for the check and the unit. A reading
//! check reads a file of the repository only through
//! [`crate::repository::plain_file`], which refuses a symbolic link: a file of
//! the list it refuses is left out with a line in the log (`plain_files`),
//! and a file the check reads by name fails the check (`Session::named`).
//! What a program writes into the tool's own folder is read back through
//! `written`. The programs
//! are those the register names for the check, found the way
//! [`locate`](crate::setup::find::locate) finds them: the pinned copy in the
//! tool's folder first, the one on the computer otherwise. Two of them are
//! called through their internals, so that the repository's rules are laid
//! over the pipeline's default: markdownlint, a library with no command, and
//! Stylelint. Asciidoctor is called through its library too, which has no
//! command either ([`asciidoc`]). Of those three only the pinned copy is
//! taken, since only its internals are known. A program that is not there
//! fails the check and names `setup`, which installs it; `run` installs nothing. What the tool can judge
//! itself starts no program: whether a JSON or a YAML file parses, whether a
//! Dependabot configuration matches its schema, whether a file that names its
//! schema matches that one ([`schemas`]), whether an HTML page carries what
//! a page must carry, whether the example of an environment file holds to
//! the core of its format ([`dotenv`]), and everything about a flow file of
//! Node-RED ([`node_red`]).
//!
//! Every program is called with the flags that set its own ignore mechanisms
//! aside: what is not to be checked is not in the list. Each part of a check
//! runs even when one before it failed, so that one run reports every
//! finding.
//!
//! A finding names its file, and the line and column where the program gives
//! them. In a workflow run it is an annotation of the run; elsewhere it is a
//! line that starts with `file:line:col:`. A finding that fails nothing, such
//! as a Hadolint finding below the failure threshold, is a warning. What the
//! programs print stands in the output as well, as text: in a workflow run it
//! goes out while the runner processes no workflow command ([`Console`]), so
//! neither a file's name nor what a program says about it starts one. Only
//! the tool writes commands. A program's own annotations are never passed
//! through: where a program reports in a form of its own, the tool reads the
//! findings off it, and the scripts the tool runs hand theirs over as data.
//! What a program printed stands before the findings the tool reads off it,
//! so that each program's output is one stretch of the log.
//!
//! The gate decides: what counts is the result of the run on GitHub Actions.
//! A run anywhere else comes as close to it as is sensible, and is never the
//! same in every case, so every call of the command `run` outside a workflow
//! run opens with a line that says so ([`OUTSIDE`]), also one that ends in a
//! refusal or an error before a check starts. In a workflow run that line is
//! not written.

pub mod asciidoc;
pub mod cpp;
pub mod css;
pub mod dockerfile;
pub mod dotenv;
pub mod html;
pub mod json;
mod links;
pub mod markdown;
pub mod node_red;
pub mod platformio;
pub mod python;
pub mod rust;
pub mod schemas;
pub mod shell;
pub mod toml;
pub mod typst;
mod written;
pub mod yaml;

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};

use crate::Register;
use crate::console::Console;
pub use crate::console::plain;
pub(crate) use crate::console::property;
use crate::linter_config::prettier;
use crate::names::ProgramName;
use crate::packages::Excluded;
use crate::path::RelativePath;
use crate::programs::Installer;
use crate::report::shown;
pub use crate::repository::left_out;
use crate::repository::{Repository, open_plain, plain_file, read_plain};
use crate::setup::Environment;
use crate::setup::find;
use crate::setup::install::search_path_with;
use crate::writer::Order;

/// How many bytes of file names one call of a program is handed at most. A
/// command line has a limit, the smallest on Windows; a longer list is handed
/// over in several calls, as `xargs` would.
pub const ARGUMENTS: usize = 30_000;

/// The first line of every call of the command `run` outside a workflow run,
/// written where the call is dispatched, before anything can refuse it. It
/// is neither a
/// finding nor a workflow command, so nothing that reads findings off the
/// output takes it for one.
pub const OUTSIDE: &str = "Not running in GitHub Actions, so the result can differ from the \
                           gate's, which is the one that counts.";

/// One of the checks `run` carries out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// `.adoc` and `.asciidoc` files.
    Asciidoc,
    /// C and C++ files, the `CMake` project at the unit's path.
    Cpp,
    /// `.css` and `.scss` files.
    Css,
    /// `Dockerfile`, `Containerfile` and `.dockerfile` files.
    Dockerfile,
    /// `.env.example`, `.env.sample` and `.env.template` files.
    Dotenv,
    /// `.html` and `.htm` files.
    Html,
    /// `.json`, `.jsonc` and `.geojson` files and the JSON lockfiles.
    Json,
    /// `.md` and `.markdown` files.
    Markdown,
    /// `flows.json` and `flows_*.json`.
    NodeRed,
    /// `platformio.ini`.
    Platformio,
    /// `.py` and `.pyi` files, the uv project at the unit's path.
    Python,
    /// `.rs` files, the Cargo workspace at the unit's path.
    Rust,
    /// `.sh` and `.bash` files.
    Shell,
    /// `.toml` files and the TOML lockfiles.
    Toml,
    /// `.typ` files.
    Typst,
    /// `.yml` and `.yaml` files.
    Yaml,
}

impl Check {
    /// The check of this name, if `run` carries it out.
    #[must_use]
    pub fn of(name: &str) -> Option<Self> {
        match name {
            "asciidoc" => Some(Self::Asciidoc),
            "cpp" => Some(Self::Cpp),
            "css" => Some(Self::Css),
            "dockerfile" => Some(Self::Dockerfile),
            "dotenv" => Some(Self::Dotenv),
            "html" => Some(Self::Html),
            "json" => Some(Self::Json),
            "markdown" => Some(Self::Markdown),
            "node-red" => Some(Self::NodeRed),
            "platformio" => Some(Self::Platformio),
            "python" => Some(Self::Python),
            "rust" => Some(Self::Rust),
            "shell" => Some(Self::Shell),
            "toml" => Some(Self::Toml),
            "typst" => Some(Self::Typst),
            "yaml" => Some(Self::Yaml),
            _ => None,
        }
    }

    /// The name the register gives it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Asciidoc => "asciidoc",
            Self::Cpp => "cpp",
            Self::Css => "css",
            Self::Dockerfile => "dockerfile",
            Self::Dotenv => "dotenv",
            Self::Html => "html",
            Self::Json => "json",
            Self::Markdown => "markdown",
            Self::NodeRed => "node-red",
            Self::Platformio => "platformio",
            Self::Python => "python",
            Self::Rust => "rust",
            Self::Shell => "shell",
            Self::Toml => "toml",
            Self::Typst => "typst",
            Self::Yaml => "yaml",
        }
    }

    /// What one of its files is called in a sentence.
    fn noun(self) -> &'static str {
        match self {
            Self::Asciidoc => "AsciiDoc document",
            Self::Cpp => "C or C++ file",
            Self::Css => "stylesheet",
            Self::Dockerfile => "Dockerfile",
            Self::Dotenv => "environment file example",
            Self::Html => "HTML file",
            Self::Json => "JSON file",
            Self::Markdown => "Markdown file",
            Self::NodeRed => "Node-RED file",
            Self::Platformio => "PlatformIO configuration",
            Self::Python => "Python file",
            Self::Rust => "Rust file",
            Self::Shell => "shell script",
            Self::Toml => "TOML file",
            Self::Typst => "Typst document",
            Self::Yaml => "YAML file",
        }
    }

    /// Whether it writes the versions of the plan before it tests a package:
    /// then it reads the history for them when no plan is handed in.
    #[must_use]
    pub fn writes_versions(self) -> bool {
        self == Self::Rust
    }
}

/// What a check runs with.
pub struct Context<'a> {
    /// The register, which names the programs and pins them.
    pub register: &'a Register,
    /// The policy the Rust check holds the dependencies of a workspace to,
    /// from the defaults.
    pub rust_dependencies: &'a crate::rust_dependencies::Policy,
    /// For whom the repository is meant, as its declaration says: it chooses
    /// the layers of the policy's licences the Rust check allows.
    pub audience: Option<crate::model::Audience>,
    /// The computer: where programs are looked for, and the tool's folder.
    pub env: &'a Environment,
    /// The repository root, as an absolute path without links: every program
    /// runs there, which is where the repository keeps its configuration and
    /// where a finding has to point.
    pub root: &'a Path,
    /// Where `run` makes the folder of what it hands the programs, which it
    /// removes again.
    pub temp: &'a Path,
    /// What the Rust check reads of the repository beyond its files, and
    /// what the checks read for the configuration of markdownlint, Prettier
    /// and Stylelint.
    pub packages: Packages<'a>,
    /// The `[[schema]]` entries of the declaration: the schemas the YAML
    /// check and the JSON check hold a file against beside the one it names.
    pub assigned: &'a [crate::model::Assignment],
    /// The units of the repository: the JSON check holds what `PlatformIO`
    /// writes in the project of one that builds with it to its layout
    /// ([`crate::vscode`]).
    pub units: &'a [crate::resolve::Unit],
}

/// What the Rust check reads of the repository beyond its files, and what
/// the checks read for the configuration of markdownlint, Prettier and
/// Stylelint ([`crate::linter_config`]).
pub struct Packages<'a> {
    /// The repository, into whose manifests the package test writes the
    /// versions, and from which the configuration is read.
    pub repository: &'a Repository,
    /// Every file Git tracks, as a path from the repository root: the
    /// manifests the versions are written into, the `.rs` files of an
    /// excluded package, which coverage leaves out one by one where another
    /// package lies inside it, and the files the configuration is looked for
    /// among.
    pub tracked: &'a [RelativePath],
    /// The files of `tracked` that no `[[exclude]]` entry takes out: a file
    /// of the configuration that is not read is named only among them.
    pub kept: &'a [RelativePath],
    /// The packages `[[exclude]]` takes out as a whole.
    pub excluded: &'a [Excluded],
    /// The versions the package test writes: from the plan handed in, or
    /// resolved from the history.
    pub orders: &'a [Order],
}

/// Runs the check over these files of the unit, prints what the programs
/// print and every finding, and returns the exit code: 0 when nothing was
/// found, 1 otherwise.
pub fn run(
    context: &Context<'_>,
    check: Check,
    unit: &RelativePath,
    files: &[&RelativePath],
    out: &mut Console<'_>,
) -> u8 {
    let mut log = Log { console: out };
    let noun = check.noun();
    let listed = files.len();
    let files = if matches!(
        crate::entry::placed(context.register, check.name()),
        crate::entry::Placed::Reading(_)
    ) {
        plain_files(context.root, files, &mut log)
    } else {
        files.to_vec()
    };
    if files.is_empty() {
        let read = if listed > 0 { " that is read" } else { "" };
        log.line(&format!(
            "No {noun} below '{}'{read}; there is nothing to check.",
            shown(&unit.to_string())
        ));
        return 0;
    }
    log.line(&format!("{} {noun}(s) to check:", files.len()));
    for file in &files {
        log.line(&shown(&file.to_string()));
    }
    let mut session = Session {
        context,
        unit: unit.clone(),
        files: files.iter().map(ToString::to_string).collect(),
        temp: None,
        log,
    };
    let passed = match check {
        Check::Asciidoc => asciidoc::run(&mut session),
        Check::Cpp => cpp::run(&mut session),
        Check::Css => css::run(&mut session),
        Check::Dockerfile => dockerfile::run(&mut session),
        Check::Dotenv => dotenv::run(&mut session),
        Check::Html => html::run(&mut session),
        Check::Json => json::run(&mut session),
        Check::Markdown => markdown::run(&mut session),
        Check::NodeRed => node_red::run(&mut session),
        Check::Platformio => platformio::run(&mut session),
        Check::Python => python::run(&mut session),
        Check::Rust => rust::run(&mut session),
        Check::Shell => shell::run(&mut session),
        Check::Toml => toml::run(&mut session),
        Check::Typst => typst::run(&mut session),
        Check::Yaml => yaml::run(&mut session),
    };
    u8::from(!passed)
}

/// The files of a reading check it reads: every one [`plain_file`] lets through.
/// One it refuses, a link, one behind a link or no regular file, is left out
/// with a line in the log that names it, and is no finding: what a link
/// points to is checked under its own path, where that is a file of the
/// repository. One the file system cannot say anything about stays, and the
/// check names why it cannot be read.
fn plain_files<'f>(
    root: &Path,
    files: &[&'f RelativePath],
    log: &mut Log<'_, '_>,
) -> Vec<&'f RelativePath> {
    let mut kept = Vec::with_capacity(files.len());
    for file in files {
        match plain_file(root, &file.to_string()) {
            Err(refused) if refused.refused() => log.line(&left_out(&file.to_string(), &refused)),
            _ => kept.push(*file),
        }
    }
    kept
}

/// The finding on a file a check reads by name, such as a linter's
/// configuration, that [`plain_file`] refuses.
fn by_name(refused: &crate::repository::NotRead) -> String {
    format!(
        "the check reads it by name, so it is not taken as absent, and it is not read: {refused}"
    )
}

/// Where the output goes, and how a finding is written there: text, such as
/// what a program prints, inside a stopped stretch of the console, and a
/// finding as a command of the tool's own ([`Console`]).
struct Log<'o, 'c> {
    console: &'o mut Console<'c>,
}

impl Log<'_, '_> {
    /// Writes one line of text.
    fn line(&mut self, text: &str) {
        self.console.line(text);
    }

    /// Writes every line of what a program printed.
    fn lines(&mut self, text: &str) {
        for line in text.lines() {
            self.line(line);
        }
    }

    /// Writes a command of the tool's own.
    fn command(&mut self, command: &str) {
        self.console.command(command);
    }

    /// Writes an annotation of the tool's own, once the tool writes its next
    /// other command or the call ends ([`Console::annotate`]).
    fn annotate(&mut self, annotation: &str) {
        self.console.annotate(annotation);
    }

    /// Writes a finding: on a file if it names one, at a line and a column
    /// if it gives them.
    fn error(&mut self, file: Option<&str>, position: Option<(&str, Option<&str>)>, message: &str) {
        self.annotate(&annotation(file, position, message));
    }

    /// Writes a finding that fails nothing, the way [`Log::error`] writes
    /// one that does.
    fn warning(
        &mut self,
        file: Option<&str>,
        position: Option<(&str, Option<&str>)>,
        message: &str,
    ) {
        self.annotate(&annotation_at(Level::Warning, file, position, message));
    }
}

/// How much a finding weighs: whether it fails the check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// It fails the check: the workflow command `error`.
    Error,
    /// It fails nothing: the workflow command `warning`.
    Warning,
}

impl Level {
    /// The name of its workflow command.
    fn command(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// A finding as the workflow command `error`, on a file if it names one, at a
/// line and a column if it gives them, escaped the way the runner reads it.
///
/// The message starts with the place, as `file:line:col: `. The runner takes
/// the properties out of the line it prints and shows an annotation for the
/// first ten findings of a step alone, so without the place in the message the
/// log would not say where any other finding lies. A message that brings the
/// same place, as some programs write it, names it once.
#[must_use]
pub fn annotation(
    file: Option<&str>,
    position: Option<(&str, Option<&str>)>,
    message: &str,
) -> String {
    annotation_at(Level::Error, file, position, message)
}

/// A finding as the workflow command of its level, written as [`annotation`]
/// writes it.
#[must_use]
pub fn annotation_at(
    level: Level,
    file: Option<&str>,
    position: Option<(&str, Option<&str>)>,
    message: &str,
) -> String {
    let level = level.command();
    let Some(file) = file else {
        return format!("::{level}::{}", data(message));
    };
    let mut properties = format!("file={}", property(file));
    let mut place = shown(file);
    if let Some((line, column)) = position {
        let _ = write!(properties, ",line={line}");
        let _ = write!(place, ":{line}");
        if let Some(column) = column {
            let _ = write!(properties, ",col={column}");
            let _ = write!(place, ":{column}");
        }
    }
    place.push_str(": ");
    let message = message.strip_prefix(&place).unwrap_or(message);
    format!(
        "::{level} {properties}::{}",
        data(&format!("{place}{message}"))
    )
}

/// The message of a workflow command: a line break would end the command, and
/// `%` starts an escape.
pub(crate) fn data(text: &str) -> String {
    text.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// The name of the file a script of the tool writes its findings to, in the
/// folder of what the programs are handed: one JSON object per line, with the
/// keys `level` (`error` or `warning`), `file`, `line` and `column` where the
/// finding gives them, and `message`. The tool writes each as a finding of its
/// own, after what the script printed; a line that does not read fails the
/// check.
pub const FINDINGS: &str = "findings";

/// One finding a script of the tool hands over as data: one JSON object per
/// line of its [`FINDINGS`] file.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Handed {
    /// `error`, which fails the check, or `warning`, which fails nothing.
    level: HandedLevel,
    /// The file, from the repository root, when it is about one.
    file: Option<String>,
    /// The line in it, when the finding gives one.
    line: Option<u64>,
    /// The column in that line, when the finding gives one.
    column: Option<u64>,
    /// What is wrong.
    message: String,
}

/// How much a handed finding weighs.
#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum HandedLevel {
    Error,
    Warning,
}

/// The path from the folder `from` to `to`, both absolute and without links,
/// with `..` for every part of `from` that `to` does not share.
#[must_use]
pub fn relative(from: &Path, to: &Path) -> PathBuf {
    let from: Vec<Component> = from.components().collect();
    let to: Vec<Component> = to.components().collect();
    let common = from
        .iter()
        .zip(&to)
        .take_while(|(left, right)| left == right)
        .count();
    let mut path = PathBuf::new();
    for _ in common..from.len() {
        path.push("..");
    }
    for part in &to[common..] {
        path.push(part);
    }
    path
}

/// The files in groups whose names stay below [`ARGUMENTS`] bytes, each group
/// holding one file at least.
#[must_use]
pub fn chunks<'f>(files: &[&'f str]) -> Vec<Vec<&'f str>> {
    let mut chunks: Vec<Vec<&str>> = Vec::new();
    let mut size = 0;
    for file in files {
        let length = file.len() + 1;
        match chunks.last_mut() {
            Some(chunk) if size + length <= ARGUMENTS => {
                chunk.push(file);
                size += length;
            }
            _ => {
                chunks.push(vec![file]);
                size = length;
            }
        }
    }
    chunks
}

/// The byte order mark a file may open with. It is no part of the content:
/// RFC 8259 lets a parser of JSON pass over it, YAML allows it at the start of
/// a stream, and the programs that read these files pass over it as well.
const BOM: &str = "\u{feff}";

/// What the tool's own parser finds wrong with a file, and where, when it
/// says where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The line and the column, both from 1.
    pub position: Option<(usize, usize)>,
    /// What is wrong.
    pub message: String,
}

/// A file's content as text, without the byte order mark it may open with,
/// or the finding that it is not UTF-8, which `format` has to be.
pub(crate) fn utf8<'b>(bytes: &'b [u8], format: &str) -> Result<&'b str, Finding> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text.strip_prefix(BOM).unwrap_or(text)),
        Err(error) => Err(Finding {
            position: None,
            message: crate::repository::not_utf8(format, &error),
        }),
    }
}

/// The name of a file, after its last `/`.
fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether the name of a file ends in this extension, after its last `.`,
/// matched as exactly as the register writes extensions.
fn has_extension(path: &str, extension: &str) -> bool {
    name_of(path)
        .rsplit_once('.')
        .is_some_and(|(_, ending)| ending == extension)
}

/// Whether a file is a lockfile: the register gives the checks lockfiles by
/// name and nothing else that ends in `.lock`, so every such file of a check
/// is one. Its layout is the business of the tool that writes it, so it is
/// parsed and not format-checked; a lockfile the register names later is
/// passed over the same way without a change here.
fn is_lockfile(path: &str) -> bool {
    has_extension(path, "lock")
}

/// Takes every variable whose name starts with `prefix` out of what `command`
/// inherits from this process: a program that reads its settings from such
/// variables then reads none of a developer's or a runner's.
fn without_variables(command: &mut Command, prefix: &str) {
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(prefix.as_bytes()) {
            command.env_remove(name);
        }
    }
}

/// How a program ended, as a message says it: with its exit status, or, in
/// brackets, what ended it when it gave none.
fn ended(status: ExitStatus) -> String {
    status.code().map_or_else(
        || format!("({status})"),
        |code| format!("with exit status {code}"),
    )
}

/// What goes into the folder of what the programs are handed: a file with
/// its content, or a folder.
pub type Entry = (String, Option<Vec<u8>>);

/// A program found for this run, and how to start it.
struct Tool {
    /// The file to start.
    executable: PathBuf,
    /// The search path it gets: the computer's, with the folder of its
    /// runtime in front when it has one.
    search_path: OsString,
    /// Its runtime, when one was found for it.
    runtime: Option<PathBuf>,
    /// The folder of its pinned copy, when that is the copy found; empty
    /// otherwise.
    folder: PathBuf,
}

/// How a program ended, and what it printed on both outputs as it came.
struct Ran {
    success: bool,
    /// Its exit status, when it gave one.
    code: Option<i32>,
    text: String,
}

impl Ran {
    fn failed() -> Self {
        Self {
            success: false,
            code: None,
            text: String::new(),
        }
    }
}

/// One run of a check.
struct Session<'a, 'o, 'c> {
    context: &'a Context<'a>,
    /// The unit, as the plan names it.
    unit: RelativePath,
    /// The files, as paths from the repository root.
    files: Vec<String>,
    /// The folder of what the programs are handed, once it is made.
    temp: Option<written::Folder>,
    log: Log<'o, 'c>,
}

impl Session<'_, '_, '_> {
    /// Makes the folder of what the programs are handed, with the entries
    /// `entries` gives for its path in it, and returns where it is; or writes
    /// why it cannot be made.
    fn folder(&mut self, entries: impl FnOnce(&Path) -> Vec<Entry>) -> Option<PathBuf> {
        match written::Folder::make(self.context.temp, entries) {
            Ok(folder) => {
                let path = folder.path().to_path_buf();
                self.temp = Some(folder);
                Some(path)
            }
            Err(error) => {
                self.log.error(
                    None,
                    None,
                    &format!(
                        "no folder can be made in {} for what the programs are handed: {error}",
                        self.context.temp.display()
                    ),
                );
                None
            }
        }
    }

    /// Finds a program, or writes why it cannot be used. `pinned` takes only
    /// the pinned copy, for a program whose internals are called.
    fn tool(&mut self, name: &str, pinned: bool) -> Option<Tool> {
        let register = self.context.register;
        let env = self.context.env;
        let entry = ProgramName::new(name)
            .ok()
            .and_then(|name| register.program.get_key_value(&name));
        let found = entry.and_then(|(key, program)| {
            find::locate(register, key, env)
                .filter(|location| location.pinned || !pinned)
                .map(|location| (key, program, location))
        });
        let Some((key, program, location)) = found else {
            let version =
                entry.map_or_else(String::new, |(_, program)| format!(" {}", program.version));
            let message = if pinned {
                format!(
                    "{name}{version} is not pinned in the tool's folder, and the check calls the \
                     internals of the pinned copy only; `nebensound-repo setup --pinned` installs \
                     it"
                )
            } else {
                format!(
                    "{name}{version} is neither pinned in the tool's folder nor on the computer; \
                     `nebensound-repo setup` installs it"
                )
            };
            self.log.error(None, None, &message);
            return None;
        };
        // A pinned copy installed with npm is a script that starts its
        // runtime; without one it cannot start.
        let npm = program
            .runtime
            .as_ref()
            .and_then(|runtime| register.runtime.get(runtime))
            .is_some_and(|runtime| runtime.installer == Installer::Npm);
        if location.pinned && npm && location.runtime.is_none() {
            self.log.error(
                None,
                None,
                &format!(
                    "{name} {} needs {} {} or later, and there is none; `nebensound-repo setup \
                     --with-runtimes` installs it",
                    program.version,
                    program
                        .runtime
                        .as_ref()
                        .map_or("", |runtime| runtime.as_str()),
                    program.runtime_minimum.as_deref().unwrap_or_default()
                ),
            );
            return None;
        }
        let search_path = match &location.runtime {
            Some(runtime) => search_path_with(runtime, env),
            None => env.search_path.clone(),
        };
        let folder = env
            .folder
            .as_deref()
            .filter(|_| location.pinned)
            .map(|folder| find::program_folder(folder, key, &program.version))
            .unwrap_or_default();
        Some(Tool {
            executable: location.executable,
            search_path,
            runtime: location.runtime,
            folder,
        })
    }

    /// A command that starts `program` at the repository root with this
    /// search path.
    fn command(&self, program: &Path, search_path: &OsStr) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.context.root)
            .env("PATH", search_path)
            .stdin(Stdio::null());
        command
    }

    /// Runs a program to its end: whether it succeeded, and what it printed
    /// on both outputs in the order it printed it. A program that cannot be
    /// started is written as a finding and counts as failed.
    fn capture(&mut self, mut command: Command, what: &str) -> Ran {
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
            Ok((mut reader, mut child)) => {
                let mut bytes = Vec::new();
                let _ = reader.read_to_end(&mut bytes);
                let status = child.wait().ok();
                Ran {
                    success: status.is_some_and(|status| status.success()),
                    code: status.and_then(|status| status.code()),
                    text: String::from_utf8_lossy(&bytes).into_owned(),
                }
            }
            Err(error) => {
                self.log
                    .error(None, None, &format!("{what} cannot be started: {error}"));
                Ran::failed()
            }
        }
    }

    /// Runs a program to its end and keeps what it printed on each output
    /// apart, with its exit status. A program that cannot be started is
    /// written as a finding, and nothing is returned.
    fn output(&mut self, mut command: Command, what: &str) -> Option<Output> {
        match command.output() {
            Ok(output) => Some(output),
            Err(error) => {
                self.log
                    .error(None, None, &format!("{what} cannot be started: {error}"));
                None
            }
        }
    }

    /// Runs a tool with these arguments, and with a file of the repository
    /// on its standard input if one is given.
    fn execute(&mut self, tool: &Tool, args: &[OsString], input: Option<&str>, what: &str) -> Ran {
        let mut command = self.command(&tool.executable, &tool.search_path);
        command.args(args);
        if let Some(file) = input {
            match open_plain(self.context.root, file) {
                Ok(file) => {
                    command.stdin(file);
                }
                Err(error) => {
                    self.log
                        .error(Some(file), None, &format!("cannot be read: {error}"));
                    return Ran::failed();
                }
            }
        }
        self.capture(command, what)
    }

    /// Runs a tool over these files, in as many calls as the command line
    /// needs: whether every call succeeded, and what they printed.
    fn over(&mut self, tool: &Tool, args: &[OsString], files: &[&str], what: &str) -> Ran {
        let mut all = Ran {
            success: true,
            code: None,
            text: String::new(),
        };
        for chunk in chunks(files) {
            let mut call: Vec<OsString> = args.to_vec();
            call.push("--".into());
            call.extend(chunk.iter().map(OsString::from));
            let ran = self.execute(tool, &call, None, what);
            all.success &= ran.success;
            all.text.push_str(&ran.text);
        }
        all
    }

    /// Writes the findings a script of the tool handed over in the file
    /// `findings` (see [`FINDINGS`]) as findings of the tool's own: whether
    /// every one of them read. A script prints no workflow command; what it
    /// prints is text like any program's, and the tool writes each finding it
    /// hands over, after that text. A line that does not read as a finding is
    /// written as a finding of its own and fails the check.
    fn handed(&mut self, what: &str) -> bool {
        let text = match self.back(FINDINGS) {
            Ok(text) => text,
            Err(error) => {
                self.log.error(
                    None,
                    None,
                    &format!("the findings of {what} cannot be read: {error}"),
                );
                return false;
            }
        };
        let mut read = true;
        for line in text.lines().filter(|line| !line.is_empty()) {
            match serde_json::from_str::<Handed>(line) {
                Ok(finding) => {
                    let line = finding.line.map(|line| line.to_string());
                    let column = finding.column.map(|column| column.to_string());
                    let position = line.as_deref().map(|line| (line, column.as_deref()));
                    let level = match finding.level {
                        HandedLevel::Error => Level::Error,
                        HandedLevel::Warning => Level::Warning,
                    };
                    self.log.annotate(&annotation_at(
                        level,
                        finding.file.as_deref(),
                        position,
                        &finding.message,
                    ));
                }
                Err(error) => {
                    read = false;
                    self.log.error(
                        None,
                        None,
                        &format!(
                            "{what} handed over a finding that does not read ({error}): {line}"
                        ),
                    );
                }
            }
        }
        read
    }

    /// What a file of the repository holds, or [`None`] after a finding that
    /// says why it cannot be read.
    fn contents(&mut self, file: &str) -> Option<Vec<u8>> {
        match read_plain(self.context.root, file) {
            Ok(bytes) => Some(bytes),
            Err(error) => {
                self.log
                    .error(Some(file), None, &format!("cannot be read: {error}"));
                None
            }
        }
    }

    /// Writes what the tool's own parser found in a file, at its line and
    /// column where it gives them.
    fn finding(&mut self, file: &str, finding: &Finding) {
        let line = finding.position.map(|(line, _)| line.to_string());
        let column = finding.position.map(|(_, column)| column.to_string());
        let position = line.as_deref().map(|line| (line, column.as_deref()));
        self.log.error(Some(file), position, &finding.message);
    }

    /// The file `name` a program or a script wrote into the folder of what
    /// the programs are handed, as text: an error where there is no such
    /// folder or file.
    fn back(&self, name: &'static str) -> std::io::Result<String> {
        self.temp
            .as_ref()
            .ok_or(std::io::Error::from(std::io::ErrorKind::NotFound))
            .and_then(|folder| folder.text(name))
    }

    /// [`Self::back`] as bytes.
    fn back_bytes(&self, name: &'static str) -> std::io::Result<Vec<u8>> {
        self.temp
            .as_ref()
            .ok_or(std::io::Error::from(std::io::ErrorKind::NotFound))
            .and_then(|folder| folder.bytes(name))
    }

    /// Whether a path from the repository root is a file of the
    /// repository, as [`plain_file`] holds it.
    fn is_file(&self, path: &str) -> bool {
        plain_file(self.context.root, path).is_ok()
    }

    /// The first of these files at the repository root that is there, by its
    /// name, [`None`] where none of them is, or an error after a finding on
    /// one [`plain_file`] refuses: a configuration a check reads by name is
    /// never taken as absent, since a check that went on without it would
    /// pass with rules nobody chose.
    fn named(&mut self, names: &[&'static str]) -> Result<Option<&'static str>, ()> {
        for name in names {
            match plain_file(self.context.root, name) {
                Ok(_) => return Ok(Some(name)),
                Err(refused) if refused.refused() => {
                    self.log.error(Some(name), None, &by_name(&refused));
                    return Err(());
                }
                Err(_) => {}
            }
        }
        Ok(None)
    }

    /// What a file of the repository holds, as text, or nothing when it
    /// cannot be read: for a part that only quotes from a file another part
    /// has read or names already.
    fn text(&self, file: &str) -> String {
        read_plain(self.context.root, file)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default()
    }

    /// Prettier over these files: they are formatted the way it writes them.
    /// `ignore` is an empty file in the folder of what the programs are
    /// handed.
    ///
    /// Prettier looks for nothing of the repository. `--no-config` keeps it
    /// from searching the tree for a file of its configuration, from reading
    /// `.editorconfig`, and so from loading a configuration in JavaScript, a
    /// shared configuration or a plugin one of them names; an `overrides`
    /// entry reaches it only as the options the tool worked out. The tool
    /// reads the repository's configuration instead
    /// ([`crate::linter_config::prettier`]), the same way in every check that
    /// formats with Prettier, and hands each file its options as flags,
    /// starting Prettier once for each group of files with the same options.
    /// Every problem with the configuration is a finding at its file and
    /// fails the check, and what it is about is not handed over.
    ///
    /// It reads no ignore file either: by default it would read
    /// `.prettierignore` and `.gitignore` and silently pass what they name,
    /// so it is handed an empty one instead, and it leaves out no
    /// `node_modules` either. `requirePragma`, `checkIgnorePragma` and a
    /// range (`rangeStart`, `rangeEnd`), which would pass a whole file or a
    /// part of it unchecked, fail the check by name in the configuration at
    /// any value but the one that changes nothing, and are set to that value
    /// on the command line as well. Without colours, so that the lines read
    /// the same everywhere.
    ///
    /// Prettier names an unformatted file as `[warn] <file>` and one it
    /// cannot parse as `[error] <file>: <message>`; each becomes a finding on
    /// its file, and the line stays in the output as it is.
    fn prettier(&mut self, tool: &Tool, ignore: &Path, files: &[&str]) -> bool {
        let packages = &self.context.packages;
        let tracked: Vec<&RelativePath> = packages.tracked.iter().collect();
        let kept: BTreeSet<&RelativePath> = packages.kept.iter().collect();
        let read = packages.repository.reader();
        let (handed, problems) = prettier::read_in(
            self.context.register,
            &tracked,
            &|file| kept.contains(file),
            &read,
        );
        for problem in &problems {
            self.log
                .error(Some(&problem.file.to_string()), None, &problem.message);
        }
        let mut success = problems.is_empty();
        for (options, members) in handed.groups(files) {
            if handed.configured() {
                self.log.line(&format!(
                    "Prettier formats {} file(s) with {}.",
                    members.len(),
                    if options.is_empty() {
                        "its own defaults".to_owned()
                    } else {
                        options.join(" ")
                    }
                ));
            }
            let mut args: Vec<OsString> = vec![
                "--check".into(),
                "--no-color".into(),
                "--with-node-modules".into(),
                "--ignore-path".into(),
                ignore.into(),
                "--no-require-pragma".into(),
                "--no-check-ignore-pragma".into(),
                "--range-start=0".into(),
                "--range-end=Infinity".into(),
                "--no-config".into(),
            ];
            args.extend(options.into_iter().map(OsString::from));
            success &= self.formatted(tool, &args, &members);
        }
        success
    }

    /// One start of Prettier with these arguments over these files, and the
    /// findings read off what it printed: whether it passed.
    fn formatted(&mut self, tool: &Tool, args: &[OsString], files: &[&str]) -> bool {
        let ran = self.over(tool, args, files, "Prettier");
        for line in ran.text.lines() {
            self.log.line(line);
            if let Some(file) = line
                .strip_prefix("[warn] ")
                .filter(|file| self.is_file(file))
            {
                self.log
                    .error(Some(file), None, "not formatted the way Prettier writes it");
            } else if let Some((file, message)) = line
                .strip_prefix("[error] ")
                .and_then(|rest| rest.split_once(": "))
                .filter(|(file, message)| {
                    !file.contains(':') && !message.is_empty() && self.is_file(file)
                })
            {
                self.log.error(
                    Some(file),
                    None,
                    &format!("Prettier cannot read it: {message}"),
                );
            }
        }
        ran.success
    }
}
