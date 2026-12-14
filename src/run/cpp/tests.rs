//! The build and the tests of the C and C++ check: `CMake` configures the
//! unit's `CMakeLists.txt` into a folder outside the repository with Ninja,
//! Clang and the flags the tool sets ([`super::FLAGS`]), builds it, and `CTest`
//! runs every test it registers.
//!
//! A build that fails is a finding at each place the compiler or `CMake` names,
//! a file and a line, and one without a place where they name none. A test
//! that fails is a finding; where its output holds the report of a sanitizer,
//! the finding names the sanitizer's words and stands at the place the report
//! names: the place of the undefined behaviour, or the summary of
//! `AddressSanitizer`.

use std::ffi::OsString;
use std::fs;
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;

use super::super::Session;
use super::super::rust::stream;
use super::{FLAGS, Paths, Programs, SYSTEM_HEADERS, prefixed};

/// A diagnostic of the compiler that fails the build:
/// `file:line:column: error: message`, `fatal error` as well.
static COMPILER: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^(?P<file>[^\s:][^:]*):(?P<line>\d+):(?:(?P<column>\d+):)? (?:fatal )?error: (?P<message>.+)$").ok()
});

/// An error of `CMake` at a place of a file it reads:
/// `CMake Error at CMakeLists.txt:4 (add_executable):`.
static CMAKE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^CMake Error at (?P<file>.+):(?P<line>\d+) \((?P<command>[^)]*)\):$").ok()
});

/// `UndefinedBehaviorSanitizer`'s report: `file:line:column: runtime error:
/// message`.
static UNDEFINED: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?P<file>[^\s:][^:]*):(?P<line>\d+):(?:(?P<column>\d+):)? runtime error: (?P<message>.+)$").ok()
});

/// The summary of another sanitizer's report:
/// `SUMMARY: AddressSanitizer: heap-buffer-overflow file:line[:column] in
/// function`, the place left out where the sanitizer knows none.
static SUMMARY: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^SUMMARY: (?P<sanitizer>\w+Sanitizer): (?P<kind>\S+)(?: (?P<file>[^\s:][^:]*):(?P<line>\d+)(?::(?P<column>\d+))?)?").ok()
});

/// The summary of `LeakSanitizer`'s report, in the form its documentation
/// gives: `SUMMARY: AddressSanitizer: 7 byte(s) leaked in 1 allocation(s).`,
/// whichever sanitizer it runs in.
static LEAK: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^SUMMARY: \w+Sanitizer: (?P<leaked>\d+ byte\(s\) leaked in \d+ allocation\(s\))")
        .ok()
});

/// A frame of a sanitizer's stack: `#1 0x4da26a in main memory-leak.c:4:7`.
static FRAME: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"^\s*#\d+ 0x[0-9a-fA-F]+ in \S+ (?P<file>[^\s:][^:]*):(?P<line>\d+)(?::(?P<column>\d+))?",
    )
    .ok()
});

/// The parts of `line` a pattern matches.
fn captures<'t>(pattern: &LazyLock<Option<Regex>>, line: &'t str) -> Option<regex::Captures<'t>> {
    pattern.as_ref().and_then(|pattern| pattern.captures(line))
}

/// A place a program names: a file from the repository root, where the place
/// lies in the repository, and its line and column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The file, from the repository root.
    pub file: String,
    /// The line, from 1.
    pub line: String,
    /// The column, from 1, where the program names one.
    pub column: Option<String>,
}

/// A finding read off what a program printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    /// Where it stands, where the program names a place in the repository.
    pub place: Option<Place>,
    /// What is wrong.
    pub message: String,
}

/// The place `file`, `line` and `column` of a match name, where the file lies
/// in the repository; the message names it otherwise.
fn place(paths: &Paths, found: &regex::Captures<'_>, message: String) -> Read {
    let named = |name: &str| found.name(name).map(|part| part.as_str().to_owned());
    let file = named("file");
    match file.as_deref().and_then(|file| paths.in_repository(file)) {
        Some(inside) => Read {
            place: Some(Place {
                file: inside,
                line: named("line").unwrap_or_default(),
                column: named("column"),
            }),
            message,
        },
        None => Read {
            message: match (file, named("line")) {
                (Some(file), Some(line)) => format!("{message} (at {file}:{line})"),
                _ => message,
            },
            place: None,
        },
    }
}

/// The findings a failed configuration or build printed: every error of the
/// compiler and of `CMake`, in the order printed.
#[must_use]
pub fn build_findings(paths: &Paths, printed: &str) -> Vec<Read> {
    let lines: Vec<&str> = printed.lines().collect();
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if let Some(error) = captures(&COMPILER, line) {
            let message = format!("the build fails: {}", &error["message"]);
            found.push(place(paths, &error, message));
        } else if let Some(error) = captures(&CMAKE, line) {
            // CMake names the file from the unit's folder and writes its
            // words on the indented lines below.
            let words: Vec<&str> = lines[index + 1..]
                .iter()
                .take_while(|line| line.is_empty() || line.starts_with(' '))
                .map(|line| line.trim())
                .filter(|line| !line.is_empty())
                .collect();
            let message = format!(
                "CMake cannot configure the tests ({}): {}",
                &error["command"],
                words.join(" ")
            );
            found.push(place(paths, &error, message));
        }
    }
    found
}

