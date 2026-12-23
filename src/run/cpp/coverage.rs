//! The coverage step of the C and C++ check: every line, region and function
//! of every file of the unit that the coverage report names is covered, and
//! every source file of the list is named.
//!
//! Each test wrote the profile of its run into the check's folder. The tool
//! reads the programs `CTest` starts one by one: it merges the profiles of one
//! program with `llvm-profdata`, has `llvm-cov export` write the report of that
//! program, as JSON, and adds up the reports itself, place by place. Several
//! programs in one report would not count right, since `llvm-cov` finds the
//! counts of a function by its name and the shape of its code alone: a helper
//! no test ran counts as run where another program ran one of the same name and
//! shape, a source built twice with different definitions is read once, and a
//! function of a header one program calls and another only includes is dropped
//! with the warning that its data is mismatched. A report of one program with
//! its own profiles that still gives that warning is a finding.
//!
//! A profile belongs to the program that holds the build ID the profile names.
//! One that names none, as on macOS, or that of no program of the tests, as
//! from a program a test started, may be of any of them: each program is read
//! with those once more, and what ran in either reading ran. A function whose
//! data does not fit in that second reading ran in none of those profiles, so
//! its warning there says nothing.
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
//! a line. A function counts for the file its first region lies in, and is
//! one function by where that region starts: the records of a `static inline`
//! function in a header, one for each unit that includes it, are one, covered
//! when any of them ran. Clang writes a function a unit includes and never
//! uses as its body alone, so a record of one region that is the body in
//! another record, as of a constructor with initialisers, is that function.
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
//! The programs measured are the ones the tests name first in their command,
//! where `CMake` built them: a test started through another program, and code
//! built only into a shared library, are not measured, and the findings say
//! so. A unit whose `CMakeLists.txt` drops the flags the tool set gets no
//! profile, and so fails here.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use regex::bytes::Regex;
use serde::Deserialize;

use super::super::Session;
use super::tests::Listed;
use super::{Paths, Programs, is_source, prefixed};

/// The report `llvm-cov export` writes, as far as the check reads it.
#[derive(Debug, Deserialize)]
pub struct Report {
    /// One entry for each reading of a program.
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
    /// Each function, by where its first region starts, with how often it
    /// ran: the records of one function compiled into several programs, or
    /// into several units of one, as a `static inline` one in a header is,
    /// are one function, as llvm-cov groups them, covered when any of them
    /// ran.
    functions: BTreeMap<(u64, u64), u64>,
    /// Each region after the first of a function, with where that function
    /// starts.
    inner: BTreeMap<Span, (u64, u64)>,
    /// Each function of one region, with how often it ran.
    single: Vec<(Span, u64)>,
}

impl Tally {
    /// Counts the functions of one region, each as the function it is the body
    /// of, where another record holds it as one.
    fn settle(&mut self) {
        for (span, count) in std::mem::take(&mut self.single) {
            let start = self.inner.get(&span).copied().unwrap_or((span.0, span.1));
            most(&mut self.functions, start, count);
        }
    }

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

/// Where a region of the report starts and ends.
fn span(region: &[u64; 8]) -> Span {
    (region[0], region[1], region[2], region[3])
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
            if let Some((file, first)) = function
                .regions
                .first()
                .and_then(|first| file_of(first[5]).map(|file| (file, first)))
            {
                let tally = tallies.entry(file).or_default();
                let start = (first[0], first[1]);
                if let [only] = function.regions.as_slice() {
                    tally.single.push((span(only), function.count));
                } else {
                    most(&mut tally.functions, start, function.count);
                    for region in function
                        .regions
                        .iter()
                        .filter(|region| region[5] == first[5] && (region[0], region[1]) != start)
                    {
                        tally.inner.insert(span(region), start);
                    }
                }
            }
            for region in &function.regions {
                let [.., count, id, _, kind] = *region;
                if kind != CODE {
                    continue;
                }
                if let Some(file) = file_of(id) {
                    let tally = tallies.entry(file).or_default();
                    most(&mut tally.regions, span(region), count);
                }
            }
        }
    }
    named.extend(tallies.keys().cloned());
    tallies.values_mut().for_each(Tally::settle);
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
                          test program, or take it out with an [[exclude]] entry and its reason \
                          where it builds only for the device; code built only into a shared \
                          library is not measured, so build it into the test programs as a \
                          static library"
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
    if profiles.is_empty() {
        session.log.error(
            Some(&paths.lists()),
            None,
            "no test wrote a profile of its run, so nothing was measured: a test writes one \
             when it ends without a crash, and only when it is built with the flags the check \
             sets in CMAKE_C_FLAGS and CMAKE_CXX_FLAGS, which the CMakeLists.txt must keep",
        );
        return false;
    }
    if objects.is_empty() {
        session.log.error(
            Some(&paths.lists()),
            None,
            "the tests wrote profiles, and no test starts a program CMake built: the check \
             measures the programs the tests name first in their command, and a test started \
             through another program, such as `cmake -E env` or a script, names none of them; \
             register each test with its own program first (add_test(NAME … COMMAND <target>))",
        );
        return false;
    }
    let Some((reports, whole)) = read(session, paths, programs, &profiles, &objects) else {
        return false;
    };
    let report = Report { data: reports };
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
    whole && found.is_empty()
}

