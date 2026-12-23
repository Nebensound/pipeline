//! The C and C++ check over one unit: every C and C++ file of the unit is
//! formatted the way clang-format writes it, and the unit's tests, built with
//! `CMake` and run with `CTest` under `AddressSanitizer` and
//! `UndefinedBehaviorSanitizer`, pass with every line, region and function
//! covered.
//!
//! Like the Rust and the Python check it runs code of the repository. A unit
//! builds its tests in one way: `CMake`, with a `CMakeLists.txt` at the unit's
//! path that registers its tests with `CTest`. clang-format, `CMake`, with the
//! `CTest` beside it, and Ninja are the programs the register pins for the
//! check, found as for every other check. The compiler is Clang from the
//! computer, `clang` and `clang++` on the `PATH`, on GitHub Actions from the
//! runner image, as Docker is for the image build; `llvm-profdata` and
//! `llvm-cov` are taken only from the folder that Clang lies in, as Clang
//! names it when it prints its version (`InstalledDir`), and a Clang without
//! them there fails the check.
//!
//! The steps run in this order, each in a group of the log, and each runs even
//! when one before it failed, so that one run reports every finding; the tests
//! need the build, and the coverage needs the tests registered:
//!
//! 1. Find the programs.
//! 2. Every file of the list is formatted the way clang-format writes it, and
//!    every stretch switched off in a file carries its allowance
//!    ([`mod@format`]).
//! 3. The unit's `CMakeLists.txt` configures and builds, into a folder outside
//!    the repository, with the flags the tool sets ([`mod@tests`]).
//! 4. `CTest` runs the tests it registers, each a finding when it fails
//!    ([`mod@tests`]).
//! 5. Every line, region and function of every file of the unit the coverage
//!    report names is covered, each region counted for the file it lies in,
//!    and every source file of the list is named ([`coverage`]). That rests
//!    on an option of LLVM outside Clang's documented interface, which the
//!    check sets ([`FLAGS`]).
//!
//! The files are those `files` names for the check and the unit: a file an
//! `[[exclude]]` entry takes out is neither formatted nor counted, and it does
//! not fail for being built by no test. That is the way for a file that only
//! builds for the device.
//!
//! Every program the check starts for the build and the tests runs without
//! the variables of the computer that would change how the unit is built or
//! how its tests run ([`REMOVED`], [`REMOVED_PREFIXES`]), and without those a
//! step of the workflow hands the tool ([`workflow::handed_in`]). Settings that
//! come as files still apply, and the check does not hunt them down, such as
//! `CMake`'s package registry in the user's folder. A hosted
//! runner has none, so they are ways a run on a developer's computer can
//! differ from the gate's, whose result is the one that counts.

pub mod coverage;
pub mod format;
pub mod tests;

use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use super::rust::{step, stream};
use super::{Session, Tool};
use crate::report::shown;
use crate::setup::find;
use crate::workflow;

/// The flags the check builds every C and C++ file with: both sanitizers,
/// which end the test at their first report, and source-based coverage.
/// `CMake` hands them to the compiler and to the linker alike.
///
/// [`SYSTEM_HEADERS`] comes with the coverage: without it, Clang counts the
/// code of a macro a header of the system defines where the macro is
/// expanded, so that the branch of `assert` a passing test never takes would
/// count against the unit's own file ([`coverage`]). The option is no part
/// of Clang's documented interface, an option of LLVM's code generation that
/// Clang hands on (`-mllvm`). A Clang that no longer knows it builds no unit
/// at all, and the check says why ([`tests`]); the passing case of the check
/// whose test calls `assert` is what shows, in every run of the gate, that it
/// still does what the check relies on.
///
/// `-funique-internal-linkage-names` adds the source's path to the name of a
/// `static` function, which else holds the file's name without its folder:
/// two sources of the same file name in one program would share the record
/// of a function they both name, and `llvm-cov` would read one of the two.
pub const FLAGS: &str = "-fsanitize=address,undefined -fno-sanitize-recover=all \
                         -fno-omit-frame-pointer -fprofile-instr-generate -fcoverage-mapping \
                         -funique-internal-linkage-names -mllvm -system-headers-coverage";

