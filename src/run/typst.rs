//! The Typst check: every `.typ` file is formatted the way typstyle writes it
//! and compiles with the Typst compiler without a single diagnostic, a warning
//! counting like an error. Building the document belongs nowhere here.
//!
//! The parts each run even when another failed, so that one run reports every
//! finding at once.
//!
//! typstyle runs in its checking mode ([`TYPSTYLE`]) and rewrites nothing. It
//! reads no configuration file at all, so its style is the one of its pinned
//! version.
//!
//! Each document is compiled on its own ([`arguments`]), with the unit's folder
//! as the root, so that it reads no file outside it, into a PDF in the folder
//! of what the programs are handed, which is thrown away with it. Typst gets
//! the fonts it carries itself and copies of the font files Git tracks in the
//! unit, and none of the computer's: a font it does not find is its warning,
//! and so a finding. It gets an empty folder of packages and an empty cache of
//! packages, so that no package of the computer resolves an import.
//!
//! Typst fetches a package it does not find from the network, and offers no
//! flag against it. So it runs behind a proxy of the tool's own
//! ([`Offline`]): every address it would reach goes to the loopback address,
//! where the tool refuses the request and notes it; nothing leaves the
//! computer, and the note is a finding of its own. Typst reads the proxy from
//! the variables of its environment ([`isolate`]), which also loses every
//! variable of Typst's own and every proxy setting of the computer.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use regex::Regex;

use super::{Entry, Session, Tool, ended, left_out, name_of, without_variables};
use crate::path::RelativePath;
use crate::repository::read_plain;

/// The flags of typstyle: report every file that is not formatted, and write
/// nothing.
pub const TYPSTYLE: &[&str] = &["--check"];

/// The extensions of the font files Typst loads from a folder, in any case.
pub const FONTS: &[&str] = &["ttf", "otf", "ttc", "otc"];

/// The variables a proxy is read from, in every spelling Typst reads: it
/// fetches over HTTPS, and reads `https_proxy`, then `HTTPS_PROXY`, then
/// `all_proxy` and `ALL_PROXY`; the ones for HTTP are set as well, so that no
/// address is left out.
pub const PROXY: &[&str] = &[
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "ALL_PROXY",
    "http_proxy",
    "HTTP_PROXY",
];

/// The folder in the folder of what the programs are handed that holds the
/// copies of the font files, and the only one Typst searches for fonts.
const FONT_FOLDER: &str = "fonts";

/// The folder of local packages Typst is given: empty.
const PACKAGE_FOLDER: &str = "packages";

/// The cache of packages Typst is given: empty.
const CACHE_FOLDER: &str = "cache";

/// What Typst writes, thrown away with the folder.
const DOCUMENT: &str = "document.pdf";

/// The arguments of one compilation of `file`, a path from the repository
/// root, with the unit's folder `unit` as the root, in `folder`, the folder of
/// what the programs are handed. Diagnostics come in the short format, one a
/// line, with their file, line and column.
#[must_use]
pub fn arguments(unit: &str, folder: &Path, file: &str) -> Vec<OsString> {
    compiling(unit, folder, file, &[], &folder.join(DOCUMENT))
}

/// The arguments of one compilation of `file` as [`arguments`] gives them,
/// with `flags` before the file and the PDF written to `output`: the build
/// `typst` adds its own flags this way and keeps every limit of the check.
#[must_use]
pub fn compiling(
    unit: &str,
    folder: &Path,
    file: &str,
    flags: &[OsString],
    output: &Path,
) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = ["--color", "never", "compile", "--root", unit]
        .into_iter()
        .map(OsString::from)
        .collect();
    arguments.push("--ignore-system-fonts".into());
    for (flag, name) in [
        ("--font-path", FONT_FOLDER),
        ("--package-path", PACKAGE_FOLDER),
        ("--package-cache-path", CACHE_FOLDER),
    ] {
        arguments.push(flag.into());
        arguments.push(folder.join(name).into_os_string());
    }
    arguments.extend(flags.iter().cloned());
    for argument in [
        "--diagnostic-format",
        "short",
        "--format",
        "pdf",
        "--",
        file,
    ] {
        arguments.push(argument.into());
    }
    arguments.push(output.as_os_str().to_owned());
    arguments
}

