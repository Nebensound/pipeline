//! `nebensound-repo run cpp`: the C and C++ check, run from the tool.
//!
//! No real clang-format, `CMake`, `CTest`, Ninja or Clang runs here. Each is a
//! shell script that notes how it was called and acts the way the fixture
//! tells it: clang-format prints what the fixture wrote as the formatted
//! file, `CMake` prints what the fixture wrote and builds a stand-in test
//! program, `CTest` lists the tests and leaves the report and a profile the
//! fixture wrote, and `llvm-cov` prints the report the fixture wrote. That the
//! real programs find what the check finds is shown by the cases of the check,
//! which `cargo xtask check --all` runs through `run`. Hence Unix only: the
//! gate runs on Linux.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use nebensound_repo::Register;
use nebensound_repo::console::Console;
use nebensound_repo::names::ProgramName;
use nebensound_repo::path::RelativePath;
use nebensound_repo::programs::Platform;
use nebensound_repo::repository::Repository;
use nebensound_repo::run::cpp::coverage::{self, Report};
use nebensound_repo::run::cpp::tests::{self, Listed, Place, Read};
use nebensound_repo::run::cpp::{self, Paths, format};
use nebensound_repo::run::{self, Check, Context, Packages};
use nebensound_repo::setup::{Environment, find};
use serde_json::json;
use support::program::executable;
use tempfile::TempDir;

/// What every program starts with: where the fixture is, and a note of the
/// call.
const HEAD: &str = r#"#!/bin/sh
here=@HERE@
echo "$(basename "$0") $*" >> "$here/calls"
status() { cat "$here/$1" 2>/dev/null || echo 0; }
"#;

const CLANG_FORMAT: &str = r#"
[ "$1" = "--version" ] && { echo "clang-format version 23.1.5"; [ -f "$here/clang-format-goes" ] && chmod 000 "$0"; exit 0; }
for arg; do case "$arg" in --style=file:*) cp "${arg#--style=file:}" "$here/style" ;; esac; done
echo "clang-format says something" >&2
[ -f "$here/clang-format-status" ] && exit "$(status clang-format-status)"
if [ -f "$here/formatted" ]; then cat "$here/formatted"; else cat; fi
"#;

const CMAKE: &str = r#"
case "$1" in
  --version) echo "cmake version 4.5.1" ;;
  -S)
    env | grep -E '^(CC|CMAKE_GENERATOR|NEBENSOUND_[A-Z]*|HOME)=' | sed 's/=.*//' | sort > "$here/cmake-env"
    [ -f "$here/configure-out" ] && cat "$here/configure-out"
    exit "$(status configure-status)" ;;
  --build)
    mkdir -p "$2"
    printf 'the test \253\315' > "$2/test_calc"
    printf 'another test \001\002' > "$2/test_more"
    [ -f "$here/build-out" ] && cat "$here/build-out"
    exit "$(status build-status)" ;;
esac
exit 0
"#;

const CTEST: &str = r#"
[ "$1" = "--version" ] && { echo "ctest version 4.5.1"; [ -f "$here/ctest-goes" ] && chmod 000 "$0"; exit 0; }
build="$2"
if [ "$3" = "--show-only=json-v1" ]; then
  [ -f "$here/listed" ] && sed "s|@BUILD@|$build|g" "$here/listed"
  echo "ctest lists" >&2
  exit "$(status list-status)"
fi
echo "LLVM_PROFILE_FILE=$LLVM_PROFILE_FILE ASAN_SYMBOLIZER_PATH=${ASAN_SYMBOLIZER_PATH-unset}" > "$here/ctest-env"
for arg; do case "$arg" in --output-junit=*) report="${arg#--output-junit=}" ;; esac; done
[ -f "$here/junit.xml" ] && cp "$here/junit.xml" "$report"
if [ -f "$here/profile" ]; then
  folder=$(dirname "$LLVM_PROFILE_FILE")
  mkdir -p "$folder"
  echo "a profile" > "$folder/1-1.profraw"
  echo "no profile" > "$folder/notes.txt"
  [ -f "$here/profile-more" ] && echo "a profile" > "$folder/2-2.profraw"
fi
echo "Test project $build"
exit "$(status ctest-status)"
"#;

const NINJA: &str = r#"
echo "1.13.2"
exit "$(status ninja-status)"
"#;

const CLANG: &str = r#"
if [ "$1" = "--version" ]; then
  echo "clang version 21.1.8"
  echo "clang says something" >&2
  if [ -f "$here/installed" ]; then cat "$here/installed"; else echo "InstalledDir: $here/bin"; fi
  exit "$(status clang-status)"
fi
exit 0
"#;

const PROFDATA: &str = r#"
if [ "$1" = "show" ]; then
  [ -f "$here/show-goes" ] && chmod 000 "$0"
  cat "$here/ids-$(basename "$3" .profraw)" 2>/dev/null
  exit 0
fi
echo "llvm-profdata warns" >&2
exit "$(status profdata-status)"
"#;

const COV: &str = r#"
[ "$1" = "--version" ] && { echo "LLVM version 21.1.8"; [ -f "$here/cov-goes" ] && chmod 000 "$0"; exit 0; }
echo "llvm-cov warns" >&2
case "$3" in *shared.profdata) reading="shared-$(basename "$4")" ;; *) reading="$(basename "$4")" ;; esac
[ -f "$here/stderr-$reading" ] && cat "$here/stderr-$reading" >&2
[ -f "$here/fails-$reading" ] && exit 1
cat "$here/export.json" 2>/dev/null
exit "$(status cov-status)"
"#;

/// A function of the report as a test writes it: its name, how often it
/// ran, the files its regions lie in and its regions.
type Written<'a> = (&'a str, u64, &'a [&'a str], &'a [[u64; 8]]);

fn path(text: &str) -> RelativePath {
    RelativePath::new(text).unwrap()
}

/// A unit like the C case of the check, its programs and what it is handed.
struct Fixture {
    base: TempDir,
    unit: &'static str,
    files: Vec<String>,
    tracked: Vec<String>,
    kept: Vec<String>,
    register: Register,
    temp: PathBuf,
}

const CALC: &str = "#include \"calc.h\"\n\nint add(int left, int right) { return left + right; }\n";