/// The finding of a test that failed, from what it printed: the first report
/// of a sanitizer it holds, at the place the report names; else that the test
/// fails, with `CTest`'s word for how.
#[must_use]
pub fn test_finding(paths: &Paths, name: &str, how: &str, printed: &str) -> Read {
    for line in printed.lines() {
        if let Some(report) = captures(&UNDEFINED, line) {
            let message = format!(
                "the test '{name}' fails: UndefinedBehaviorSanitizer: {}",
                &report["message"]
            );
            return place(paths, &report, message);
        }
        if let Some(report) = captures(&LEAK, line) {
            let message = format!(
                "the test '{name}' fails: LeakSanitizer: {}",
                &report["leaked"]
            );
            // The place is the first frame of the report that lies in the
            // repository: where the memory that leaks was taken.
            let frame = printed
                .lines()
                .filter_map(|line| captures(&FRAME, line))
                .map(|frame| place(paths, &frame, message.clone()))
                .find(|read| read.place.is_some());
            return frame.unwrap_or(Read {
                place: None,
                message,
            });
        }
        if let Some(report) = captures(&SUMMARY, line) {
            let message = format!(
                "the test '{name}' fails: {}: {}",
                &report["sanitizer"], &report["kind"]
            );
            return place(paths, &report, message);
        }
    }
    Read {
        place: None,
        message: format!("the test '{name}' fails ({how}); its output stands in the log"),
    }
}

/// Whether the compiler refused the option of LLVM the check sets for the
/// coverage ([`SYSTEM_HEADERS`]): it names it as one it does not know.
#[must_use]
pub fn refuses_option(printed: &str) -> bool {
    printed
        .lines()
        .any(|line| line.contains(SYSTEM_HEADERS) && line.to_lowercase().contains("unknown"))
}

/// Writes the findings read off what a program printed.
fn write(session: &mut Session<'_, '_, '_>, found: &[Read]) {
    for read in found {
        match &read.place {
            Some(place) => session.log.error(
                Some(&place.file),
                Some((&place.line, place.column.as_deref())),
                &read.message,
            ),
            None => session.log.error(None, None, &read.message),
        }
    }
}

/// Runs a program to its end, its output in the log as it comes and kept:
/// whether it succeeded, and what it printed.
fn logged(
    session: &mut Session<'_, '_, '_>,
    command: std::process::Command,
    what: &str,
) -> (bool, String) {
    let ran = session.capture(command, what);
    session.log.lines(&ran.text);
    (ran.success, ran.text)
}