/// What Typst is handed in the folder of what the programs are handed, each
/// entry a path in that folder with the content of a file, or [`None`] for a
/// folder: the folders it searches for fonts and packages, and a copy of every
/// font file Git tracks in the unit `unit`, each under a name of its own. The
/// files are read below `root`, the repository root, from `tracked`, every
/// file Git tracks. A font file the tool does not read, such as one behind a
/// link, is left out; the second part holds the line for the log about each.
#[must_use]
pub fn handed(
    root: &Path,
    unit: &RelativePath,
    tracked: &[RelativePath],
) -> (Vec<Entry>, Vec<String>) {
    let mut entries: Vec<Entry> = [FONT_FOLDER, PACKAGE_FOLDER, CACHE_FOLDER]
        .into_iter()
        .map(|folder| (folder.to_owned(), None))
        .collect();
    let mut lines = Vec::new();
    let fonts = tracked
        .iter()
        .filter(|path| unit.contains(path))
        .map(ToString::to_string)
        .filter(|path| is_font(path));
    for (index, path) in fonts.enumerate() {
        match read_plain(root, &path) {
            Ok(bytes) => entries.push((
                format!("{FONT_FOLDER}/{index}-{}", name_of(&path)),
                Some(bytes),
            )),
            Err(refused) => lines.push(left_out(&path, &refused)),
        }
    }
    (entries, lines)
}

/// Takes the variables of the computer out of what Typst would read and points
/// it at the proxy `proxy`: every variable of Typst's own (`TYPST_*`, such as
/// `TYPST_FONT_PATHS` or `TYPST_PACKAGE_PATH`), `SOURCE_DATE_EPOCH`, which it
/// reads for the date of the document, and every proxy setting, `no_proxy`
/// included, which would let an address pass by the proxy.
pub fn isolate(command: &mut Command, proxy: &str) {
    without_variables(command, "TYPST_");
    command.env_remove("SOURCE_DATE_EPOCH");
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with("_proxy")
        {
            command.env_remove(name);
        }
    }
    for name in PROXY {
        command.env(name, proxy);
    }
}

/// Whether Typst loads a file of this name as a font.
#[must_use]
pub fn is_font(path: &str) -> bool {
    name_of(path)
        .rsplit_once('.')
        .is_some_and(|(_, ending)| FONTS.iter().any(|font| ending.eq_ignore_ascii_case(font)))
}

/// A diagnostic of Typst in its short format: `<file>:<line>:<column>:
/// <level>: <message>`, or `<level>: <message>` where it names no place.
static DIAGNOSTIC: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^(?:(.+?):(\d+):(\d+): )?(error|warning): (.*)$").ok());

/// One diagnostic of Typst.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Diagnostic<'l> {
    /// Where it is: the file, as a path from where Typst runs, the line from
    /// 1, and the column from 1, when it names a place.
    pub place: Option<(&'l str, &'l str, u64)>,
    /// Whether it is a warning rather than an error.
    pub warning: bool,
    /// What it says.
    pub message: &'l str,
}

/// The diagnostic a line Typst printed holds, if it holds one. Typst counts
/// the column from 0, and an annotation from 1, so the column is moved by one.
#[must_use]
pub fn diagnostic(line: &str) -> Option<Diagnostic<'_>> {
    let captures = DIAGNOSTIC.as_ref().and_then(|regex| regex.captures(line))?;
    let text = |index: usize| captures.get(index).map(|found| found.as_str());
    let place = text(1)
        .zip(text(2))
        .zip(text(3))
        .map(|((file, line), column)| {
            (
                file,
                line,
                column
                    .parse::<u64>()
                    .map_or(u64::MAX, |column| column.saturating_add(1)),
            )
        });
    Some(Diagnostic {
        place,
        warning: text(4) == Some("warning"),
        message: text(5).unwrap_or_default(),
    })
}

/// The message of the finding on a diagnostic: what Typst said, with what the
/// tool adds to it, for `by`, the check or the build that compiles.
#[must_use]
pub fn finding(diagnostic: &Diagnostic<'_>, by: &str) -> String {
    let mut message = diagnostic.message.to_owned();
    if diagnostic.message.starts_with("unknown font family") {
        message.push_str(
            "; Typst has its own fonts here and the font files the unit tracks, and none of the \
             computer's: commit the font file to the unit",
        );
    }
    if diagnostic.warning {
        let _ = write!(
            message,
            " (a warning of Typst, which fails the {by} as an error does)"
        );
    }
    message
}