impl Fixture {
    fn new() -> Self {
        let base = tempfile::tempdir().unwrap();
        let here = fs::canonicalize(base.path()).unwrap();
        let bin = here.join("bin");
        for (name, script) in [
            ("clang-format", CLANG_FORMAT),
            ("cmake", CMAKE),
            ("ctest", CTEST),
            ("ninja", NINJA),
            ("clang", CLANG),
            ("clang++", CLANG),
            ("llvm-profdata", PROFDATA),
            ("llvm-cov", COV),
            ("llvm-symbolizer", PROFDATA),
        ] {
            let head = HEAD.replace("@HERE@", &here.to_string_lossy());
            executable(&bin.join(name), format!("{head}{script}"));
        }
        for dir in ["tmp", "cache", "repo", "utilities"] {
            fs::create_dir_all(here.join(dir)).unwrap();
        }
        // The utilities the programs above use, and nothing else of the
        // computer, so that a program a test takes away is not found
        // elsewhere.
        let computer = std::env::var_os("PATH").unwrap_or_default();
        for utility in [
            "basename", "cat", "chmod", "cp", "dirname", "env", "grep", "mkdir", "sed", "sort",
        ] {
            let found = find::search(utility, &computer, false).unwrap();
            std::os::unix::fs::symlink(found, here.join("utilities").join(utility)).unwrap();
        }
        let fixture = Self {
            base,
            unit: ".",
            files: ["src/calc.c", "src/calc.h", "tests/test_calc.c"]
                .map(str::to_owned)
                .to_vec(),
            tracked: [
                "CMakeLists.txt",
                "src/calc.c",
                "src/calc.h",
                "src/device.c",
                "tests/test_calc.c",
            ]
            .map(str::to_owned)
            .to_vec(),
            kept: Vec::new(),
            register: Register::builtin().unwrap(),
            temp: here.join("tmp"),
        };
        fixture
            .file("CMakeLists.txt", "project(calc C)\n")
            .file("src/calc.c", CALC)
            .file("src/calc.h", "int add(int left, int right);\n")
            .file("src/device.c", "int device(void) { return 0; }\n")
            .file(
                "tests/test_calc.c",
                "#include \"calc.h\"\n\nint main(void) { return add(2, 3) != 5; }\n",
            )
            .mark(
                "listed",
                r#"{"kind": "ctestInfo", "tests": [{"name": "calc", "command": ["@BUILD@/test_calc"]}, {"name": "same", "command": ["@BUILD@/test_calc", "again"]}, {"name": "script", "command": ["/bin/sh", "x"]}, {"name": "missing"}]}"#,
            )
            .mark(
                "junit.xml",
                r#"<?xml version="1.0"?><testsuite><testcase name="calc" status="run"/></testsuite>"#,
            )
            .mark("profile", "")
            .mark("ids-1-1", "Total functions: 2\nBinary IDs: \nabcd\n")
            .export(
                &["src/calc.c", "src/calc.h", "tests/test_calc.c"],
                &[
                    ("add", 1, &["src/calc.c"], &[[3, 1, 3, 54, 1, 0, 0, 0]]),
                    // The branch of assert lies in the header of the system.
                    (
                        "main",
                        1,
                        &["tests/test_calc.c", "/usr/include/assert.h"],
                        &[
                            [3, 1, 3, 40, 1, 0, 0, 0],
                            [3, 18, 3, 30, 1, 0, 1, 1],
                            [72, 5, 72, 100, 0, 1, 0, 0],
                        ],
                    ),
                ],
            );
        fixture
    }

    fn here(&self) -> PathBuf {
        fs::canonicalize(self.base.path()).unwrap()
    }

    fn root(&self) -> PathBuf {
        self.here().join("repo")
    }

    /// Writes a file of the repository.
    fn file(&self, name: &str, content: &str) -> &Self {
        let file = self.root().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
        self
    }

    /// Writes a file that tells the programs what to do.
    fn mark(&self, name: &str, content: &str) -> &Self {
        fs::write(self.here().join(name), content).unwrap();
        self
    }

    /// Removes a file that tells the programs what to do, or a program.
    fn unmark(&self, name: &str) -> &Self {
        fs::remove_file(self.here().join(name)).unwrap();
        self
    }

    /// Writes the report `llvm-cov` prints: the files it names, and each
    /// function with how often it ran, the files its regions lie in and its
    /// regions.
    fn export(&self, files: &[&str], functions: &[Written<'_>]) -> &Self {
        let root = self.root();
        let named = |file: &str| {
            if file.starts_with('/') {
                file.to_owned()
            } else {
                root.join(file).to_string_lossy().into_owned()
            }
        };
        let report = json!({
            "type": "llvm.coverage.json.export",
            "data": [{
                "files": files.iter().map(|file| json!({"filename": named(file)})).collect::<Vec<_>>(),
                "functions": functions.iter().map(|(name, count, filenames, regions)| json!({
                    "name": name,
                    "count": count,
                    "filenames": filenames.iter().map(|file| named(file)).collect::<Vec<_>>(),
                    "regions": regions
                })).collect::<Vec<_>>()
            }]
        });
        self.mark("export.json", &report.to_string())
    }

    /// What a program noted.
    fn noted(&self, name: &str) -> String {
        fs::read_to_string(self.here().join(name)).unwrap_or_default()
    }

    fn env(&self) -> Environment {
        Environment {
            computer: "linux-x86_64".to_owned(),
            platform: Some(Platform::LinuxX86_64),
            windows: false,
            search_path: std::env::join_paths([
                self.here().join("bin"),
                self.here().join("utilities"),
            ])
            .unwrap(),
            folder: Some(self.here().join("cache")),
            protocols: "=file".to_owned(),
            answers: None,
            pause: |_| (),
        }
    }

    /// Runs the check: its exit code and what it printed.
    fn run(&self) -> (u8, String) {
        let env = self.env();
        let root = self.root();
        let repository = Repository::at(&root);
        let tracked: Vec<RelativePath> = self.tracked.iter().map(|file| path(file)).collect();
        let kept: Vec<RelativePath> = self.kept.iter().map(|file| path(file)).collect();
        let central = nebensound_repo::Central::builtin().unwrap();
        let context = Context {
            register: &self.register,
            rust_dependencies: central.rust_dependencies(),
            audience: None,
            env: &env,
            root: &root,
            temp: &self.temp,
            packages: Packages {
                repository: &repository,
                tracked: &tracked,
                kept: &kept,
                excluded: &[],
                orders: &[],
            },
            assigned: &[],
            units: &[],
        };
        let files: Vec<RelativePath> = self.files.iter().map(|file| path(file)).collect();
        let refs: Vec<&RelativePath> = files.iter().collect();
        let mut out = Vec::new();
        let mut console = Console::new(&mut out, true);
        let code = run::run(&context, Check::Cpp, &path(self.unit), &refs, &mut console);
        let code = console.end(code);
        (code, support::printed(&String::from_utf8(out).unwrap()))
    }
}

fn has(text: &str, line: &str) {
    assert!(
        text.lines().any(|found| found == line),
        "no line {line:?} in\n{text}"
    );
}

fn starts(text: &str, start: &str) {
    assert!(
        text.lines().any(|found| found.starts_with(start)),
        "no line starts with {start:?} in\n{text}"
    );
}

fn lacks(text: &str, part: &str) {
    assert!(!text.contains(part), "{part:?} in\n{text}");
}

fn groups(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|line| line.strip_prefix("::group::"))
        .collect()
}