/// Configures and builds the tests: whether both succeeded.
pub(super) fn build(session: &mut Session<'_, '_, '_>, paths: &Paths, programs: &Programs) -> bool {
    let cmake = &programs.cmake;
    let mut configure = super::command(&cmake.executable, &paths.root, &cmake.search_path);
    let flags: Vec<OsString> = vec![
        "-S".into(),
        paths.dir.clone().into(),
        "-B".into(),
        paths.build().into(),
        "-G".into(),
        "Ninja".into(),
        prefixed("-DCMAKE_MAKE_PROGRAM=", &programs.ninja),
        prefixed("-DCMAKE_C_COMPILER=", &programs.clang),
        prefixed("-DCMAKE_CXX_COMPILER=", &programs.clangxx),
        format!("-DCMAKE_C_FLAGS={FLAGS}").into(),
        format!("-DCMAKE_CXX_FLAGS={FLAGS}").into(),
        "-DCMAKE_BUILD_TYPE=Debug".into(),
        "-Wno-unused-cli".into(),
    ];
    configure.args(&flags);
    session.log.line(&format!(
        "> cmake {}",
        flags
            .iter()
            .map(|flag| flag.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    ));
    let (configured, printed) = logged(session, configure, "cmake");
    if !configured {
        failed(session, paths, &printed, "CMake cannot configure the tests");
        return false;
    }
    let mut make = super::command(&cmake.executable, &paths.root, &cmake.search_path);
    make.arg("--build").arg(paths.build());
    session
        .log
        .line(&format!("> cmake --build {}", paths.build().display()));
    let (built, printed) = logged(session, make, "cmake");
    if !built {
        failed(session, paths, &printed, "the build fails");
    }
    built
}

/// The findings of a configuration or a build that failed; one that names
/// no place where it printed none.
fn failed(session: &mut Session<'_, '_, '_>, paths: &Paths, printed: &str, what: &str) {
    if refuses_option(printed) {
        session.log.error(
            None,
            None,
            &format!(
                "this Clang does not know the option {SYSTEM_HEADERS}, which the check hands it so \
                 that the code of a macro of a system header, such as assert, counts for that \
                 header and not for the unit; no unit can be built for the check with it, and \
                 the check has to change with Clang; the compiler's words stand in the log"
            ),
        );
    }
    let found = build_findings(paths, printed);
    if found.is_empty() {
        session
            .log
            .error(None, None, &format!("{what}; its output stands in the log"));
    }
    write(session, &found);
}

/// The tests `CTest` registers, as `ctest --show-only=json-v1` writes them.
#[derive(Debug, Deserialize)]
pub struct Listed {
    /// Each test.
    pub tests: Vec<ListedTest>,
}

/// One test `CTest` registers.
#[derive(Debug, Deserialize)]
pub struct ListedTest {
    /// Its name.
    pub name: String,
    /// The command it runs, the program first; empty for a test whose
    /// program `CTest` does not find.
    #[serde(default)]
    pub command: Vec<String>,
}

/// The tests `CTest` registers, or [`None`] after a finding where it registers
/// none or cannot say.
pub(super) fn listed(
    session: &mut Session<'_, '_, '_>,
    paths: &Paths,
    programs: &Programs,
) -> Option<Listed> {
    let mut asked = super::command(&programs.ctest, &paths.root, &programs.cmake.search_path);
    asked
        .arg("--test-dir")
        .arg(paths.build())
        .arg("--show-only=json-v1");
    let output = session.output(asked, "ctest")?;
    session.log.lines(&String::from_utf8_lossy(&output.stderr));
    let read = output
        .status
        .success()
        .then(|| serde_json::from_slice::<Listed>(&output.stdout).ok())
        .flatten();
    let Some(listed) = read else {
        session.log.error(
            None,
            None,
            &format!(
                "CTest cannot list the tests of '{}' ({}); its message stands in the log",
                paths.unit,
                super::super::ended(output.status)
            ),
        );
        return None;
    };
    if listed.tests.is_empty() {
        session.log.error(
            Some(&paths.lists()),
            None,
            &format!(
                "'{}' registers no test with CTest, so nothing of it is tested; register its \
                 tests with enable_testing and add_test",
                paths.unit
            ),
        );
        return None;
    }
    for test in &listed.tests {
        session.log.line(&format!("Test: {}", test.name));
    }
    Some(listed)
}

/// Runs every test, each writing its profile into the folder of the
/// profiles: whether every one passed.
pub(super) fn run(session: &mut Session<'_, '_, '_>, paths: &Paths, programs: &Programs) -> bool {
    let report = paths.temp.join("ctest.xml");
    let mut tests = super::command(&programs.ctest, &paths.root, &programs.cmake.search_path);
    tests
        .arg("--test-dir")
        .arg(paths.build())
        .arg("--output-on-failure")
        .arg(prefixed("--output-junit=", &report))
        .env("LLVM_PROFILE_FILE", paths.profiles().join("%p-%m.profraw"));
    if let Some(symbolizer) = &programs.symbolizer {
        tests.env("ASAN_SYMBOLIZER_PATH", symbolizer);
    }
    let passed = stream(session, tests, "ctest");
    let found: Vec<Read> = match fs::read_to_string(&report) {
        Ok(text) => match failures(&text) {
            Ok(failed) => failed
                .iter()
                .map(|(name, how, printed)| test_finding(paths, name, how, printed))
                .collect(),
            Err(error) => {
                session.log.error(
                    None,
                    None,
                    &format!("the report of CTest does not read: {error}"),
                );
                return false;
            }
        },
        Err(error) => {
            session.log.error(
                None,
                None,
                &format!("CTest wrote no report of the tests: {error}"),
            );
            return false;
        }
    };
    if !passed && found.is_empty() {
        session.log.error(
            None,
            None,
            "CTest fails without naming a test that failed; its output stands in the log",
        );
    }
    write(session, &found);
    passed && found.is_empty()
}

/// The tests `CTest`'s `JUnit` report names as failed or not run, each with
/// `CTest`'s word for how and what it printed.
///
/// # Errors
///
/// Where the report is no XML.
pub fn failures(report: &str) -> Result<Vec<(String, String, String)>, String> {
    let document = roxmltree::Document::parse(report).map_err(|error| error.to_string())?;
    Ok(document
        .descendants()
        .filter(|node| node.has_tag_name("testcase"))
        .filter(|case| matches!(case.attribute("status"), Some("fail" | "notrun")))
        .map(|case| {
            let child = |name: &str| case.children().find(|node| node.has_tag_name(name));
            let how = child("failure")
                .and_then(|failure| failure.attribute("message"))
                .unwrap_or("not run")
                .to_owned();
            let printed = child("system-out")
                .and_then(|out| out.text())
                .unwrap_or_default()
                .to_owned();
            (
                case.attribute("name").unwrap_or_default().to_owned(),
                how,
                printed,
            )
        })
        .collect())
}
