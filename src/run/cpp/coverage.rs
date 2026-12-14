//! The coverage step of the C and C++ check: every line, region and function
//! of every file of the unit that the coverage report names is covered, and
//! every source file of the list is named.
//!
//! Each test wrote the profile of its run into the check's folder. The tool
//! merges them with `llvm-profdata` and has `llvm-cov export` write the report
//! of the programs `CTest` starts, as JSON, which it reads itself.
//!
//! A region counts for the file it lies in. The tool counts every measure from
//! the regions of each function the report names, each by the file the report
//! gives it, and never from the report's summary of a file, which counts the
//! code of a macro where the macro is expanded. Clang lays the code of a macro
//! into the file that defines it only with the flag `-system-headers-coverage`
//! for a macro of a system header, which the check sets (see
//! [`super::FLAGS`]). So the branch of `assert` that a passing test never takes
//! lies in a header of the system and is not counted, while a macro the unit
//! defines itself is. A region of code counts; an expansion of a macro and a
//! gap between two regions do not. A line counts where a region of code covers
//! it, and is covered where a region that starts on it ran, or where none
//! starts on it and the innermost region around it ran, as `llvm-cov` counts
//! a line. A function counts for the file its first region lies in.
//!
//! Counted is every file of the list: a file outside the unit, such as a header
//! of the system or a dependency fetched into the build folder, is not, and
//! neither is one an `[[exclude]]` entry takes out, such as a test framework
//! kept in the unit. A file whose lines, regions or functions are not all
//! covered is a finding at the first region no test ran. A source file of the
//! list (`.c`, `.cc`, `.cpp`, `.cxx`) the report does not name is a finding at
//! the file: no test builds it, so nothing of it was measured. A header counts
//! only where the report names it.
//!
//! A unit whose `CMakeLists.txt` drops the flags the tool set gets no profile,
//! and so fails here.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::super::Session;
use super::tests::Listed;
use super::{Paths, Programs, is_source, prefixed};

/// The report `llvm-cov export` writes, as far as the check reads it.
#[derive(Debug, Deserialize)]
pub struct Report {
    /// One entry for the programs the report is of.
    pub data: Vec<Data>,
}

/// What the report holds for the programs.
#[derive(Debug, Deserialize)]
pub struct Data {
    /// Every file the report names.
    pub files: Vec<File>,
    /// Every function, with its regions.
    #[serde(default)]
    pub functions: Vec<Function>,
}

/// A file the report names.
#[derive(Debug, Deserialize)]
pub struct File {
    /// Its path, as the compiler was handed it.
    pub filename: String,
}

/// A function the report names.
#[derive(Debug, Deserialize)]
pub struct Function {
    /// Its name, which the file it lies in leads for a function of one file.
    pub name: String,
    /// How often it ran.
    pub count: u64,
    /// The files its regions lie in.
    pub filenames: Vec<String>,
    /// Its regions: the line and column where each starts and ends, how often
    /// it ran, the file it lies in, the file it expands, and its kind.
    pub regions: Vec<[u64; 8]>,
}

/// The kind of a region that holds code, as `llvm-cov export` writes it; an
/// expansion of a macro, a part left out by the preprocessor and a gap
/// between two regions are of other kinds.
const CODE: u64 = 0;

/// Where a region starts and ends: line and column of each.
type Span = (u64, u64, u64, u64);

/// What the regions of the report say of one file.
#[derive(Debug, Default)]
struct Tally {
    /// Each region of code, with how often it ran: the most of any program
    /// the report holds it for.
    regions: BTreeMap<Span, u64>,
    /// Each function, by its name, with how often it ran.
    functions: BTreeMap<String, u64>,
}