const ALL: [&str; 6] = [
    "Find clang-format, CMake, Ninja and Clang",
    "Every C and C++ file is formatted the way clang-format writes it",
    "The tests build",
    "CTest registers tests",
    "The tests pass",
    "Every line, region and function is covered",
];

#[test]
fn every_step_runs_in_its_order_with_the_flags_of_the_check() {
    let fixture = Fixture::new();
    let (code, text) = fixture.run();
    assert_eq!(code, 0, "{text}");
    assert_eq!(groups(&text), ALL);
    lacks(&text, ": failed");
    has(&text, "clang-format version 23.1.5");
    has(&text, "cmake version 4.5.1");
    has(&text, "ctest version 4.5.1");
    has(&text, "clang version 21.1.8");
    has(&text, "LLVM version 21.1.8");
    has(
        &text,
        "clang-format formats with its own default, the LLVM style.",
    );
    has(&text, "clang-format says something");
    has(&text, "Test: calc");
    has(&text, "ctest lists");
    has(&text, "llvm-profdata warns");
    has(&text, "llvm-cov warns");
    has(&text, "0 of 3 file(s) of the unit fall short.");
    let here = fixture.here();
    let root = fixture.root();
    let calls = fixture.noted("calls");
    for file in ["src/calc.c", "src/calc.h", "tests/test_calc.c"] {
        assert!(
            calls.contains(&format!(
                "clang-format --style=LLVM --assume-filename={file}\n"
            )),
            "{calls}"
        );
    }
    let configure = calls
        .lines()
        .find(|line| line.starts_with("cmake -S"))
        .unwrap();
    assert!(
        configure.starts_with(&format!("cmake -S {} -B ", root.display())),
        "{configure}"
    );
    for part in [
        "/build -G Ninja",
        &format!("-DCMAKE_MAKE_PROGRAM={}", here.join("bin/ninja").display()),
        &format!("-DCMAKE_C_COMPILER={}", here.join("bin/clang").display()),
        &format!(
            "-DCMAKE_CXX_COMPILER={}",
            here.join("bin/clang++").display()
        ),
        &format!("-DCMAKE_C_FLAGS={}", cpp::FLAGS),
        &format!("-DCMAKE_CXX_FLAGS={}", cpp::FLAGS),
        "-DCMAKE_BUILD_TYPE=Debug -Wno-unused-cli",
    ] {
        assert!(configure.contains(part), "{part} in {configure}");
    }
    assert!(
        calls.contains("--show-only=json-v1"),
        "the tests are listed: {calls}"
    );
    assert!(
        calls.contains("--output-on-failure --output-junit="),
        "{calls}"
    );
    // Each program the tests run is handed to llvm-cov once, and the
    // profiles alone to llvm-profdata.
    let merge = calls
        .lines()
        .find(|line| line.starts_with("llvm-profdata merge -sparse -o="))
        .unwrap();
    assert!(merge.ends_with("/profiles/1-1.profraw"), "{merge}");
    let export = calls
        .lines()
        .find(|line| line.starts_with("llvm-cov export -format=text -instr-profile="))
        .unwrap();
    assert!(export.ends_with("/build/test_calc"), "{export}");
    lacks(export, "-object");
    let tests = fixture.noted("ctest-env");
    assert!(tests.contains("/profiles/%p-%m.profraw"), "{tests}");
    assert!(
        tests.contains(&format!(
            "ASAN_SYMBOLIZER_PATH={}",
            here.join("bin/llvm-symbolizer").display()
        )),
        "{tests}"
    );
    // CMake gets HOME, and none of the variables the check takes away.
    assert_eq!(fixture.noted("cmake-env"), "HOME\n");
}

#[test]
fn a_unit_in_a_folder_is_built_from_its_folder() {
    let mut fixture = Fixture::new();
    fixture.unit = "fw";
    fixture.files = vec!["fw/calc.c".to_owned()];
    fixture.tracked = vec!["fw/CMakeLists.txt".to_owned(), "fw/calc.c".to_owned()];
    fixture
        .file("fw/CMakeLists.txt", "project(fw C)\n")
        .file("fw/calc.c", CALC)
        .export(
            &["fw/calc.c"],
            &[("add", 1, &["fw/calc.c"], &[[3, 1, 3, 54, 1, 0, 0, 0]])],
        );
    let (code, text) = fixture.run();
    assert_eq!(code, 0, "{text}");
    let calls = fixture.noted("calls");
    assert!(
        calls.contains(&format!(
            "cmake -S {} -B",
            fixture.root().join("fw").display()
        )),
        "{calls}"
    );
    // A CMakeLists.txt at the root is not the unit's.
    fixture.tracked = vec!["CMakeLists.txt".to_owned(), "fw/calc.c".to_owned()];
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(
        &text,
        "::error::the C and C++ check builds the tests of 'fw' with CMake, and the unit holds no \
         CMakeLists.txt that Git tracks",
    );
}

#[test]
fn a_unit_without_a_cmakelists_fails_at_the_unit_after_the_formatting() {
    let mut fixture = Fixture::new();
    fixture.tracked.retain(|file| file != "CMakeLists.txt");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    assert_eq!(groups(&text), &ALL[..2]);
    starts(
        &text,
        "::error::the C and C++ check builds the tests of '.' with CMake, and the unit holds no \
         CMakeLists.txt that Git tracks; write one there",
    );
}

#[test]
fn the_check_fails_where_its_folder_cannot_be_made() {
    let mut fixture = Fixture::new();
    fixture.temp = fixture.here().join("nowhere");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(&text, "::error::no folder can be made in ");
    assert!(groups(&text).is_empty(), "{text}");
}

#[test]
fn a_missing_clang_is_named_and_ends_the_check() {
    let fixture = Fixture::new();
    fixture.unmark("bin/clang").unmark("bin/clang++");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    assert_eq!(groups(&text), &ALL[..1]);
    starts(
        &text,
        "::error::clang is not on the computer: the C and C++ check builds",
    );
    starts(&text, "::error::clang++ is not on the computer");
    has(&text, "Find clang-format, CMake, Ninja and Clang: failed");
}

#[test]
fn a_missing_program_of_the_register_ends_the_check() {
    let fixture = Fixture::new();
    fixture.unmark("bin/clang-format");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(&text, "::error::clang-format 23.1.5 is neither pinned");
}