/// The finding on a document for which Typst asked the network for something,
/// with each request the proxy refused, for `by`, the check or the build that
/// compiles.
#[must_use]
pub fn network(asked: &[String], by: &str) -> String {
    let addresses: Vec<&str> = asked
        .iter()
        .map(|request| {
            request
                .split_whitespace()
                .nth(1)
                .unwrap_or("an address it did not name")
        })
        .collect();
    format!(
        "imports a package, which Typst would fetch from the network, and the {by} fetches \
         nothing: Typst asked to reach {}, and the request was refused before it left the \
         computer",
        addresses.join(", ")
    )
}

/// The finding on a program that ended in a way that does not fit what it
/// printed: `ended` is how it ended, such as `with exit status 2`, and
/// `printed` what it printed.
#[must_use]
pub fn unfit(program: &str, ended: &str, printed: &str) -> String {
    format!(
        "{program} ended {ended} although it {printed}, so its result cannot be trusted; its \
         output stands in the log"
    )
}

/// A number of things, in words: `no file`, `1 file(s)`, `2 file(s)`.
#[must_use]
pub fn counted(count: usize, noun: &str) -> String {
    match count {
        0 => format!("no {noun}"),
        count => format!("{count} {noun}(s)"),
    }
}

/// A finding of one compilation, as it is reported.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reported {
    /// The file it is at: the one Typst names, as a path from where it runs,
    /// or else the file compiled.
    pub file: String,
    /// The line, and the column from 1, where Typst names a place.
    pub place: Option<(String, String)>,
    /// What it says.
    pub message: String,
}

impl Reported {
    /// Where it is, as an annotation names a place: the line, and the
    /// column.
    #[must_use]
    pub fn position(&self) -> Option<(&str, Option<&str>)> {
        self.place
            .as_ref()
            .map(|(line, column)| (line.as_str(), Some(column.as_str())))
    }
}

/// One compilation, judged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judged {
    /// Whether Typst reported nothing, asked the network for nothing and
    /// ended as it should.
    pub passed: bool,
    /// The findings on it that were not reported before, in the order Typst
    /// gave them: its diagnostics, then the requests the proxy refused, then
    /// an end that does not fit what it printed.
    pub findings: Vec<Reported>,
}

/// Judges one compilation of `file` for `by`, the check or the build that
/// compiles: what Typst printed and how it ended (`output`), and the requests
/// the proxy refused (`asked`). Every diagnostic fails it, a warning as an
/// error does. A finding `seen` holds already is not reported again, so that a
/// diagnostic in a part that several documents include is reported once;
/// every other one goes into `seen`.
#[must_use]
pub fn judge(
    file: &str,
    output: &Output,
    asked: &[String],
    seen: &mut BTreeSet<Reported>,
    by: &str,
) -> Judged {
    let out = String::from_utf8_lossy(&output.stdout);
    let err = String::from_utf8_lossy(&output.stderr);
    let mut all = Vec::new();
    let mut errors = 0_usize;
    for line in err.lines().chain(out.lines()) {
        let Some(diagnostic) = diagnostic(line) else {
            continue;
        };
        errors += usize::from(!diagnostic.warning);
        let (at, place) = diagnostic.place.map_or((file, None), |(at, line, column)| {
            (at, Some((line.to_owned(), column.to_string())))
        });
        all.push(Reported {
            file: at.to_owned(),
            place,
            message: finding(&diagnostic, by),
        });
    }
    let found = !all.is_empty();
    if !asked.is_empty() {
        all.push(Reported {
            file: file.to_owned(),
            place: None,
            message: network(asked, by),
        });
    }
    // Typst ends with 0 when it compiled the document, warnings or not, and
    // with 1 after an error. Any other end, or one that does not fit what it
    // printed, means that it did not compile the document as it says.
    let fits = matches!(
        (output.status.code(), errors),
        (Some(0), 0) | (Some(1), 1..)
    );
    if !fits {
        all.push(Reported {
            file: file.to_owned(),
            place: None,
            message: unfit(
                "Typst",
                &ended(output.status),
                &format!("printed {}", counted(errors, "error")),
            ),
        });
    }
    Judged {
        passed: fits && !found && asked.is_empty(),
        findings: all
            .into_iter()
            .filter(|reported| seen.insert(reported.clone()))
            .collect(),
    }
}