impl Tally {
    /// How many lines there are and how many are covered.
    fn lines(&self) -> (u64, u64) {
        let lines: BTreeSet<u64> = self
            .regions
            .keys()
            .flat_map(|(start, _, end, _)| *start..=*end)
            .collect();
        let mut covered = 0;
        for line in &lines {
            let starting: Vec<u64> = self
                .regions
                .iter()
                .filter(|((start, ..), _)| start == line)
                .map(|(_, count)| *count)
                .collect();
            let ran = if starting.is_empty() {
                self.regions
                    .iter()
                    .filter(|((start, _, end, _), _)| start < line && end >= line)
                    .max_by_key(|((start, column, ..), _)| (*start, *column))
                    .is_some_and(|(_, count)| *count > 0)
            } else {
                starting.iter().any(|count| *count > 0)
            };
            covered += u64::from(ran);
        }
        (covered, u64::try_from(lines.len()).unwrap_or(u64::MAX))
    }

    /// How many regions there are and how many are covered.
    fn regions(&self) -> (u64, u64) {
        counted(self.regions.values())
    }

    /// How many functions there are and how many are covered.
    fn functions(&self) -> (u64, u64) {
        counted(self.functions.values())
    }

    /// The first region no test ran: its line and column.
    fn first(&self) -> Option<(u64, u64)> {
        self.regions
            .iter()
            .find(|(_, count)| **count == 0)
            .map(|((line, column, ..), _)| (*line, *column))
    }
}

/// How many of these counts there are, and how many are not 0: as covered and
/// all.
fn counted<'c>(counts: impl Iterator<Item = &'c u64>) -> (u64, u64) {
    counts.fold((0, 0), |(covered, all), count| {
        (covered + u64::from(*count > 0), all + 1)
    })
}

/// Raises the count kept under `key` to `count`, where it is more.
fn most<K: Ord>(map: &mut BTreeMap<K, u64>, key: K, count: u64) {
    let kept = map.entry(key).or_insert(0);
    *kept = (*kept).max(count);
}

/// What the coverage of one counted file comes to: a finding where something
/// of it is not covered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uncovered {
    /// The file, from the repository root.
    pub file: String,
    /// The first region no test ran, its line and column, where the report
    /// names one.
    pub first: Option<(u64, u64)>,
    /// What is covered, in words.
    pub message: String,
}

/// The findings of a report: each counted file that is not covered whole,
/// and each source file of `files` the report does not name. `inside` turns
/// a path the report names into a path from the repository root, where it
/// lies in the repository.
#[must_use]
pub fn judged(
    report: &Report,
    files: &[String],
    inside: &dyn Fn(&str) -> Option<String>,
) -> Vec<Uncovered> {
    let listed: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    let counted = |named: &str| inside(named).filter(|path| listed.contains(path.as_str()));
    let mut named = BTreeSet::new();
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    for data in &report.data {
        named.extend(data.files.iter().filter_map(|file| counted(&file.filename)));
        for function in &data.functions {
            let file_of = |id: u64| {
                usize::try_from(id)
                    .ok()
                    .and_then(|id| function.filenames.get(id))
                    .and_then(|name| counted(name))
            };
            if let Some(file) = function
                .regions
                .first()
                .and_then(|region| file_of(region[5]))
            {
                let tally = tallies.entry(file).or_default();
                most(&mut tally.functions, function.name.clone(), function.count);
            }
            for region in &function.regions {
                let [start, column, end, last, count, id, _, kind] = *region;
                if kind != CODE {
                    continue;
                }
                if let Some(file) = file_of(id) {
                    let tally = tallies.entry(file).or_default();
                    most(&mut tally.regions, (start, column, end, last), count);
                }
            }
        }
    }
    named.extend(tallies.keys().cloned());
    let mut found = Vec::new();
    for (file, tally) in &tallies {
        let (lines, regions, functions) = (tally.lines(), tally.regions(), tally.functions());
        if lines.0 == lines.1 && regions.0 == regions.1 && functions.0 == functions.1 {
            continue;
        }
        found.push(Uncovered {
            file: file.clone(),
            first: tally.first(),
            message: format!(
                "not covered by the tests: {} of {} lines, {} of {} regions and {} of {} \
                 functions",
                lines.0, lines.1, regions.0, regions.1, functions.0, functions.1
            ),
        });
    }
    for file in files {
        if is_source(file) && !named.contains(file) {
            found.push(Uncovered {
                file: file.clone(),
                first: None,
                message: "no test builds it, so nothing of it was measured: build it into a \
                          test, or take it out with an [[exclude]] entry and its reason where it \
                          builds only for the device"
                    .to_owned(),
            });
        }
    }
    found
}