/// The build IDs `llvm-profdata show --binary-ids` prints for a profile, each
/// as its bytes.
#[must_use]
pub fn build_ids(printed: &str) -> Vec<Vec<u8>> {
    printed
        .lines()
        .skip_while(|line| !line.starts_with("Binary IDs:"))
        .skip(1)
        .map_while(|line| {
            let digits = line.trim().as_bytes().chunks(2);
            digits
                .map(|pair| {
                    let pair = std::str::from_utf8(pair).ok()?;
                    u8::from_str_radix(pair, 16).ok()
                })
                .collect::<Option<Vec<u8>>>()
                .filter(|id| !id.is_empty())
        })
        .collect()
}

/// Which of the programs hold one of these build IDs.
#[must_use]
pub fn holders(ids: &[Vec<u8>], programs: &[Vec<u8>]) -> Vec<usize> {
    let mut found = BTreeSet::new();
    for id in ids {
        let bytes = id.iter().fold(String::new(), |mut pattern, byte| {
            let _ = write!(pattern, "\\x{byte:02x}");
            pattern
        });
        let pattern = Regex::new(&format!("(?s-u:{bytes})")).ok();
        found.extend((0..programs.len()).filter(|index| {
            pattern
                .as_ref()
                .is_some_and(|pattern| pattern.is_match(&programs[*index]))
        }));
    }
    found.into_iter().collect()
}

/// What `llvm-cov` prints of functions whose profile does not fit the code of
/// the program: `warning: 2 functions have mismatched data`.
const MISMATCHED: &str = "mismatched data";

/// What `llvm-cov` prints for a program built without the flags of the
/// coverage.
const UNMEASURED: &str = "no coverage data found";

/// A profile in LLVM's text form that says of no function that it ran: a
/// program that left no profile of its own is read with it.
const NOTHING: &str = "nothing\n0\n1\n0\n";