/// What typstyle says about a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said<'l> {
    /// It is not formatted the way typstyle writes it.
    Unformatted(&'l str),
    /// typstyle cannot parse it, and leaves it as it is.
    Unparsed(&'l str),
}

/// What a line typstyle printed says about one of `files`.
#[must_use]
pub fn said<'l>(line: &'l str, files: &[&str]) -> Option<Said<'l>> {
    if let Some(file) = line.strip_prefix("Would reformat: ") {
        return files.contains(&file).then_some(Said::Unformatted(file));
    }
    let file = line
        .strip_prefix("warn: Failed to parse ")?
        .strip_suffix(". The source is erroneous.")?;
    files.contains(&file).then_some(Said::Unparsed(file))
}

/// The answer to every request that reaches the proxy.
const REFUSED: &[u8] = b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// The most of a request the proxy reads before it refuses it.
const HEAD: u64 = 16 * 1024;

/// How long the proxy waits for a request that does not come.
const PATIENCE: Duration = Duration::from_secs(5);

/// A proxy on the loopback address that refuses every request and notes the
/// first line of each, such as `CONNECT packages.typst.org:443 HTTP/1.1`. A
/// program pointed at it reaches nothing beyond the computer: it asks the
/// proxy to connect it, and the proxy never does. It stops when it is
/// finished or dropped.
pub struct Offline {
    /// Where it listens.
    address: SocketAddr,
    /// The first line of every request it refused.
    asked: Arc<Mutex<Vec<String>>>,
    /// Set when it is to stop.
    stop: Arc<AtomicBool>,
    /// The thread that answers, until it stopped.
    thread: Option<JoinHandle<()>>,
}