/// The option of LLVM that lays the code of a macro of a system header into
/// that header, as [`FLAGS`] sets it.
pub const SYSTEM_HEADERS: &str = "-system-headers-coverage";

/// The variables no program of the build and the tests inherits: each would
/// choose the compiler, add flags, change what Clang finds or how it is
/// started, or change how a sanitizer or the coverage runtime acts. Clang's
/// own are those its documentation names (`CPATH`, the four `*_INCLUDE_PATH`,
/// `MACOSX_DEPLOYMENT_TARGET`, and `CCC_OVERRIDE_OPTIONS`, which edits its
/// command line), and `LIBRARY_PATH` and `COMPILER_PATH`, which its driver
/// reads as GCC does.
pub const REMOVED: &[&str] = &[
    "CC",
    "CXX",
    "CFLAGS",
    "CXXFLAGS",
    "CPPFLAGS",
    "LDFLAGS",
    "LLVM_PROFILE_FILE",
    "CCC_OVERRIDE_OPTIONS",
    "CPATH",
    "C_INCLUDE_PATH",
    "CPLUS_INCLUDE_PATH",
    "OBJC_INCLUDE_PATH",
    "OBJCPLUS_INCLUDE_PATH",
    "MACOSX_DEPLOYMENT_TARGET",
    "LIBRARY_PATH",
    "COMPILER_PATH",
];

/// The beginnings of the names of the other variables no program of the build
/// and the tests inherits: `CMake`'s and `CTest`'s settings, and the options of the
/// sanitizers.
pub const REMOVED_PREFIXES: &[&str] = &["CMAKE_", "CTEST_", "ASAN_", "UBSAN_", "LSAN_"];

/// The extensions of a source file of C or C++: one that no test builds fails
/// at the file. A header is counted only where the coverage report names it.
pub const SOURCES: &[&str] = &["c", "cc", "cpp", "cxx"];

/// Where the check works: the unit, and its folder in the temporary directory.
pub struct Paths {
    /// The repository root, as an absolute path without links.
    pub root: PathBuf,
    /// The unit's folder, as an absolute path.
    pub dir: PathBuf,
    /// The unit, as the plan names it.
    pub unit: String,
    /// The check's folder in the temporary directory.
    pub temp: PathBuf,
}

impl Paths {
    /// The folder `CMake` builds into.
    #[must_use]
    pub fn build(&self) -> PathBuf {
        self.temp.join("build")
    }

    /// The folder the tests write their profiles into.
    #[must_use]
    pub fn profiles(&self) -> PathBuf {
        self.temp.join("profiles")
    }

    /// The unit's `CMakeLists.txt`, from the repository root.
    #[must_use]
    pub fn lists(&self) -> String {
        super::python::at(&self.unit, "CMakeLists.txt")
    }

    /// A path a program names, absolute or from the unit's folder, as a path
    /// from the repository root, where it names a file inside the
    /// repository; [`None`] otherwise. A compiler names a header by the way it
    /// was reached, `src/../include/a.h` as well, so the path is first
    /// normalised as text: each `..` takes the part before it away.
    #[must_use]
    pub fn in_repository(&self, named: &str) -> Option<String> {
        let path = Path::new(named);
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.dir.join(path)
        };
        let mut normal = PathBuf::new();
        for part in full.components() {
            // `components` drops a `.` inside a path already, and the path
            // is absolute, so only `..` is left to resolve.
            match part {
                Component::ParentDir => {
                    if !normal.pop() {
                        return None;
                    }
                }
                other => normal.push(other),
            }
        }
        let inside = normal.strip_prefix(&self.root).ok()?;
        let parts: Vec<String> = inside
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        normal.is_file().then(|| parts.join("/"))
    }
}