/// Reads every program with the profiles that are its own, and again with
/// those that name none of the programs: what the reports hold, and whether
/// the data of every program fits it; [`None`] after a finding where a report
/// cannot be made.
fn read(
    session: &mut Session<'_, '_, '_>,
    paths: &Paths,
    programs: &Programs,
    profiles: &[PathBuf],
    objects: &[PathBuf],
) -> Option<(Vec<Data>, bool)> {
    let contents: Vec<Vec<u8>> = objects
        .iter()
        .map(|object| std::fs::read(object).unwrap_or_default())
        .collect();
    let mut own: Vec<Vec<PathBuf>> = vec![Vec::new(); objects.len()];
    let mut open = Vec::new();
    for profile in profiles {
        let mut show = super::command(
            &programs.profdata,
            &paths.root,
            &session.context.env.search_path,
        );
        show.args(["show", "--binary-ids"]).arg(profile);
        let output = session.output(show, "llvm-profdata")?;
        let ids = build_ids(&String::from_utf8_lossy(&output.stdout));
        let holders = holders(&ids, &contents);
        if holders.is_empty() {
            open.push(profile.clone());
        }
        for index in holders {
            own[index].push(profile.clone());
        }
    }
    if !open.is_empty() {
        session.log.line(&format!(
            "{} profile(s) name no program of the tests by its build ID and count for every \
             program.",
            open.len()
        ));
    }
    let nothing = paths.temp.join("nothing.proftext");
    // Where it cannot be written, merging it fails with its finding.
    let _ = std::fs::write(&nothing, NOTHING);
    let shared = if open.is_empty() {
        None
    } else {
        Some(merge(session, paths, programs, "shared", &open)?)
    };
    let mut reports = Vec::new();
    let mut whole = true;
    let mut measured = false;
    for (index, object) in objects.iter().enumerate() {
        if own[index].is_empty() {
            own[index].push(nothing.clone());
        }
        let merged = merge(session, paths, programs, &index.to_string(), &own[index])?;
        let reading = export(session, paths, programs, &merged, object)?;
        let Some(report) = reading.report else {
            continue;
        };
        measured = true;
        reports.extend(report.data);
        if reading.mismatched {
            whole = false;
            let shown = object.strip_prefix(paths.build()).unwrap_or(object);
            session.log.error(
                None,
                None,
                &format!(
                    "llvm-cov cannot match the profile of the test program '{}' to its code and \
                     leaves out functions of it, so its coverage is not known: the profile of \
                     another program does that where the unit gives both the same build ID \
                     (--build-id=0x…), so leave the build ID to the linker; the words of \
                     llvm-cov stand in the log",
                    shown.display()
                ),
            );
        }
        if let Some(shared) = &shared {
            let reading = export(session, paths, programs, shared, object)?;
            reports.extend(reading.report.into_iter().flat_map(|report| report.data));
        }
    }
    if !measured {
        unreported(session);
        return None;
    }
    Some((reports, whole))
}

/// Merges these profiles into one: where it lies, or [`None`] after a finding.
fn merge(
    session: &mut Session<'_, '_, '_>,
    paths: &Paths,
    programs: &Programs,
    name: &str,
    profiles: &[PathBuf],
) -> Option<PathBuf> {
    let merged = paths.temp.join(format!("tests-{name}.profdata"));
    let mut merge = super::command(
        &programs.profdata,
        &paths.root,
        &session.context.env.search_path,
    );
    merge
        .args(["merge", "-sparse"])
        .arg(prefixed("-o=", &merged))
        .args(profiles);
    let output = session.output(merge, "llvm-profdata")?;
    session.log.lines(&String::from_utf8_lossy(&output.stderr));
    if !output.status.success() {
        session.log.error(
            None,
            None,
            "llvm-profdata cannot merge the profiles of the tests; its message stands in the log",
        );
        return None;
    }
    Some(merged)
}

/// What `llvm-cov` says of one program with one merged profile.
struct Reading {
    /// The report; none for a program built without the flags of the coverage.
    report: Option<Report>,
    /// Whether it left out functions whose profile does not fit their code.
    mismatched: bool,
}

/// Reads one program with one merged profile, or [`None`] after a finding
/// where there is no report.
fn export(
    session: &mut Session<'_, '_, '_>,
    paths: &Paths,
    programs: &Programs,
    merged: &Path,
    object: &Path,
) -> Option<Reading> {
    let mut export = super::command(&programs.cov, &paths.root, &session.context.env.search_path);
    export
        .args(["export", "-format=text"])
        .arg(prefixed("-instr-profile=", merged))
        .arg(object);
    let output = session.output(export, "llvm-cov")?;
    let printed = String::from_utf8_lossy(&output.stderr);
    session.log.lines(&printed);
    let mismatched = printed.contains(MISMATCHED);
    let report = if output.status.success() {
        serde_json::from_slice::<Report>(&output.stdout).ok()
    } else if printed.contains(UNMEASURED) {
        return Some(Reading {
            report: None,
            mismatched,
        });
    } else {
        None
    };
    if report.is_none() {
        unreported(session);
        return None;
    }
    Some(Reading { report, mismatched })
}

/// The finding that there is no report of the coverage.
fn unreported(session: &mut Session<'_, '_, '_>) {
    session.log.error(
        None,
        None,
        "llvm-cov cannot write the report of the coverage; its message stands in the log",
    );
}