impl Offline {
    /// Starts the proxy on a free port of the loopback address.
    ///
    /// # Errors
    ///
    /// When no port can be had or no thread started.
    pub fn start() -> io::Result<Self> {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (answered, halted) = (Arc::clone(&asked), Arc::clone(&stop));
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|listener| listener.local_addr().map(|address| (listener, address)))
            .and_then(|(listener, address)| {
                std::thread::Builder::new()
                    .name("offline".to_owned())
                    .spawn(move || {
                        // An error of `accept` ends the loop instead of being
                        // tried again at once: Typst then reaches nobody, and
                        // fails at the import with an error of its own.
                        for stream in listener.incoming().map_while(Result::ok) {
                            if halted.load(Ordering::SeqCst) {
                                break;
                            }
                            refuse(&stream, &answered);
                        }
                    })
                    .map(|thread| Self {
                        address,
                        asked,
                        stop,
                        thread: Some(thread),
                    })
            })
    }

    /// The proxy's address, as a variable of a proxy names it.
    #[must_use]
    pub fn proxy(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Stops the proxy and returns the first line of every request it
    /// refused, in the order they came.
    #[must_use]
    pub fn finish(mut self) -> Vec<String> {
        self.halt();
        std::mem::take(&mut *self.asked.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Stops the thread that answers, once: a connection of its own wakes it
    /// to see that it is to stop.
    fn halt(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.stop.store(true, Ordering::SeqCst);
            // Without the wake-up connection the thread may wait in `accept`
            // for good, so it is joined only when the connection was made,
            // and otherwise let go.
            let _ = TcpStream::connect(self.address).map(|_| thread.join());
        }
    }
}

impl Drop for Offline {
    fn drop(&mut self) {
        self.halt();
    }
}

/// Reads the head of one request, notes its first line and refuses it.
fn refuse(stream: &TcpStream, asked: &Mutex<Vec<String>>) {
    let _ = stream.set_read_timeout(Some(PATIENCE));
    let mut head = BufReader::new(stream.take(HEAD));
    let mut first = String::new();
    let _ = head.read_line(&mut first);
    let mut line = String::new();
    while head.read_line(&mut line).is_ok_and(|read| read > 0) && !line.trim_end().is_empty() {
        line.clear();
    }
    asked
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(first.trim_end().to_owned());
    let mut stream = stream;
    let _ = stream.write_all(REFUSED);
}

/// Runs the check; whether it found nothing.
pub(super) fn run(session: &mut Session<'_, '_, '_>) -> bool {
    // A missing program is named and fails the check, and the part whose
    // program was found still runs, so that one run reports every finding.
    let typstyle = session.tool("typstyle", false);
    let typst = session.tool("typst", false);
    let (read, files) = read(session);
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    let formatted = typstyle.is_some_and(|typstyle| formatted(session, &typstyle, &refs));
    let compiled = typst.is_some_and(|typst| compiled(session, &typst, &refs));
    read && formatted && compiled
}

/// Reads every file of the check: whether each is UTF-8, and the files that
/// are handed to the programs, those that are.
fn read(session: &mut Session<'_, '_, '_>) -> (bool, Vec<String>) {
    let mut passed = true;
    let mut files = Vec::new();
    for file in session.files.clone() {
        let Some(bytes) = session.contents(&file) else {
            passed = false;
            continue;
        };
        if let Err(finding) = super::utf8(&bytes, "Typst") {
            session.finding(&file, &finding);
            passed = false;
            continue;
        }
        files.push(file);
    }
    (passed, files)
}

/// typstyle over the files, in as many calls as the command line needs:
/// whether every one is formatted the way it writes it.
fn formatted(session: &mut Session<'_, '_, '_>, typstyle: &Tool, files: &[&str]) -> bool {
    let mut passed = true;
    for chunk in super::chunks(files) {
        let mut command = session.command(&typstyle.executable, &typstyle.search_path);
        // It colours what it prints when the computer forces colour, and the
        // lines would not read.
        without_variables(&mut command, "CLICOLOR");
        command.args(TYPSTYLE).arg("--").args(&chunk);
        let ran = session.capture(command, "typstyle");
        let mut found = false;
        let mut unformatted = 0_usize;
        for line in ran.text.lines() {
            session.log.line(line);
            match said(line, &chunk) {
                Some(Said::Unformatted(file)) => {
                    session.log.error(
                        Some(file),
                        None,
                        "not formatted the way typstyle writes it; 'typstyle --inplace' fixes it",
                    );
                    unformatted += 1;
                    found = true;
                }
                Some(Said::Unparsed(file)) => {
                    session.log.error(
                        Some(file),
                        None,
                        "typstyle cannot parse it, so its layout is not checked; the compiler \
                         names where it is broken",
                    );
                    found = true;
                }
                None => {}
            }
        }
        // typstyle ends with 1 when a file is to be reformatted and with 0
        // otherwise, also where it cannot parse one. Any other end means that
        // it could not check every file.
        if ran.code != Some(i32::from(unformatted > 0)) {
            session.log.error(
                None,
                None,
                &unfit(
                    "typstyle",
                    &ran.code.map_or_else(
                        || "without an exit status".to_owned(),
                        |code| format!("with exit status {code}"),
                    ),
                    &format!("named {} to reformat", counted(unformatted, "file")),
                ),
            );
        }
        passed &= ran.code == Some(0) && !found;
    }
    passed
}

/// Compiles every file on its own: whether Typst reported nothing for any of
/// them and asked the network for nothing.
fn compiled(session: &mut Session<'_, '_, '_>, typst: &Tool, files: &[&str]) -> bool {
    if files.is_empty() {
        return true;
    }
    let entries = fonts(session);
    let Some(folder) = session.folder(|_| entries) else {
        return false;
    };
    let unit = session.unit.to_string();
    // A part that several documents include is reported once.
    let mut seen = BTreeSet::new();
    let mut passed = true;
    for file in files {
        let ran = Offline::start().and_then(|offline| {
            let mut command = session.command(&typst.executable, &typst.search_path);
            isolate(&mut command, &offline.proxy());
            command.args(arguments(&unit, &folder, file));
            command.output().map(|output| (output, offline.finish()))
        });
        passed &= match ran {
            Ok((output, asked)) => judged(session, file, &output, &asked, &mut seen),
            Err(error) => {
                session
                    .log
                    .error(None, None, &format!("Typst cannot be started: {error}"));
                false
            }
        };
    }
    passed
}

/// The folder of what Typst is handed ([`handed`]), with a line in the log
/// for every font file that is left out.
fn fonts(session: &mut Session<'_, '_, '_>) -> Vec<Entry> {
    let context = session.context;
    let (entries, left) = handed(context.root, &session.unit, context.packages.tracked);
    for line in &left {
        session.log.line(line);
    }
    entries
}

/// The findings of one compilation of `file` ([`judge`]), written as such:
/// whether Typst reported nothing, asked the network for nothing and ended as
/// it should.
fn judged(
    session: &mut Session<'_, '_, '_>,
    file: &str,
    output: &Output,
    asked: &[String],
    seen: &mut BTreeSet<Reported>,
) -> bool {
    session.log.lines(&String::from_utf8_lossy(&output.stdout));
    session.log.lines(&String::from_utf8_lossy(&output.stderr));
    let judged = judge(file, output, asked, seen, "check");
    for reported in &judged.findings {
        session
            .log
            .error(Some(&reported.file), reported.position(), &reported.message);
    }
    judged.passed
}