/// The programs `CTest` starts that `CMake` built: the first word of each test's
/// command where it lies in the build folder, each once.
#[must_use]
pub fn objects(listed: &Listed, build: &Path) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    listed
        .tests
        .iter()
        .filter_map(|test| test.command.first())
        .map(PathBuf::from)
        .filter(|program| program.starts_with(build) && program.is_file())
        .filter(|program| seen.insert(program.clone()))
        .collect()
}

/// The step: whether every counted file is covered and every source file
/// named.
pub(super) fn check(
    session: &mut Session<'_, '_, '_>,
    paths: &Paths,
    programs: &Programs,
    listed: &Listed,
) -> bool {
    let profiles: Vec<PathBuf> = std::fs::read_dir(paths.profiles())
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ending| ending == "profraw"))
                .collect()
        })
        .unwrap_or_default();
    let objects = objects(listed, &paths.build());
    if profiles.is_empty() || objects.is_empty() {
        session.log.error(
            Some(&paths.lists()),
            None,
            "no test wrote a profile of its run, so nothing was measured: a test writes one \
             when it ends without a crash, and only when it is built with the flags the check \
             sets in CMAKE_C_FLAGS and CMAKE_CXX_FLAGS, which the CMakeLists.txt must keep",
        );
        return false;
    }
    let merged = paths.temp.join("tests.profdata");
    let mut merge = super::command(
        &programs.profdata,
        &paths.root,
        &session.context.env.search_path,
    );
    merge
        .args(["merge", "-sparse"])
        .arg(prefixed("-o=", &merged))
        .args(&profiles);
    let Some(output) = session.output(merge, "llvm-profdata") else {
        return false;
    };
    session.log.lines(&String::from_utf8_lossy(&output.stderr));
    if !output.status.success() {
        session.log.error(
            None,
            None,
            "llvm-profdata cannot merge the profiles of the tests; its message stands in the log",
        );
        return false;
    }
    let mut export = super::command(&programs.cov, &paths.root, &session.context.env.search_path);
    export
        .args(["export", "-format=text"])
        .arg(prefixed("-instr-profile=", &merged));
    for (index, object) in objects.iter().enumerate() {
        if index > 0 {
            export.arg("-object");
        }
        export.arg(object);
    }
    let Some(output) = session.output(export, "llvm-cov") else {
        return false;
    };
    session.log.lines(&String::from_utf8_lossy(&output.stderr));
    let report = output
        .status
        .success()
        .then(|| serde_json::from_slice::<Report>(&output.stdout).ok())
        .flatten();
    let Some(report) = report else {
        session.log.error(
            None,
            None,
            "llvm-cov cannot write the report of the coverage; its message stands in the log",
        );
        return false;
    };
    let found = judged(&report, &session.files, &|named| paths.in_repository(named));
    for uncovered in &found {
        let line = uncovered.first.map(|(line, _)| line.to_string());
        let column = uncovered.first.map(|(_, column)| column.to_string());
        session.log.error(
            Some(&uncovered.file),
            line.as_deref().map(|line| (line, column.as_deref())),
            &uncovered.message,
        );
    }
    let counted = session.files.len();
    session.log.line(&format!(
        "{} of {counted} file(s) of the unit fall short.",
        found.len()
    ));
    found.is_empty()
}