/// The programs of the check.
pub(super) struct Programs {
    /// clang-format, as the register pins it.
    clang_format: Tool,
    /// `CMake`, as the register pins it.
    cmake: Tool,
    /// The `CTest` beside it.
    ctest: PathBuf,
    /// Ninja, as the register pins it, which `CMake` starts.
    ninja: PathBuf,
    /// Clang from the computer, for C.
    clang: PathBuf,
    /// Clang from the computer, for C++.
    clangxx: PathBuf,
    /// The `llvm-profdata` of that Clang.
    profdata: PathBuf,
    /// The `llvm-cov` of that Clang.
    cov: PathBuf,
    /// The `llvm-symbolizer` of that Clang, where it has one: `AddressSanitizer`
    /// names the file and line of each frame of its report with it.
    symbolizer: Option<PathBuf>,
}

/// Runs the check; whether it found nothing.
pub(super) fn run(session: &mut Session<'_, '_, '_>) -> bool {
    let unit = session.unit.to_string();
    let configured = format::configuration(session);
    let Some(temp) = session.folder(|_| format::entries(&configured.0)) else {
        return false;
    };
    let paths = Paths {
        root: session.context.root.to_path_buf(),
        dir: if unit == "." {
            session.context.root.to_path_buf()
        } else {
            session.context.root.join(&unit)
        },
        unit,
        temp,
    };
    let Some(programs) = step(session, "Find clang-format, CMake, Ninja and Clang", |s| {
        programs(s)
    }) else {
        return false;
    };
    let mut passed = step(
        session,
        "Every C and C++ file is formatted the way clang-format writes it",
        |s| format::check(s, &paths, &programs, &configured).then_some(()),
    )
    .is_some();
    let lists = paths.lists();
    let has_lists = session
        .context
        .packages
        .tracked
        .iter()
        .any(|path| path.to_string() == lists);
    if !has_lists {
        session.log.error(
            None,
            None,
            &format!(
                "the C and C++ check builds the tests of '{}' with CMake, and the unit holds no \
                 CMakeLists.txt that Git tracks; write one there that registers the tests with \
                 CTest (enable_testing and add_test)",
                shown(&paths.unit)
            ),
        );
        return false;
    }
    let built = step(session, "The tests build", |s| {
        tests::build(s, &paths, &programs).then_some(())
    })
    .is_some();
    if !built {
        return false;
    }
    let Some(listed) = step(session, "CTest registers tests", |s| {
        tests::listed(s, &paths, &programs)
    }) else {
        return false;
    };
    passed &= step(session, "The tests pass", |s| {
        tests::run(s, &paths, &programs).then_some(())
    })
    .is_some();
    passed &= step(session, "Every line, region and function is covered", |s| {
        coverage::check(s, &paths, &programs, &listed).then_some(())
    })
    .is_some();
    passed
}

/// A command that starts `program` in `dir`, without the variables of
/// [`REMOVED`] and [`REMOVED_PREFIXES`] and those a step of the workflow hands
/// the tool, with nothing on its standard input.
#[must_use]
pub fn command(program: impl AsRef<OsStr>, dir: &Path, search: &OsStr) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(dir)
        .env_clear()
        .envs(std::env::vars_os().filter(|(name, _)| kept(name)))
        .env("PATH", search)
        .stdin(Stdio::null());
    command
}

/// Whether a variable of the computer reaches a program of the build and the
/// tests.
#[must_use]
pub fn kept(name: &OsStr) -> bool {
    let text = name.to_string_lossy();
    !workflow::handed_in(name)
        && !REMOVED.contains(&text.as_ref())
        && !REMOVED_PREFIXES
            .iter()
            .any(|prefix| text.starts_with(prefix))
}