#[test]
fn the_tools_of_clang_are_taken_from_the_folder_it_lies_in() {
    // Neither is in that folder.
    let fixture = Fixture::new();
    fixture
        .unmark("bin/llvm-profdata")
        .unmark("bin/llvm-cov")
        .unmark("bin/llvm-symbolizer");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    let bin = fixture.here().join("bin");
    for tool in ["llvm-profdata", "llvm-cov"] {
        starts(
            &text,
            &format!(
                "::error::Clang lies in {}, and that folder holds no {tool}: the C and C++ check \
                 counts the coverage with the {tool} of the Clang that built the tests",
                bin.display()
            ),
        );
    }
    has(&text, "clang says something");
    // Without a symbolizer there the tests run without the setting.
    let fixture = Fixture::new();
    fixture.unmark("bin/llvm-symbolizer");
    let (code, text) = fixture.run();
    assert_eq!(code, 0, "{text}");
    assert!(
        fixture
            .noted("ctest-env")
            .contains("ASAN_SYMBOLIZER_PATH=unset"),
        "{}",
        fixture.noted("ctest-env")
    );
}

#[test]
fn a_clang_that_names_no_folder_of_its_own_ends_the_check() {
    let said = |fixture: &Fixture| {
        format!(
            "::error::{} does not say which folder it lies in (InstalledDir), so the C and C++ \
             check cannot take llvm-profdata and llvm-cov from that folder",
            fixture.here().join("bin/clang").display()
        )
    };
    for (mark, content) in [
        ("installed", ""),
        ("installed", "InstalledDir: relative/bin\n"),
        ("clang-status", "1"),
    ] {
        let fixture = Fixture::new();
        fixture.mark(mark, content);
        let (code, text) = fixture.run();
        assert_eq!(code, 1, "{text}");
        has(&text, &said(&fixture));
        assert_eq!(groups(&text), &ALL[..1]);
    }
}

#[test]
fn a_clang_that_cannot_be_started_ends_the_check() {
    let fixture = Fixture::new();
    executable(
        &fixture.here().join("bin/clang"),
        "#!/nonexistent/interpreter\n",
    );
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(&text, "::error::clang cannot be started: ");
    lacks(&text, "InstalledDir");
}

#[test]
fn a_program_that_cannot_say_its_version_ends_the_check() {
    let fixture = Fixture::new();
    fixture.mark("ninja-status", "1");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    assert_eq!(groups(&text), &ALL[..1]);
}

#[test]
fn a_file_clang_format_writes_otherwise_is_a_finding_at_its_first_difference() {
    let fixture = Fixture::new();
    fixture.mark(
        "formatted",
        "#include \"calc.h\"\n\nint add(int left, int right) {\n  return left + right;\n}\n",
    );
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=src/calc.c,line=3,col=31::src/calc.c:3:31: not formatted the way clang-format writes it: it \
         first differs here",
    );
    has(
        &text,
        "Every C and C++ file is formatted the way clang-format writes it: failed",
    );
    // The other steps still run.
    assert_eq!(groups(&text), ALL);
}

#[test]
fn a_file_clang_format_cannot_format_is_a_finding() {
    let fixture = Fixture::new();
    fixture.mark("clang-format-status", "1");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=src/calc.c::src/calc.c: clang-format cannot format it (with exit status 1); its \
         message stands in the log",
    );
}

#[test]
fn a_clang_format_that_cannot_be_started_fails_the_formatting() {
    let fixture = Fixture::new();
    fixture.mark("clang-format-goes", "");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(&text, "::error::clang-format cannot be started: ");
}

#[test]
fn a_file_that_cannot_be_read_or_is_no_utf8_is_a_finding() {
    let fixture = Fixture::new();
    fs::write(fixture.root().join("src/calc.c"), b"int \xff;\n").unwrap();
    std::os::unix::fs::symlink("calc.c", fixture.root().join("src/linked.c")).unwrap();
    let mut fixture = fixture;
    fixture.files.push("src/linked.c".to_owned());
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(
        &text,
        "::error file=src/calc.c::src/calc.c: clang-format reads C and C++ as UTF-8, and this is not: ",
    );
    starts(
        &text,
        "::error file=src/linked.c::src/linked.c: cannot be read: ",
    );
}

#[test]
fn a_stretch_switched_off_without_an_allowance_is_a_finding() {
    let fixture = Fixture::new();
    fixture.file(
        "src/calc.c",
        "#include \"calc.h\"\n\n// clang-format off\nint add(int left, int right) { return left + right; }\n// clang-format on\n",
    );
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(
        &text,
        "::error file=src/calc.c,line=3,col=1::src/calc.c:3:1: clang-format is switched off here without an \
         allowance",
    );
}

#[test]
fn the_configuration_is_read_as_data_and_handed_over() {
    let mut fixture = Fixture::new();
    fixture.tracked.push(".clang-format".to_owned());
    fixture.tracked.push("src/.clang-format".to_owned());
    fixture.kept = fixture.tracked.clone();
    fixture
        .file(".clang-format", "BasedOnStyle: Google\nIndentWidthh: 4\n")
        .file("src/.clang-format", "IndentWidth: 8\n");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "clang-format formats with the configuration the tool read from .clang-format.",
    );
    has(
        &text,
        "::error file=.clang-format::.clang-format: `IndentWidthh` is not an option clang-format 23.1.5 names, \
         so it is not handed to clang-format",
    );
    starts(
        &text,
        "::error file=src/.clang-format::src/.clang-format: not read: ",
    );
    assert_eq!(fixture.noted("style"), "---\nBasedOnStyle: Google\n");
    let calls = fixture.noted("calls");
    assert!(calls.contains("clang-format --style=file:"), "{calls}");
}

#[test]
fn a_build_that_fails_is_a_finding_where_the_compiler_or_cmake_names_a_place() {
    let fixture = Fixture::new();
    let root = fixture.root();
    fixture
        .mark(
            "configure-out",
            "CMake Error at CMakeLists.txt:4 (add_executable):\n  Cannot find source file:\n\n    missing.c\n\n-- Configuring incomplete\n",
        )
        .mark("configure-status", "1");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    assert_eq!(groups(&text), &ALL[..3]);
    has(
        &text,
        "::error file=CMakeLists.txt,line=4::CMakeLists.txt:4: CMake cannot configure the tests (add_executable): \
         Cannot find source file: missing.c",
    );
    has(&text, "The tests build: failed");
    // A configuration that names no place.
    fixture.mark("configure-out", "something else\n");
    let (_, text) = fixture.run();
    has(
        &text,
        "::error::CMake cannot configure the tests; its output stands in the log",
    );
    // A build that fails: in the repository, outside it, and without a column.
    fixture.mark("configure-status", "0").mark(
        "build-out",
        &format!(
            "{}/src/calc.c:3:44: error: use of undeclared identifier 'rigth'\n/usr/include/stdio.h:9:2: fatal error: broken\n{}/src/calc.h:1: error: no column\n{}/../elsewhere.c:1:1: error: outside\nclang: error: linker command failed\n",
            root.display(),
            root.display(),
            root.display()
        ),
    );
    fixture.mark("build-status", "1");
    let (_, text) = fixture.run();
    has(
        &text,
        "::error file=src/calc.c,line=3,col=44::src/calc.c:3:44: the build fails: use of undeclared identifier \
         'rigth'",
    );
    has(
        &text,
        "::error::the build fails: broken (at /usr/include/stdio.h:9)",
    );
    has(
        &text,
        "::error file=src/calc.h,line=1::src/calc.h:1: the build fails: no column",
    );
    starts(&text, "::error::the build fails: outside (at ");
    // A build that names no place.
    fixture.mark("build-out", "ninja: build stopped\n");
    let (_, text) = fixture.run();
    has(
        &text,
        "::error::the build fails; its output stands in the log",
    );
}