/// clang-format, `CMake` and Ninja as the register pins them and `setup` finds
/// them, `CTest` beside `CMake`, Clang from the computer, and the tools of that
/// Clang that count the coverage.
fn programs(session: &mut Session<'_, '_, '_>) -> Option<Programs> {
    let clang_format = session.tool("clang-format", false);
    let cmake = session.tool("cmake", false);
    let ninja = session.tool("ninja", false);
    let search = session.context.env.search_path.clone();
    let windows = session.context.env.windows;
    let mut compiler = |name: &str| {
        let found = find::search(name, &search, windows);
        if found.is_none() {
            session.log.error(
                None,
                None,
                &format!(
                    "{name} is not on the computer: the C and C++ check builds the tests with \
                     Clang from the computer, which on GitHub Actions comes with the runner \
                     image; install Clang"
                ),
            );
        }
        found
    };
    let clang = compiler("clang");
    let clangxx = compiler("clang++");
    let (Some(clang_format), Some(cmake), Some(ninja), Some(clang), Some(clangxx)) =
        (clang_format, cmake, ninja, clang, clangxx)
    else {
        return None;
    };
    let folder = installed(session, &clang)?;
    let profdata = own(session, &folder, "llvm-profdata");
    let cov = own(session, &folder, "llvm-cov");
    let symbolizer = Some(folder.join("llvm-symbolizer")).filter(|path| path.is_file());
    let (Some(profdata), Some(cov)) = (profdata, cov) else {
        return None;
    };
    // CTest stands beside CMake, named as CMake is, with `ctest` in place of
    // `cmake`: `ctest.exe` beside `cmake.exe`.
    let ctest = cmake.executable.with_file_name(
        cmake
            .executable
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .replacen("cmake", "ctest", 1),
    );
    let mut shown = true;
    for (program, what) in [
        (&clang_format.executable, "clang-format"),
        (&cmake.executable, "cmake"),
        (&ctest, "ctest"),
        (&ninja.executable, "ninja"),
        (&cov, "llvm-cov"),
    ] {
        let mut version = command(program, session.context.root, &search);
        version.arg("--version");
        shown &= stream(session, version, what);
    }
    shown.then(|| Programs {
        ninja: ninja.executable.clone(),
        clang_format,
        cmake,
        ctest,
        clang,
        clangxx,
        profdata,
        cov,
        symbolizer,
    })
}

/// The folder Clang lies in, as Clang says it when it prints its version
/// (`InstalledDir`): the folder of its own program, links followed, also
/// where the `clang` on the `PATH` is a stand-in that starts it, as on macOS.
/// A Clang that does not say it is a finding.
fn installed(session: &mut Session<'_, '_, '_>, clang: &Path) -> Option<PathBuf> {
    let search = session.context.env.search_path.clone();
    let mut asked = command(clang, session.context.root, &search);
    asked.arg("--version");
    session.log.line("> clang --version");
    let output = session.output(asked, "clang")?;
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    session.log.lines(&said);
    session.log.lines(&String::from_utf8_lossy(&output.stderr));
    let folder = said
        .lines()
        .find_map(|line| line.strip_prefix("InstalledDir: "))
        .map(|folder| PathBuf::from(folder.trim()))
        .filter(|folder| output.status.success() && folder.is_absolute());
    if folder.is_none() {
        session.log.error(
            None,
            None,
            &format!(
                "{} does not say which folder it lies in (InstalledDir), so the C and C++ check \
                 cannot take llvm-profdata and llvm-cov from that folder",
                clang.display()
            ),
        );
    }
    folder
}

/// A tool of Clang's own, which the check needs: the file of that name in the
/// folder Clang lies in, or a finding that says it is not there. Another
/// version of the tool, elsewhere on the `PATH`, may not read what this Clang
/// wrote, so it is never taken.
fn own(session: &mut Session<'_, '_, '_>, folder: &Path, tool: &str) -> Option<PathBuf> {
    let path = folder.join(tool);
    if path.is_file() {
        return Some(path);
    }
    session.log.error(
        None,
        None,
        &format!(
            "Clang lies in {}, and that folder holds no {tool}: the C and C++ check counts the \
             coverage with the {tool} of the Clang that built the tests, from the folder that \
             Clang lies in; install the LLVM tools of that Clang",
            folder.display()
        ),
    );
    None
}

/// An option with a path behind it, as one argument.
#[must_use]
pub fn prefixed(option: &str, path: &Path) -> OsString {
    let mut argument = OsString::from(option);
    argument.push(path);
    argument
}

/// Whether a path from the root names a source file of C or C++, by its
/// extension.
#[must_use]
pub fn is_source(path: &str) -> bool {
    SOURCES
        .iter()
        .any(|extension| super::has_extension(path, extension))
}