#[test]
fn a_clang_that_refuses_the_option_of_the_coverage_is_named_for_it() {
    let fixture = Fixture::new();
    fixture
        .mark(
            "configure-out",
            "CMake Error at /opt/cmake/Modules/CMakeTestCCompiler.cmake:67 (message):\n  The C compiler is not able to compile a simple test program.\n\n    clang (LLVM option parsing): Unknown command line argument '-system-headers-coverage'.\n    clang (LLVM option parsing): Did you mean '--system-headers-coverage'?\n",
        )
        .mark("configure-status", "1");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(
        &text,
        "::error::this Clang does not know the option -system-headers-coverage, which the check \
         hands it so that the code of a macro of a system header, such as assert, counts for \
         that header",
    );
    starts(
        &text,
        "::error::CMake cannot configure the tests (message): The C compiler is not able",
    );
    assert!(tests::refuses_option(
        "clang: error: unknown argument: '-system-headers-coverage'"
    ));
    assert!(!tests::refuses_option(
        "clang (LLVM option parsing): Did you mean '--system-headers-coverage'?"
    ));
}

#[test]
fn a_unit_that_registers_no_test_fails_at_its_cmakelists() {
    let fixture = Fixture::new();
    fixture.mark("listed", r#"{"tests": []}"#);
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    assert_eq!(groups(&text), &ALL[..4]);
    has(
        &text,
        "::error file=CMakeLists.txt::CMakeLists.txt: '.' registers no test with CTest, so nothing of it is \
         tested; register its tests with enable_testing and add_test",
    );
    // A list CTest cannot write, or one that does not read.
    fixture.mark("list-status", "1");
    let (_, text) = fixture.run();
    has(
        &text,
        "::error::CTest cannot list the tests of '.' (with exit status 1); its message stands in \
         the log",
    );
    fixture.mark("list-status", "0").mark("listed", "[");
    let (_, text) = fixture.run();
    starts(
        &text,
        "::error::CTest cannot list the tests of '.' (with exit status 0)",
    );
    // A CTest that cannot be started.
    let fixture = Fixture::new();
    fixture.mark("ctest-goes", "");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(&text, "::error::ctest cannot be started: ");
}

#[test]
fn a_test_that_fails_is_a_finding_at_the_place_of_its_sanitizer_report() {
    let fixture = Fixture::new();
    let root = fixture.root();
    fixture
        .mark(
            "junit.xml",
            &format!(
                r#"<?xml version="1.0"?>
<testsuite>
  <testcase name="calc" status="run"/>
  <testcase name="ub" status="fail"><failure message="Subprocess aborted"/><system-out>{root}/src/calc.c:3:44: runtime error: signed integer overflow
SUMMARY: UndefinedBehaviorSanitizer: undefined-behavior {root}/src/calc.c:3:44</system-out></testcase>
  <testcase name="asan" status="fail"><failure message="Subprocess aborted"/><system-out>==1==ERROR: AddressSanitizer: heap-buffer-overflow
SUMMARY: AddressSanitizer: heap-buffer-overflow calc.c:9 in add</system-out></testcase>
  <testcase name="leak" status="fail"><failure message="Failed"/><system-out>==7==ERROR: LeakSanitizer: detected memory leaks

Direct leak of 8 byte(s) in 1 object(s) allocated from:
    #0 0x4af01b in malloc /src/compiler-rt/lib/asan/asan_malloc_linux.cpp:69:3
    #1 0x4da26a in add {root}/src/calc.c:3:12
    #2 0x7f076fd9cec4 in __libc_start_main libc-start.c:287

SUMMARY: AddressSanitizer: 8 byte(s) leaked in 1 allocation(s).</system-out></testcase>
  <testcase name="leak-elsewhere" status="fail"><failure message="Failed"/><system-out>Direct leak of 4 byte(s) in 1 object(s) allocated from:
    #0 0x4af01b in malloc /src/asan_malloc_linux.cpp:69:3
SUMMARY: LeakSanitizer: 4 byte(s) leaked in 1 allocation(s).</system-out></testcase>
  <testcase name="plain" status="fail"><failure message="Failed"/><system-out>expected 5</system-out></testcase>
  <testcase name="gone" status="notrun"/>
  <testcase name="off" status="disabled"/>
</testsuite>"#,
                root = root.display()
            ),
        )
        .mark("ctest-status", "8");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=src/calc.c,line=3,col=44::src/calc.c:3:44: the test 'ub' fails: UndefinedBehaviorSanitizer: \
         signed integer overflow",
    );
    has(
        &text,
        "::error::the test 'asan' fails: AddressSanitizer: heap-buffer-overflow (at calc.c:9)",
    );
    has(
        &text,
        "::error file=src/calc.c,line=3,col=12::src/calc.c:3:12: the test 'leak' fails: LeakSanitizer: 8 byte(s) \
         leaked in 1 allocation(s)",
    );
    has(
        &text,
        "::error::the test 'leak-elsewhere' fails: LeakSanitizer: 4 byte(s) leaked in 1 \
         allocation(s)",
    );
    has(
        &text,
        "::error::the test 'plain' fails (Failed); its output stands in the log",
    );
    has(
        &text,
        "::error::the test 'gone' fails (not run); its output stands in the log",
    );
    lacks(&text, "'off'");
    has(&text, "The tests pass: failed");
    // The coverage is counted all the same.
    assert_eq!(groups(&text), ALL);
}

#[test]
fn a_test_run_without_a_report_that_reads_fails() {
    let fixture = Fixture::new();
    fixture.unmark("junit.xml");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(&text, "::error::CTest wrote no report of the tests: ");
    fixture.mark("junit.xml", "<testsuite>");
    let (_, text) = fixture.run();
    starts(&text, "::error::the report of CTest does not read: ");
    // CTest fails and names no test.
    fixture
        .mark(
            "junit.xml",
            r#"<?xml version="1.0"?><testsuite><testcase name="calc" status="run"/></testsuite>"#,
        )
        .mark("ctest-status", "8");
    let (_, text) = fixture.run();
    has(
        &text,
        "::error::CTest fails without naming a test that failed; its output stands in the log",
    );
}

#[test]
fn uncovered_code_is_a_finding_at_the_first_region_no_test_ran() {
    let fixture = Fixture::new();
    fixture.export(
        &["src/calc.c", "src/calc.h", "tests/test_calc.c"],
        &[
            ("add", 1, &["src/calc.c"], &[[3, 1, 3, 40, 1, 0, 0, 0]]),
            // The same function in a second program of the tests.
            ("add", 1, &["src/calc.c"], &[[3, 1, 3, 40, 0, 0, 0, 0]]),
            ("twice", 0, &["src/calc.c"], &[[5, 22, 7, 2, 0, 0, 0, 0]]),
            // A gap, a region in another file, and one in a file the report
            // does not name.
            (
                "calc.c:helper",
                1,
                &["src/calc.c", "/usr/include/x.h"],
                &[
                    [4, 1, 4, 2, 0, 0, 0, 3],
                    [4, 3, 4, 4, 0, 1, 0, 0],
                    [4, 3, 4, 4, 0, 9, 0, 0],
                ],
            ),
            // A line inside a region that ran, after a region that did not.
            (
                "inline",
                1,
                &["src/calc.h"],
                &[[1, 1, 4, 2, 1, 0, 0, 0], [2, 5, 2, 9, 0, 0, 0, 0]],
            ),
            (
                "main",
                1,
                &["tests/test_calc.c"],
                &[[3, 1, 3, 40, 1, 0, 0, 0]],
            ),
            (
                "printf",
                0,
                &["/usr/include/stdio.h"],
                &[[1, 1, 1, 2, 0, 0, 0, 0]],
            ),
        ],
    );
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=src/calc.c,line=5,col=22::src/calc.c:5:22: not covered by the tests: 1 of 4 lines, 1 of 2 \
         regions and 2 of 3 functions",
    );
    has(
        &text,
        "::error file=src/calc.h,line=2,col=5::src/calc.h:2:5: not covered by the tests: 3 of 4 lines, 1 of 2 \
         regions and 1 of 1 functions",
    );
    lacks(&text, "file=tests/test_calc.c");
    lacks(&text, "stdio.h");
    has(&text, "2 of 3 file(s) of the unit fall short.");
}

#[test]
fn a_source_file_no_test_builds_fails_and_a_header_does_not() {
    let mut fixture = Fixture::new();
    fixture.files.push("src/device.c".to_owned());
    fixture.files.push("src/device.h".to_owned());
    fixture.file("src/device.h", "int device(void);\n");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=src/device.c::src/device.c: no test builds it, so nothing of it was measured: build it \
         into a test program, or take it out with an [[exclude]] entry and its reason where it \
         builds only for the device; code built only into a shared library is not measured, so \
         build it into the test programs as a static library",
    );
    lacks(&text, "file=src/device.h");
}

#[test]
fn without_a_profile_or_a_program_of_the_tests_nothing_is_measured() {
    let fixture = Fixture::new();
    fixture.unmark("profile");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(
        &text,
        "::error file=CMakeLists.txt::CMakeLists.txt: no test wrote a profile of its run, so nothing was measured",
    );
    // The tests run no program CMake built.
    let fixture = Fixture::new();
    fixture.mark(
        "listed",
        r#"{"tests": [{"name": "calc", "command": ["/bin/sh"]}]}"#,
    );
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=CMakeLists.txt::CMakeLists.txt: the tests wrote profiles, and no test starts a program CMake \
         built: the check measures the programs the tests name first in their command, and a \
         test started through another program, such as `cmake -E env` or a script, names none \
         of them; register each test with its own program first (add_test(NAME … COMMAND \
         <target>))",
    );
}

#[test]
fn a_report_that_cannot_be_made_fails_the_coverage() {
    let fixture = Fixture::new();
    fixture.mark("profdata-status", "1");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error::llvm-profdata cannot merge the profiles of the tests; its message stands in \
         the log",
    );
    let fixture = Fixture::new();
    fixture.mark("cov-status", "1");
    let (_, text) = fixture.run();
    has(
        &text,
        "::error::llvm-cov cannot write the report of the coverage; its message stands in the \
         log",
    );
    let fixture = Fixture::new();
    fixture.mark("export.json", "{");
    let (_, text) = fixture.run();
    starts(&text, "::error::llvm-cov cannot write the report");
    // Programs that cannot be started.
    let fixture = Fixture::new();
    fixture.mark("show-goes", "");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(&text, "::error::llvm-profdata cannot be started: ");
    let fixture = Fixture::new();
    fixture.mark("cov-goes", "");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(&text, "::error::llvm-cov cannot be started: ");
    let fixture = Fixture::new();
    let profdata = fixture.here().join("bin/llvm-profdata");
    fs::set_permissions(&profdata, fs::Permissions::from_mode(0o644)).unwrap();
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(&text, "::error::llvm-profdata cannot be started: ");
}

/// The tests of two programs, which leave a profile each.
const TWO: &str = r#"{"tests": [{"name": "calc", "command": ["@BUILD@/test_calc"]}, {"name": "more", "command": ["@BUILD@/test_more"]}]}"#;

/// The calls of one program of LLVM, each from its last folder on.
fn calls_of(fixture: &Fixture, start: &str) -> Vec<String> {
    fixture
        .noted("calls")
        .lines()
        .filter(|line| line.starts_with(start))
        .map(|line| {
            line.split(' ')
                .map(|word| word.rsplit('/').next().unwrap())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

#[test]
fn each_program_of_the_tests_is_read_with_its_own_profiles() {
    let fixture = Fixture::new();
    fixture
        .mark("listed", TWO)
        .mark("profile-more", "")
        .mark("ids-2-2", "Binary IDs: \n0102\n");
    let (code, text) = fixture.run();
    assert_eq!(code, 0, "{text}");
    assert_eq!(
        calls_of(&fixture, "llvm-profdata merge"),
        [
            "llvm-profdata merge -sparse tests-0.profdata 1-1.profraw",
            "llvm-profdata merge -sparse tests-1.profdata 2-2.profraw",
        ]
    );
    assert_eq!(
        calls_of(&fixture, "llvm-cov export"),
        [
            "llvm-cov export -format=text tests-0.profdata test_calc",
            "llvm-cov export -format=text tests-1.profdata test_more",
        ]
    );
}

#[test]
fn a_profile_that_names_no_program_counts_for_each_in_a_second_reading() {
    let fixture = Fixture::new();
    fixture
        .mark("listed", TWO)
        .mark("profile-more", "")
        .mark("ids-2-2", "Binary IDs: \nffff\n")
        // What does not fit in the second reading ran in none of its profiles.
        .mark(
            "stderr-shared-test_calc",
            "warning: 2 functions have mismatched data\n",
        );
    let (code, text) = fixture.run();
    assert_eq!(code, 0, "{text}");
    has(&text, "warning: 2 functions have mismatched data");
    has(
        &text,
        "1 profile(s) name no program of the tests by its build ID and count for every program.",
    );
    // A program without a profile of its own is read with one in which nothing
    // ran.
    assert_eq!(
        calls_of(&fixture, "llvm-profdata merge"),
        [
            "llvm-profdata merge -sparse tests-shared.profdata 2-2.profraw",
            "llvm-profdata merge -sparse tests-0.profdata 1-1.profraw",
            "llvm-profdata merge -sparse tests-1.profdata nothing.proftext",
        ]
    );
    assert_eq!(calls_of(&fixture, "llvm-cov export").len(), 4);
    // The second reading fails like the first, and so does its profile.
    fixture.mark("profdata-status", "1");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(&text, "::error::llvm-profdata cannot merge the profiles");
    fixture.unmark("profdata-status");
    fixture.mark("fails-shared-test_calc", "");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(&text, "::error::llvm-cov cannot write the report");
}

#[test]
fn a_program_whose_profile_does_not_fit_its_code_fails() {
    let fixture = Fixture::new();
    fixture.mark(
        "stderr-test_calc",
        "warning: 1042 functions have mismatched data\n",
    );
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(
        &text,
        "::error::llvm-cov cannot match the profile of the test program 'test_calc' to its code \
         and leaves out functions of it, so its coverage is not known: ",
    );
    has(&text, "0 of 3 file(s) of the unit fall short.");
}

#[test]
fn a_program_built_without_the_flags_of_the_coverage_is_passed_over() {
    let fixture = Fixture::new();
    let unmeasured = "error: failed to load coverage: no coverage data found\n";
    fixture
        .mark("listed", TWO)
        .mark("stderr-test_more", unmeasured)
        .mark("fails-test_more", "");
    let (code, text) = fixture.run();
    assert_eq!(code, 0, "{text}");
    // Where none is measured, there is no report.
    fixture
        .mark("stderr-test_calc", unmeasured)
        .mark("fails-test_calc", "");
    let (code, text) = fixture.run();
    assert_eq!(code, 1, "{text}");
    starts(&text, "::error::llvm-cov cannot write the report");
}

#[test]
fn a_build_id_is_read_as_its_bytes_and_found_in_its_program() {
    assert_eq!(
        coverage::build_ids("Total functions: 3\nBinary IDs: \nab0c\n0d\n\nabcd\n"),
        [vec![0xab, 0x0c], vec![0x0d]]
    );
    assert!(coverage::build_ids("Binary IDs: \né\n").is_empty());
    assert!(coverage::build_ids("Binary IDs: \naé\n").is_empty());
    assert!(coverage::build_ids("Binary IDs: \nBinary\n").is_empty());
    assert!(coverage::build_ids("abcd\n").is_empty());
    let programs = [b"x\xab\x0cy".to_vec(), b"\xab".to_vec(), b"\n.".to_vec()];
    assert_eq!(coverage::holders(&[vec![0xab, 0x0c]], &programs), [0]);
    assert_eq!(
        coverage::holders(&[vec![0x0a, 0x2e], vec![0xab]], &programs),
        [0, 1, 2]
    );
    assert!(coverage::holders(&[], &programs).is_empty());
}

#[test]
fn a_function_a_program_only_includes_is_the_one_another_runs() {
    // A constructor with an initialiser: the program that never calls it
    // holds its body alone.
    let report = |body: [u64; 8]| -> Report {
        serde_json::from_value(json!({"data": [
            {"files": [], "functions": [
                {"name": "C", "count": 0, "filenames": ["/r/a.h"], "regions": [body]}
            ]},
            {"files": [], "functions": [
                {"name": "C", "count": 2, "filenames": ["/r/a.h"], "regions": [
                    [8, 32, 8, 45, 2, 0, 0, 0], [8, 47, 8, 60, 2, 0, 0, 0]
                ]}
            ]}
        ]}))
        .unwrap()
    };
    let files = ["a.h".to_owned()];
    let inside = |named: &str| named.strip_prefix("/r/").map(str::to_owned);
    let read = |body| coverage::judged(&report(body), &files, &inside);
    assert_eq!(read([8, 47, 8, 60, 0, 0, 0, 0]), []);
    // One with a body of its own is a function of its own.
    assert_eq!(
        read([9, 1, 9, 5, 0, 0, 0, 0])[0].message,
        "not covered by the tests: 1 of 2 lines, 2 of 3 regions and 1 of 2 functions"
    );
}

#[test]
fn the_variables_that_change_a_build_do_not_reach_it() {
    for name in [
        "CC",
        "CXX",
        "CFLAGS",
        "CXXFLAGS",
        "CPPFLAGS",
        "LDFLAGS",
        "LLVM_PROFILE_FILE",
        "CMAKE_GENERATOR",
        "CTEST_PARALLEL_LEVEL",
        "ASAN_OPTIONS",
        "UBSAN_OPTIONS",
        "LSAN_OPTIONS",
        "NEBENSOUND_TITLE",
    ] {
        assert!(!cpp::kept(name.as_ref()), "{name}");
    }
    for name in ["HOME", "PATH", "CCACHE_DIR", "TMPDIR"] {
        assert!(cpp::kept(name.as_ref()), "{name}");
    }
}

#[test]
fn a_source_file_is_named_by_its_extension() {
    for file in ["a.c", "b/a.cc", "a.cpp", "a.cxx"] {
        assert!(cpp::is_source(file), "{file}");
    }
    for file in ["a.h", "a.hpp", "a.hh", "a.ino", "a.c.txt"] {
        assert!(!cpp::is_source(file), "{file}");
    }
    assert_eq!(
        cpp::prefixed("-o=", Path::new("/a/b")),
        std::ffi::OsString::from("-o=/a/b")
    );
}

/// The paths of a unit at the root of `root`.
fn paths(root: &Path) -> Paths {
    Paths {
        root: root.to_path_buf(),
        dir: root.to_path_buf(),
        unit: ".".to_owned(),
        temp: root.join("temp"),
    }
}

#[test]
fn a_place_is_one_in_the_repository_only_where_its_file_is() {
    let fixture = Fixture::new();
    let root = fixture.root();
    let paths = paths(&root);
    assert_eq!(
        paths.in_repository(&root.join("src/calc.c").to_string_lossy()),
        Some("src/calc.c".to_owned())
    );
    assert_eq!(
        paths.in_repository("src/calc.c"),
        Some("src/calc.c".to_owned())
    );
    assert_eq!(paths.in_repository("calc.c"), None);
    assert_eq!(paths.in_repository("/usr/include/stdio.h"), None);
    // A path reached through `..` is normalised first, and one that leaves
    // the repository, or the root of the file system, is none.
    assert_eq!(
        paths.in_repository("tests/../src/./calc.c"),
        Some("src/calc.c".to_owned())
    );
    assert_eq!(
        paths.in_repository(&format!("{}/src/../src/calc.c", root.display())),
        Some("src/calc.c".to_owned())
    );
    assert_eq!(
        paths.in_repository(&format!("{}/../repo/src/calc.c", root.display())),
        Some("src/calc.c".to_owned())
    );
    assert_eq!(paths.in_repository("../../src/calc.c"), None);
    assert_eq!(paths.in_repository("/../.."), None);
    assert_eq!(paths.lists(), "CMakeLists.txt");
    assert_eq!(paths.build(), root.join("temp/build"));
    assert_eq!(paths.profiles(), root.join("temp/profiles"));
}

#[test]
fn what_a_build_prints_is_read_for_its_places() {
    let fixture = Fixture::new();
    let paths = paths(&fixture.root());
    assert_eq!(
        tests::build_findings(&paths, "CMake Error at CMakeLists.txt:2 (project):\n"),
        [Read {
            place: Some(Place {
                file: "CMakeLists.txt".to_owned(),
                line: "2".to_owned(),
                column: None,
            }),
            message: "CMake cannot configure the tests (project): ".to_owned(),
        }]
    );
    assert!(tests::build_findings(&paths, "warning: x\n").is_empty());
    assert_eq!(
        tests::test_finding(&paths, "t", "Failed", "SUMMARY: AddressSanitizer: x"),
        Read {
            place: None,
            message: "the test 't' fails: AddressSanitizer: x".to_owned(),
        }
    );
}

#[test]
fn ctest_report_names_each_test_that_failed() {
    assert_eq!(
        tests::failures(
            r#"<testsuite><testcase name="a" status="fail"><failure/></testcase><testcase status="notrun"><system-out/></testcase></testsuite>"#
        )
        .unwrap(),
        [
            ("a".to_owned(), "not run".to_owned(), String::new()),
            (String::new(), "not run".to_owned(), String::new()),
        ]
    );
    assert!(tests::failures("<").is_err());
}

#[test]
fn the_programs_of_the_tests_are_those_cmake_built() {
    let fixture = Fixture::new();
    let build = fixture.here().join("build");
    fs::create_dir_all(&build).unwrap();
    fs::write(build.join("a"), "").unwrap();
    let listed: Listed = serde_json::from_value(json!({"tests": [
        {"name": "a", "command": [build.join("a")]},
        {"name": "b", "command": [build.join("a"), "x"]},
        {"name": "c", "command": [build.join("missing")]},
        {"name": "d", "command": ["/bin/sh"]},
        {"name": "e"}
    ]}))
    .unwrap();
    assert_eq!(coverage::objects(&listed, &build), [build.join("a")]);
}

#[test]
fn a_report_counts_the_files_of_the_list_alone() {
    let report: Report = serde_json::from_value(json!({"data": [{
        "files": [{"filename": "/r/a.c"}, {"filename": "/r/b.c"}, {"filename": "/r/out.c"}],
        "functions": [
            {"name": "a", "count": 1, "filenames": ["/r/a.c"], "regions": [[1, 1, 1, 2, 1, 0, 0, 0]]},
            {"name": "b", "count": 0, "filenames": ["/r/b.c"], "regions": [[1, 1, 1, 2, 1, 0, 0, 0]]},
            {"name": "out", "count": 0, "filenames": ["/r/out.c"], "regions": [[1, 1, 1, 2, 0, 0, 0, 0]]},
            {"name": "empty", "count": 0, "filenames": ["/r/a.c"], "regions": []}
        ]
    }]}))
    .unwrap();
    let files = ["a.c", "b.c", "c.cc", "d.hpp"].map(str::to_owned);
    let inside = |named: &str| named.strip_prefix("/r/").map(str::to_owned);
    let found = coverage::judged(&report, &files, &inside);
    let named: Vec<(&str, Option<(u64, u64)>)> = found
        .iter()
        .map(|uncovered| (uncovered.file.as_str(), uncovered.first))
        .collect();
    assert_eq!(named, [("b.c", None), ("c.cc", None)]);
}

#[test]
fn a_switch_is_a_comment_clang_format_reads_as_one() {
    assert_eq!(format::switch("// clang-format off"), Some(1));
    assert_eq!(format::switch("  // clang-format off: a table"), Some(3));
    assert_eq!(format::switch("int a; /* clang-format off */"), Some(8));
    assert_eq!(
        format::switch("/* clang-format off */ // clang-format off"),
        Some(1)
    );
    assert_eq!(
        format::switch("// clang-format off /* clang-format off */"),
        Some(21)
    );
    assert_eq!(format::switch("// clang-format off  "), None);
    assert_eq!(format::switch("// clang-format offx"), None);
    assert_eq!(format::switch("// clang-format on"), None);
    assert_eq!(format::switch("/* clang-format off: x */"), None);
    assert_eq!(format::switch("é // clang-format off"), Some(3));
}

#[test]
fn a_switch_needs_an_allowance_with_its_reason() {
    let allow = "nebensound:allow(format)";
    let text = format!(
        "// {allow} rows of four\n// clang-format off\nx\n// clang-format on\n\
         // clang-format off: {allow} a table\r\n\
         // {allow}\n// clang-format off\n\
         // clang-format off\n\
         // {allow} nothing below\n\nint b;\n"
    );
    let switches = format::switched_off(&text);
    assert_eq!(
        switches.allowed,
        [
            format::Allowed {
                line: 1,
                reason: "rows of four".to_owned()
            },
            format::Allowed {
                line: 5,
                reason: "a table".to_owned()
            },
        ]
    );
    let found: Vec<(Option<(usize, usize)>, &str)> = switches
        .findings
        .iter()
        .map(|finding| (finding.position, &finding.message[..30]))
        .collect();
    assert_eq!(
        found,
        [
            (Some((6, 4)), "nebensound:allow(format) gives"),
            (Some((8, 1)), "clang-format is switched off h"),
            (Some((9, 4)), "nebensound:allow(format) lets "),
        ]
    );
    assert_eq!(
        format::switched_off("int a;\n"),
        format::Switches::default()
    );
}

#[test]
fn the_first_difference_is_counted_in_characters() {
    assert_eq!(format::first_difference("a\nb\n", "a\nb\n"), None);
    assert_eq!(format::first_difference("é\nab\n", "é\nac\n"), Some((2, 2)));
    // clang-format writes more or less than the file holds.
    assert_eq!(format::first_difference("a\n", "a\nb\n"), Some((2, 1)));
    assert_eq!(format::first_difference("a\nb\n", "a\n"), Some((2, 1)));
    assert_eq!(format::first_difference("é", ""), Some((1, 1)));
}

#[test]
fn the_register_pins_the_programs_of_the_check() {
    let register = Register::builtin().unwrap();
    for (name, version) in [
        ("clang-format", "23.1.5"),
        ("cmake", "4.5.1"),
        ("ninja", "1.13.2"),
    ] {
        let program = register
            .program
            .get(&ProgramName::new(name).unwrap())
            .unwrap();
        assert_eq!(program.version, version);
        assert_eq!(program.download.len(), 6, "{name}");
    }
}
