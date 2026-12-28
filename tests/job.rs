//! `nebensound-repo job`: the entries of the check matrix and of the build
//! matrix, and one call that runs one of them.
//!
//! It reads this repository, whose own entries run through the call, so the
//! crate `cargo package` builds leaves it out (see its `Cargo.toml`).
//!
//! No real program runs here. The programs of the reading checks are shell
//! scripts pinned in the tool's folder of a home of the test's own, and
//! Node.js, rustup and Cargo stand on its search path, so that the call sets
//! up nothing and downloads nothing. Hence Unix only: the gate runs on Linux.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use nebensound_repo::Register;
use nebensound_repo::build::Build;
use nebensound_repo::entry::{self, Entry, Work};
use nebensound_repo::finding::UnitName;
use nebensound_repo::history::UnitVersion;
use nebensound_repo::names::{BuildName, ProgramName};
use nebensound_repo::output::Output;
use nebensound_repo::path::RelativePath;
use nebensound_repo::plan::{self, Versioned};
use nebensound_repo::register::{BUILTIN_DEFAULTS, BUILTIN_REGISTER};
use nebensound_repo::run;
use nebensound_repo::setup::{Environment, find};
use nebensound_repo::version::TagVersion;
use serde_json::{Value, json};
use support::{Git, call_with, program::executable};
use tempfile::TempDir;

/// Prettier, which finds every file with `unformatted` in its name
/// unformatted.
const PRETTIER: &str = r#"#!/bin/sh
echo "Checking formatting..."
status=0
for arg in "$@"; do
  case "$arg" in *unformatted*) echo "[warn] $arg"; status=1 ;; esac
done
exit "$status"
"#;

/// Taplo, which reads what it is handed and finds nothing.
const TAPLO: &str = "#!/bin/sh\ncat > /dev/null\nexit 0\n";

/// lychee, which finds every link.
const LYCHEE: &str = r##"#!/bin/sh
while [ $# -gt 0 ]; do
  case "$1" in --output) out=$2; shift ;; esac
  shift
done
printf '%s\n' "# Summary" > "$out"
exit 0
"##;

/// actionlint, which finds nothing.
const ACTIONLINT: &str = "#!/bin/sh\necho '[]'\nexit 0\n";

/// Node.js: its version, or markdownlint's script, which finds nothing.
const NODE: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo v24.0.0; exit 0; fi
printf '%s' '{"frontMatter":null,"groups":[]}' > "$RESULTS"
exit 0
"#;

/// rustup, which installs a toolchain, names it, and fails to install the
/// one a fixture's workspace pins when the fixture says so.
const RUSTUP: &str = r#"#!/bin/sh
echo "rustup $*" >&2
if [ "$1 $2" = "show active-toolchain" ]; then echo "1.98.1-x86_64-unknown-linux-gnu (default)"; exit 0; fi
[ -f "$(dirname "$0")/../refuse" ] && { echo "error: no such toolchain"; exit 1; }
exit 0
"#;

/// Cargo, which says how it was called.
const CARGO: &str = "#!/bin/sh\necho \"cargo $* with $RUSTUP_TOOLCHAIN\"\nexit 0\n";

/// The reading entry, as the matrix holds it.
fn reading() -> Value {
    json!({"entry": "reading", "job": "Check files", "runs-on": "ubuntu-latest",
           "fetch-depth": 1})
}

/// A computer with the programs above: pinned in the tool's folder of its
/// home, or on its search path, and a file for the summary of the run.
struct Computer {
    _dir: TempDir,
    base: PathBuf,
}

impl Computer {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let computer = Self { _dir: dir, base };
        fs::create_dir_all(computer.base.join("home")).unwrap();
        for (name, script) in [
            ("node", NODE),
            (
                "ruby",
                "#!/bin/sh\necho 'ruby 3.3.8 (2025-04-09 revision b200bad6cd) +PRISM'\n",
            ),
            ("rustup", RUSTUP),
            ("cargo", CARGO),
        ] {
            executable(&computer.base.join("bin").join(name), script);
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        for utility in ["cat", "dirname"] {
            let found = find::search(utility, &path, false).unwrap();
            std::os::unix::fs::symlink(found, computer.base.join("bin").join(utility)).unwrap();
        }
        for (name, script) in [
            ("prettier", PRETTIER),
            ("taplo", TAPLO),
            ("lychee", LYCHEE),
            ("actionlint", ACTIONLINT),
            ("markdownlint", "{}\n"),
            ("cargo-llvm-cov", "#!/bin/sh\nexit 0\n"),
            ("cargo-deny", "#!/bin/sh\nexit 0\n"),
        ] {
            computer.pin(name, script);
        }
        computer
    }

    /// A computer whose tool's folder holds nothing: setting up the programs
    /// fails, since there is no curl to download them with.
    fn bare() -> Self {
        let computer = Self::new();
        fs::remove_dir_all(computer.base.join("home")).unwrap();
        fs::create_dir_all(computer.base.join("home")).unwrap();
        computer
    }

    /// The variables of the run: the search path, the home, the summary.
    fn variables(&self) -> Vec<(&'static str, String)> {
        vec![
            ("PATH", self.base.join("bin").display().to_string()),
            ("HOME", self.base.join("home").display().to_string()),
            (
                "GITHUB_STEP_SUMMARY",
                self.base.join("summary").display().to_string(),
            ),
        ]
    }

    /// The computer the call sees, as the variables describe it.
    fn environment(&self) -> Environment {
        let variables = self.variables();
        Environment::of(&|name: &str| {
            variables
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.clone())
        })
    }

    /// A program pinned in the tool's folder, where `setup --pinned` puts it.
    fn pin(&self, name: &str, script: &str) {
        let register = Register::builtin().unwrap();
        let environment = self.environment();
        let name = ProgramName::new(name).unwrap();
        let program = register.program.get(&name).unwrap();
        let dir = find::program_folder(
            environment.folder.as_deref().unwrap(),
            &name,
            &program.version,
        );
        // A program without a build for this computer cannot be pinned.
        let Some(file) = find::program_executable(&register, &name, program, &dir, &environment)
        else {
            return;
        };
        executable(&file, script);
        fs::write(dir.join(find::MARK), "").unwrap();
    }

    /// The summary of the run, as the call wrote it.
    fn summary(&self) -> String {
        fs::read_to_string(self.base.join("summary")).unwrap_or_default()
    }

    /// `job` with this entry in the repository at `root`, with these
    /// variables beside the computer's.
    fn job(&self, root: &Path, given: &Value, more: &[(&str, &str)]) -> (String, u8) {
        // The first of a name counts, so what is given here wins.
        let mut variables: Vec<(&str, String)> = more
            .iter()
            .map(|(name, value)| (*name, (*value).to_owned()))
            .collect();
        variables.extend(self.variables());
        let borrowed: Vec<(&str, &str)> = variables
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let (text, code) = call_with(
            &[
                "nebensound-repo",
                "-C",
                root.to_str().unwrap(),
                "job",
                &given.to_string(),
            ],
            &borrowed,
            Output::Workflow,
        );
        (support::printed(&text), code)
    }
}

fn path(text: &str) -> RelativePath {
    RelativePath::new(text).unwrap()
}

/// A repository with Rust at its root, the component `tools` with Python,
/// an xtask and Cargo's configuration, and the files the cache keys read.
const MIXED: &str = r#"[repo]
audience = "public"
pipeline = { check = ["rust"] }

[component.tools]
path     = "tools"
pipeline = { check = ["python"] }
"#;

const MIXED_FILES: &[&str] = &[
    ".nebensound/repo.toml",
    "Cargo.toml",
    "Cargo.lock",
    "src/lib.rs",
    "xtask/Cargo.toml",
    "xtask/src/main.rs",
    ".cargo/config.toml",
    "nested/.cargo/config",
    "tools/main.py",
    "README.md",
];

/// The entries of [`MIXED`], the files they read below `root`.
fn mixed_entries(root: &Path) -> Vec<Entry> {
    let analysis = support::analysis(MIXED, MIXED_FILES);
    let plan = plan::plan(&analysis, &support::central());
    let tracked: Vec<RelativePath> = MIXED_FILES.iter().map(|file| path(file)).collect();
    entry::entries(&plan, &Register::builtin().unwrap(), &tracked, root)
}

#[test]
fn a_plan_gives_one_reading_entry_one_per_executing_check_and_one_for_the_xtask() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("Cargo.lock"), "version = 4\n").unwrap();
    let entries = mixed_entries(root);
    let shown: Vec<Value> = entries.iter().map(Entry::to_json).collect();

    assert_eq!(shown[0], reading());
    assert_eq!(entries[0].work, Work::Reading);
    // The Rust check writes the versions, so it reads the whole history, and
    // it starts Cargo, so it has a cache.
    let rust = &shown[1];
    assert_eq!(rust["entry"], "check");
    assert_eq!(rust["check"], "rust");
    assert_eq!(rust["unit"], ".");
    assert_eq!(rust["job"], "Check rust (repository)");
    assert_eq!(rust["runs-on"], "ubuntu-latest");
    assert_eq!(rust["fetch-depth"], 0);
    let key = rust["cache"]["key"].as_str().unwrap();
    let restore = rust["cache"]["restore-keys"].as_str().unwrap();
    assert!(
        restore.starts_with("nebensound-cargo-v2-rust-"),
        "{restore}"
    );
    assert!(restore.ends_with("-ubuntu-latest-"), "{restore}");
    assert!(key.starts_with(restore), "{key}");
    assert_eq!(key.len(), restore.len() + 64, "{key}");
    assert_eq!(
        rust["cache"]["path"],
        "~/.cargo/registry/index/\n~/.cargo/registry/cache/\n~/.cargo/git/db/\ntarget/"
    );
    assert!(matches!(
        &entries[1].work,
        Work::Check { check: run::Check::Rust, name, unit }
            if name.as_str() == "rust" && unit.is_root()
    ));
    // Python executes and starts no Cargo: the commit at hand, no cache.
    assert_eq!(
        shown[2],
        json!({"entry": "check", "check": "python", "unit": "tools",
               "job": "Check python (component tools)", "runs-on": "ubuntu-latest",
               "fetch-depth": 1})
    );
    // The repository's own check, which starts Cargo at the root.
    let xtask = &shown[3];
    assert_eq!(xtask["entry"], "xtask");
    assert_eq!(xtask["job"], "Check xtask");
    assert_eq!(xtask["fetch-depth"], 1);
    assert!(
        xtask["cache"]["key"]
            .as_str()
            .unwrap()
            .starts_with("nebensound-cargo-v2-xtask-ubuntu-latest-"),
        "{xtask}"
    );
    assert!(
        xtask["cache"]["path"]
            .as_str()
            .unwrap()
            .ends_with("\ntarget/\nxtask/target/"),
        "{xtask}"
    );
    assert_eq!(shown.len(), 4, "{shown:#?}");
    assert_eq!(entry::matrix(&entries), Value::Array(shown.clone()));

    // What decides what Cargo builds changes the key; a source file does not.
    let keys = |root: &Path| -> Vec<String> {
        mixed_entries(root)
            .iter()
            .filter_map(|entry| entry.cache.as_ref().map(|cache| cache.key.clone()))
            .collect()
    };
    let before = keys(root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/lib.rs"), "changed").unwrap();
    assert_eq!(keys(root), before);
    for changed in ["Cargo.lock", ".cargo/config.toml", "nested/.cargo/config"] {
        let file = root.join(changed);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "changed").unwrap();
        let after = keys(root);
        assert_ne!(after[0], before[0], "{changed}");
        assert_ne!(after[1], before[1], "{changed}");
        fs::remove_file(&file).unwrap();
    }
    fs::write(root.join("Cargo.lock"), "version = 4\n").unwrap();
    assert_eq!(keys(root), before);
}

/// A Cargo file of the key that is a link, or no regular file such as a pipe,
/// is not read: its path stays in the key, its content does not, the log
/// names it, and a pipe nobody writes to hangs nothing.
#[cfg(unix)]
#[test]
fn a_cargo_file_of_the_key_that_is_a_link_or_a_pipe_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let tracked: Vec<RelativePath> = MIXED_FILES.iter().map(|file| path(file)).collect();
    let keys = |root: &Path| -> Vec<String> {
        mixed_entries(root)
            .iter()
            .filter_map(|entry| entry.cache.as_ref().map(|cache| cache.key.clone()))
            .collect()
    };
    let before = keys(root);
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("Cargo.lock"), "outside").unwrap();
    std::os::unix::fs::symlink(outside.path().join("Cargo.lock"), root.join("Cargo.lock")).unwrap();
    fs::create_dir_all(root.join(".cargo")).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(root.join(".cargo/config.toml"))
        .status()
        .unwrap();
    assert!(made.success());
    assert_eq!(keys(root), before);
    let entries = mixed_entries(root);
    assert_eq!(
        entry::left_out(&entries, &tracked, root),
        [
            ".cargo/config.toml is left out: it is no regular file, and only a file as it stands \
             in the repository is read; a device or a pipe could never end",
            "Cargo.lock is left out: it is a symbolic link or lies behind one, and only a file as \
             it stands in the repository is read; a link could point out of it",
        ]
    );
    // Without a cache nothing is read, and nothing is left out.
    assert!(entry::left_out(&entries[..1], &tracked, root).is_empty());
}

#[test]
fn a_unit_below_the_root_builds_into_its_own_target() {
    let source = "[repo]\naudience = \"public\"\npipeline = \"none\"\n\n[component.app]\npath = \
                  \"crates/app\"\npipeline = { check = [\"rust\"] }\n";
    let files = [
        ".nebensound/repo.toml",
        "crates/app/Cargo.toml",
        "crates/app/src/lib.rs",
    ];
    let analysis = support::analysis(source, &files);
    let plan = plan::plan(&analysis, &support::central());
    let tracked: Vec<RelativePath> = files.iter().map(|file| path(file)).collect();
    let dir = tempfile::tempdir().unwrap();
    let entries = entry::entries(&plan, &Register::builtin().unwrap(), &tracked, dir.path());
    let rust = entries[1].to_json();
    assert_eq!(rust["job"], "Check rust (component app)");
    assert_eq!(rust["unit"], "crates/app");
    assert!(
        rust["cache"]["path"]
            .as_str()
            .unwrap()
            .ends_with("\ncrates/app/target/"),
        "{rust}"
    );
    // No xtask, no entry for it.
    assert_eq!(entries.len(), 2);
}

/// Units that build: one with targets, one without, one the commit does not
/// touch and one whose build nobody has written yet.
const BUILDING: &str = r#"[repo]
audience = "public"
pipeline = "none"

[component.rel]
path     = "rel"
pipeline = { version = ["cargo"], build = "cargo-release" }

[component.pkg]
path     = "pkg"
pipeline = { version = ["cargo"], build = "cargo-package" }

[component.old]
path     = "old"
pipeline = { version = ["cargo"], build = "cargo-package" }

[component.fw]
path     = "fw"
pipeline = { version = ["cargo"], build = "cargo-package" }
"#;

#[test]
fn a_plan_gives_one_build_entry_per_unit_that_builds_and_per_target() {
    let files = [
        ".nebensound/repo.toml",
        "rel/Cargo.toml",
        "rel/src/main.rs",
        "pkg/Cargo.toml",
        "pkg/src/lib.rs",
        "old/Cargo.toml",
        "old/src/lib.rs",
        "fw/Cargo.toml",
        "fw/src/lib.rs",
    ];
    let analysis = support::analysis(BUILDING, &files);
    let mut plan = plan::plan(&analysis, &support::central());
    // The version of each unit as the history would give it: none for `old`,
    // which the commit does not touch.
    plan.versions = plan
        .units
        .iter()
        .filter(|unit| unit.build.is_some())
        .map(|unit| Versioned {
            unit: UnitVersion {
                name: unit.name.clone(),
                path: unit.path.clone(),
                prefix: format!("{}-v", unit.path),
                current: None,
                version: (unit.path.to_string() != "old")
                    .then(|| TagVersion::parse("1.0.0").unwrap()),
                recorded: false,
            },
            writers: Vec::new(),
            targets: Vec::new(),
        })
        .collect();
    let fw = plan
        .units
        .iter_mut()
        .find(|unit| unit.path.to_string() == "fw")
        .unwrap();
    fw.build = Some(BuildName::new("nothing-like-it").unwrap());
    let register = Register::builtin().unwrap();
    let entries = entry::builds(&plan, &register, false);
    let shown: Vec<Value> = entries.iter().map(Entry::to_json).collect();
    let release = |target: &str, runner: &str| {
        json!({"entry": "build", "build": "cargo-release", "unit": "rel", "target": target,
               "job": format!("Build component rel ({target})"), "runs-on": runner,
               "fetch-depth": 0})
    };
    assert_eq!(
        shown,
        [
            json!({"entry": "build", "build": "cargo-package", "unit": "pkg",
                   "job": "Build component pkg", "runs-on": "ubuntu-latest", "fetch-depth": 0}),
            release("aarch64-apple-darwin", "macos-latest"),
            release("x86_64-apple-darwin", "macos-26-intel"),
            release("x86_64-unknown-linux-musl", "ubuntu-latest"),
        ]
    );
    assert_eq!(
        entries[0].work,
        Work::Build {
            build: Build::CargoPackage,
            unit: path("pkg"),
            target: None
        }
    );
    assert!(entries.iter().all(|entry| entry.cache.is_none()));
    // A push to a pre-branch builds nothing.
    assert!(entry::builds(&plan, &register, true).is_empty());
    // A build reads the history; a check entry only when its check writes
    // versions.
    assert!(entry::writes_versions(&shown[0]));
    assert!(entry::is_build(&shown[0]));
    assert!(!entry::is_build(&reading()));
    assert!(!entry::writes_versions(&reading()));
}

#[test]
fn every_check_is_placed_by_its_side() {
    let register = Register::builtin().unwrap();
    assert_eq!(
        entry::placed(&register, "markdown"),
        entry::Placed::Reading(run::Check::Markdown)
    );
    assert_eq!(
        entry::placed(&register, "python"),
        entry::Placed::Executing(run::Check::Python)
    );
    assert_eq!(
        entry::placed(&register, "javascript"),
        entry::Placed::Unwritten
    );
    assert_eq!(
        entry::placed(&register, "cpp"),
        entry::Placed::Executing(run::Check::Cpp)
    );
    assert_eq!(
        entry::placed(&register, "nonsense"),
        entry::Placed::Unwritten
    );
    assert_eq!(entry::label(&UnitName::Repository), "repository");
}

#[test]
fn the_reading_entry_names_what_is_not_written_yet() {
    let source = r#"[repo]
audience = "public"
pipeline = "none"

[component.fw]
path     = "fw"
pipeline = { check = ["javascript"], version = ["cargo", "asciidoc", "manual"], build = "manual", publish = ["release-assets", "private-registry"] }
"#;
    // Every version writer and every build of the register is written, so a
    // register with one more of each names one that is not.
    let central = nebensound_repo::repository::central_from(
        &format!(
            "{BUILTIN_REGISTER}\n[version.manual]\ncopy = \"the version in a manual\"\n\n\
             [build.manual]\nproduces = \"firmware\"\n"
        ),
        BUILTIN_DEFAULTS,
    )
    .unwrap();
    let analysis = nebensound_repo::analyse(
        &nebensound_repo::Declaration::parse(source).unwrap(),
        &central,
        &nebensound_repo::Tree::new(
            [".nebensound/repo.toml", "fw/main.js"]
                .into_iter()
                .map(|file| RelativePath::new(file).unwrap()),
        ),
    );
    let plan = plan::plan(&analysis, &central);
    let found = entry::unwritten(&plan, &analysis.units, central.register());
    assert_eq!(
        found,
        [
            "The check 'javascript' is not written yet, so the component fw is not checked for \
             it.",
            "The build 'manual' is not written yet, so the component fw is not built.",
            "The version writer 'manual' is not written yet, so the version of the component \
             fw is not written.",
            "The publish target 'private-registry' is not written yet, so the component fw is not \
             published there.",
        ]
    );
    let checks: Vec<String> = entry::reading_checks(&plan, central.register())
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(checks, ["dotenv", "json", "markdown", "toml", "yaml"]);
}

#[test]
fn a_repository_has_one_site() {
    // The first unit that publishes to pages is published there; every
    // further one fails by name.
    let source = r#"[repo]
audience = "public"
pipeline = "none"

[component.guide]
path     = "guide"
pipeline = { check = ["asciidoc"], build = "asciidoctor", publish = ["pages"] }

[component.notes]
path     = "notes"
pipeline = { check = ["asciidoc"], build = "asciidoctor", publish = ["pages"] }

[component.log]
path     = "log"
pipeline = { check = ["asciidoc"], build = "asciidoctor", publish = ["pages"] }
"#;
    let analysis = support::analysis(
        source,
        &[
            ".nebensound/repo.toml",
            "guide/index.adoc",
            "notes/index.adoc",
            "log/index.adoc",
        ],
    );
    let plan = plan::plan(&analysis, &support::central());
    let found = entry::unwritten(&plan, &analysis.units, &Register::builtin().unwrap());
    assert_eq!(
        found,
        [
            "The publish target 'pages' takes one site per repository, and the component \
             guide publishes its site there already, so the component log is not published \
             there.",
            "The publish target 'pages' takes one site per repository, and the component \
             guide publishes its site there already, so the component notes is not published \
             there.",
        ]
    );

    // One site is written, and nothing is said of it.
    let one = source.split("\n[component.notes]").next().unwrap();
    let analysis = support::analysis(one, &[".nebensound/repo.toml", "guide/index.adoc"]);
    let plan = plan::plan(&analysis, &support::central());
    let found = entry::unwritten(&plan, &analysis.units, &Register::builtin().unwrap());
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn the_call_refuses_what_is_no_entry_of_the_plan() {
    let repo = support::repository(&[(".nebensound/repo.toml", support::QUIET)]);
    let computer = Computer::new();
    // No object of JSON: the call is wrong.
    for given in [json!("reading"), json!([reading()])] {
        let (text, code) = computer.job(repo.path(), &given, &[]);
        assert_eq!(code, 2, "{text}");
        assert!(
            text.contains("is no object of JSON, as the matrix holds one"),
            "{text}"
        );
    }
    let (text, code) = call_with(
        &["nebensound-repo", "job", "{not json"],
        &[],
        Output::Elsewhere,
    );
    assert_eq!(code, 2, "{text}");
    // Outside a workflow run the call opens with the line that the gate
    // decides.
    assert_eq!(text.lines().next(), Some(run::OUTSIDE), "{text}");
    // An entry the plan does not hold, such as one with another runner or a
    // check the plan starts nowhere, runs nothing.
    let mut elsewhere = reading();
    elsewhere["runs-on"] = json!("macos-latest");
    let python = json!({"entry": "check", "check": "python", "unit": ".",
                        "job": "Check python (repository)", "runs-on": "ubuntu-latest",
                        "fetch-depth": 1});
    for given in [elsewhere, python, json!({})] {
        let (text, code) = computer.job(repo.path(), &given, &[]);
        assert_eq!(code, 1, "{text}");
        assert!(text.starts_with("the plan holds no such entry: "), "{text}");
        assert!(text.contains("\"entry\": \"reading\""), "{text}");
        assert!(!text.contains("Checks:"), "{text}");
    }
    // A Rust entry reads the pull request of the run, which has to be one.
    let rust = json!({"entry": "check", "check": "rust", "unit": "."});
    let (text, code) = computer.job(repo.path(), &rust, &[("NEBENSOUND_PULL_REQUEST", "x")]);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("NEBENSOUND_PULL_REQUEST is \"x\""), "{text}");
    // Phase 0 found errors: nothing is checked.
    let broken = support::repository(&[
        (".nebensound/repo.toml", support::QUIET),
        ("strange.xyz", "covered by no check\n"),
    ]);
    let (text, code) = computer.job(broken.path(), &reading(), &[]);
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        text,
        "nothing is checked: phase 0 found errors, and `check` says which\n"
    );
    let (text, code) = computer.job(broken.path(), &package_entry(), &[]);
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        text,
        "nothing is built: phase 0 found errors, and `check` says which\n"
    );
    // A build is held against the builds of the run, which hold none here.
    let (text, code) = computer.job(repo.path(), &package_entry(), &[]);
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        text,
        format!(
            "the plan holds no such entry: {}\nIt holds these:\n[]\n",
            package_entry()
        )
    );
}

/// The build entry of a package at the root.
fn package_entry() -> Value {
    json!({"entry": "build", "build": "cargo-package", "unit": ".", "job": "Build repository",
           "runs-on": "ubuntu-latest", "fetch-depth": 0})
}

/// A repository whose reading checks find a file unformatted, with a
/// component whose check and publish target are not written yet.
fn unformatted() -> TempDir {
    support::repository(&[
        (
            ".nebensound/repo.toml",
            "[repo]\naudience = \"internal\"\npipeline = \"none\"\n\n[component.fw]\npath = \
             \"fw\"\npipeline = { check = [\"javascript\", \"rust\"], version = [\"cargo\"], \
             build = \"cargo-package\", publish = [\"private-registry\"] }\n",
        ),
        (
            "fw/Cargo.toml",
            "[package]\nname = \"fw\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        ),
        (
            "fw/Cargo.lock",
            "version = 4\n\n[[package]]\nname = \"fw\"\nversion = \"0.0.0\"\n",
        ),
        ("fw/src/lib.rs", "\n"),
        ("unformatted.json", "{}\n"),
        ("fw/main.js", "export {};\n"),
    ])
}

#[test]
fn the_reading_entry_runs_every_reading_check_and_writes_a_table() {
    let repo = unformatted();
    let computer = Computer::new();
    let (text, code) = computer.job(repo.path(), &reading(), &[]);
    assert_eq!(code, 1, "{text}");
    // What is not written yet first, then the programs, then one group per
    // check, then the table.
    let groups: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("::group::"))
        .collect();
    assert_eq!(
        groups,
        [
            "Not written yet",
            "The programs of the reading checks",
            "Check dotenv",
            "Check json",
            "Check markdown",
            "Check toml",
            "Check yaml",
        ],
        "{text}"
    );
    assert!(
        text.contains(
            "::error::The check 'javascript' is not written yet, so the component fw is not checked \
             for it."
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "::error::The publish target 'private-registry' is not written yet, so the component \
             fw is not published there."
        ),
        "{text}"
    );
    assert!(text.contains("json in the repository:"), "{text}");
    assert!(text.contains("[warn] unformatted.json"), "{text}");
    let table = "| Check | repository | component fw |\n\
                 | --- | --- | --- |\n\
                 | dotenv | passed |  |\n\
                 | javascript |  | not written yet |\n\
                 | json | failed |  |\n\
                 | markdown | passed |  |\n\
                 | toml | passed |  |\n\
                 | yaml | passed |  |\n";
    assert!(
        text.contains(&format!("The reading checks:\n{table}")),
        "{text}"
    );
    assert_eq!(
        computer.summary(),
        format!(
            "### Reading checks\n\n{table}\n### Findings\n\n3 errors, 0 warnings\n\n```text\n\
             error: The check 'javascript' is not written yet, so the component fw is not checked \
             for it.\n\
             error: The publish target 'private-registry' is not written yet, so the component \
             fw is not published there.\n\
             error: unformatted.json: not formatted the way Prettier writes it\n```\n"
        )
    );
}

#[test]
fn the_reading_entry_passes_when_every_check_passes_and_runs_none_without_its_programs() {
    let repo = support::repository(&[(".nebensound/repo.toml", support::QUIET)]);
    let computer = Computer::new();
    let (text, code) = computer.job(repo.path(), &reading(), &[]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("Everything the run asks for is written."),
        "{text}"
    );
    assert!(
        !computer.summary().contains("\n- "),
        "{}",
        computer.summary()
    );

    // Without the programs, and nothing to download them with, no check runs.
    let bare = Computer::bare();
    let (text, code) = bare.job(repo.path(), &reading(), &[]);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(
            "::error::The programs of the reading checks could not be set up, so none of them \
             ran."
        ),
        "{text}"
    );
    assert!(!text.contains("::group::Check json"), "{text}");
    assert!(
        bare.summary().contains("| json | not run |"),
        "{}",
        bare.summary()
    );

    // A summary that cannot be written fails the entry.
    let (text, code) = computer.job(
        repo.path(),
        &reading(),
        &[("GITHUB_STEP_SUMMARY", "/nonexistent/folder/summary")],
    );
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::the summary of the run cannot be written to "),
        "{text}"
    );
}

/// A repository with Rust at its root, with a release and a pull request,
/// checked out as GitHub checks one out: the merge commit, detached.
fn rust_pull_request() -> Git {
    let git = Git::new();
    git.write(&[
        (
            ".nebensound/repo.toml",
            "[repo]\naudience = \"public\"\npipeline = { version = [\"cargo\"], check = \
             [\"rust\"], dependabot = [\"cargo\"] }\n",
        ),
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nedition = \"2024\"\n",
        ),
        ("src/lib.rs", "//! A library.\n"),
    ]);
    git.commit("feat: start");
    git.run(&["checkout", "--quiet", "-b", "topic"]);
    git.write(&[("src/lib.rs", "//! A library, changed.\n")]);
    git.commit("wip");
    git.run(&["checkout", "--quiet", "--detach", "main"]);
    git.run(&[
        "merge",
        "--quiet",
        "--no-ff",
        "--message",
        "Merge topic",
        "topic",
    ]);
    git
}

/// The pull request of [`rust_pull_request`], at its root, the entry of its
/// Rust check, and the variables of a pull request.
fn rust_entry() -> (Git, PathBuf, Value, [(&'static str, &'static str); 2]) {
    let git = rust_pull_request();
    let tracked = [".nebensound/repo.toml", "Cargo.toml", "src/lib.rs"];
    let root = fs::canonicalize(git.path()).unwrap();
    let analysis = nebensound_repo::repository::Repository::at(&root)
        .analyse_files(&support::central())
        .unwrap();
    let plan = plan::plan(&analysis, &support::central());
    let tracked: Vec<RelativePath> = tracked.iter().map(|file| path(file)).collect();
    let entries = entry::entries(&plan, &Register::builtin().unwrap(), &tracked, &root);
    let rust = entries[1].to_json();
    assert_eq!(rust["check"], "rust", "{rust}");
    let pull_request = [
        ("NEBENSOUND_PULL_REQUEST", "4"),
        ("NEBENSOUND_TITLE", "fix: change the library"),
    ];
    (git, root, rust, pull_request)
}

#[test]
#[cfg_attr(
    all(target_os = "macos", target_arch = "x86_64"),
    ignore = "cargo-deny, a program of the Rust check, has no build for macOS on Intel, so \
              `setup --pinned rust` fails there"
)]
fn an_executing_entry_sets_up_its_check_and_runs_it() {
    let (_git, root, rust, pull_request) = rust_entry();
    let computer = Computer::new();
    // The toolchain the workspace pins cannot be installed: the check runs
    // and fails, after its program was set up.
    executable(&computer.base.join("refuse"), "");
    let (text, code) = computer.job(&root, &rust, &pull_request);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("Checks: rust\n"), "{text}");
    assert!(text.contains("1 Rust file(s) to check:"), "{text}");
    assert!(text.contains("rustup toolchain install"), "{text}");
}

#[test]
fn the_cargo_cache_is_pruned_after_the_entry_whether_it_passed_or_not() {
    let (_git, root, rust, pull_request) = rust_entry();
    let computer = Computer::new();
    // Without its program, and nothing to download it with, it does not run.
    let bare = Computer::bare();
    let (text, code) = bare.job(&root, &rust, &pull_request);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("Checks: rust\n"), "{text}");
    assert!(!text.contains("Rust file(s) to check"), "{text}");

    // In a run on GitHub Actions the call prunes the Cargo cache after the
    // entry, whether it passed or not, so that the cache step saves what the
    // dependencies built; elsewhere nothing saves a cache, and what Cargo
    // built is left alone.
    fs::write(
        root.join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \
         \"registry+https://github.com/rust-lang/crates.io-index\"\n",
    )
    .unwrap();
    let deps = root.join("target/debug/deps");
    fs::create_dir_all(&deps).unwrap();
    for file in ["libserde-1a.rlib", "demo-2b"] {
        fs::write(deps.join(file), "").unwrap();
    }
    let (text, code) = computer.job(&root, &rust, &pull_request);
    assert_eq!(code, 1, "{text}");
    assert!(!text.contains("::group::The Cargo cache"), "{text}");
    assert!(deps.join("demo-2b").exists());
    let mut on_github = pull_request.to_vec();
    on_github.push(("GITHUB_ACTIONS", "true"));
    let (text, code) = computer.job(&root, &rust, &on_github);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::group::The Cargo cache\ntarget/: took out 1 entries "),
        "{text}"
    );
    assert!(deps.join("libserde-1a.rlib").exists());
    assert!(!deps.join("demo-2b").exists());
}

#[test]
fn an_executing_entry_runs_its_check_once_its_programs_are_set_up() {
    // Every program of the Python check has a build for every computer the
    // register names, so this holds wherever the tests run.
    let git = Git::new();
    let tracked = [".nebensound/repo.toml", "pyproject.toml", "main.py"];
    git.write(&[
        (
            ".nebensound/repo.toml",
            "[repo]\naudience = \"public\"\npipeline = { check = [\"python\"] }\n",
        ),
        (
            "pyproject.toml",
            "[project]\nname = \"demo\"\nversion = \"0.0.0\"\n",
        ),
        ("main.py", "\"\"\"A module.\"\"\"\n"),
    ]);
    git.commit("feat: start");
    let root = fs::canonicalize(git.path()).unwrap();
    let analysis = nebensound_repo::repository::Repository::at(&root)
        .analyse_files(&support::central())
        .unwrap();
    let plan = plan::plan(&analysis, &support::central());
    let tracked: Vec<RelativePath> = tracked.iter().map(|file| path(file)).collect();
    let entries = entry::entries(&plan, &Register::builtin().unwrap(), &tracked, &root);
    let python = entries[1].to_json();
    assert_eq!(python["check"], "python", "{python}");
    let computer = Computer::new();
    executable(
        &computer.base.join("bin/python3"),
        "#!/bin/sh\necho 'Python 3.14.0'\nexit 0\n",
    );
    for name in ["uv", "ruff", "pyright", "coverage"] {
        computer.pin(name, "#!/bin/sh\nexit 0\n");
    }
    // coverage lies in a virtual environment, which counts only while its
    // Python starts.
    let register = Register::builtin().unwrap();
    let coverage = ProgramName::new("coverage").unwrap();
    let environment = computer.environment();
    let dir = find::program_folder(
        environment.folder.as_deref().unwrap(),
        &coverage,
        &register.program[&coverage].version,
    );
    executable(
        &find::environment_python(&dir, false),
        "#!/bin/sh\nexit 0\n",
    );
    let (text, code) = computer.job(&root, &python, &[]);
    assert!(text.contains("Checks: python\n"), "{text}");
    // The check ran, after its programs were set up.
    assert!(text.contains("Nothing is missing.\n"), "{text}");
    assert!(text.contains("1 Python file(s) to check:\n"), "{text}");
    assert_eq!(code, 1, "{text}");
}

/// A repository whose package at the root builds cargo-package, with a pull
/// request, checked out as GitHub checks one out: the merge commit, detached.
fn package_pull_request(manifest: &str) -> Git {
    let git = Git::new();
    git.write(&[
        (
            ".nebensound/repo.toml",
            "[repo]\naudience = \"public\"\npipeline = { version = [\"cargo\"], check = \
             [\"rust\"], build = \"cargo-package\" }\n",
        ),
        ("Cargo.toml", manifest),
        ("src/lib.rs", "//! A library.\n"),
    ]);
    git.commit("feat: start");
    git.run(&["checkout", "--quiet", "-b", "topic"]);
    git.write(&[("src/lib.rs", "//! A library, changed.\n")]);
    git.commit("wip");
    git.run(&["checkout", "--quiet", "--detach", "main"]);
    git.run(&[
        "merge",
        "--quiet",
        "--no-ff",
        "--message",
        "Merge topic",
        "topic",
    ]);
    git
}

#[test]
fn a_build_entry_writes_the_version_of_the_run_and_then_builds() {
    let git = package_pull_request("[package]\nname = \"demo\"\nedition = \"2024\"\n");
    let root = fs::canonicalize(git.path()).unwrap();
    let computer = Computer::new();
    let pull_request = [
        ("NEBENSOUND_PULL_REQUEST", "4"),
        ("NEBENSOUND_TITLE", "fix: change the library"),
    ];
    let (text, code) = computer.job(&root, &package_entry(), &pull_request);
    // The build has nothing to set up, writes the version the pull request's
    // merge would get, and builds; here it fails, since this computer has no
    // rustc.
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("These builds call no program the register pins."),
        "{text}"
    );
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("-pr.4\"\n"), "{manifest}\n{text}");
    let written = text.find("::group::Write the versions").unwrap();
    let built = text
        .find("::group::Install the toolchain the workspace pins")
        .unwrap();
    assert!(written < built, "{text}");

    // After a push to a pre-branch the run builds nothing.
    let (text, code) = computer.job(
        &root,
        &package_entry(),
        &[
            ("NEBENSOUND_EVENT", "push"),
            ("NEBENSOUND_REF", "refs/heads/pre"),
        ],
    );
    assert_eq!(code, 1, "{text}");
    assert!(text.starts_with("the plan holds no such entry: "), "{text}");
}

#[test]
fn a_build_entry_whose_versions_cannot_be_written_builds_nothing() {
    let git = package_pull_request("[package]\nname = \"demo\"\nedition = \"2024\"\n");
    git.write(&[("Cargo.toml", "[workspace]\n")]);
    git.commit("fix: lose the package");
    let root = fs::canonicalize(git.path()).unwrap();
    let computer = Computer::new();
    let (text, code) = computer.job(&root, &package_entry(), &[]);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::The versions could not be written: "),
        "{text}"
    );
    assert!(!text.contains("::group::Install the toolchain"), "{text}");
}

/// A repository whose root selects the writer, the check and the build
/// `asciidoctor` and holds these documents, in one commit.
fn asciidoc_site(files: &[(&str, &[u8])]) -> Git {
    let git = Git::new();
    git.write(&[(
        ".nebensound/repo.toml",
        "[repo]\naudience = \"public\"\npipeline = { version = [\"asciidoc\"], check = \
         [\"asciidoc\"], build = \"asciidoctor\" }\n",
    )]);
    for (file, bytes) in files {
        fs::write(git.path().join(file), bytes).unwrap();
    }
    git.run(&["add", "--all"]);
    git.commit("feat: start");
    git
}

/// The entry of the build `asciidoctor` of the repository.
fn asciidoctor_entry() -> Value {
    json!({"entry": "build", "build": "asciidoctor", "unit": ".", "job": "Build repository",
           "runs-on": "ubuntu-latest", "fetch-depth": 0})
}

#[test]
fn a_build_entry_writes_the_version_into_the_asciidoc_documents_and_then_builds() {
    let git = asciidoc_site(&[("index.adoc", b"= Index\nv9.9.9\n\nBody.\n")]);
    let root = fs::canonicalize(git.path()).unwrap();
    let computer = Computer::new();
    computer.pin("asciidoctor", "{}\n");
    computer.pin("asciidoctor-pdf", "[]\n");
    let pull_request = [
        ("NEBENSOUND_PULL_REQUEST", "4"),
        ("NEBENSOUND_TITLE", "fix: change the site"),
    ];
    let (text, code) = computer.job(&root, &asciidoctor_entry(), &pull_request);
    // Node.js here is no Asciidoctor, so the build fails after the version
    // is written.
    assert_eq!(code, 1, "{text}");
    let document = fs::read_to_string(root.join("index.adoc")).unwrap();
    assert!(
        document.starts_with("= Index\nv9.9.9\n:revnumber: 0.0.1-pr.4\n"),
        "{document}\n{text}"
    );
    let written = text
        .find("::group::Write the versions into the AsciiDoc documents")
        .unwrap();
    let built = text
        .find("::group::Find the documents of the unit")
        .unwrap();
    assert!(written < built, "{text}");
}

#[test]
fn a_build_entry_whose_documents_get_no_version_builds_nothing() {
    let computer = Computer::new();
    computer.pin("asciidoctor", "{}\n");
    computer.pin("asciidoctor-pdf", "[]\n");
    // A document that is not UTF-8 fails at that document.
    let git = asciidoc_site(&[("index.adoc", b"= Caf\xe9\n")]);
    let root = fs::canonicalize(git.path()).unwrap();
    let (text, code) = computer.job(&root, &asciidoctor_entry(), &[]);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error file=index.adoc::index.adoc: not valid AsciiDoc: it is not UTF-8"),
        "{text}"
    );
    assert!(!text.contains("::group::Find the documents"), "{text}");
    // A unit without a document with a title fails by its name.
    let git = asciidoc_site(&[("index.adoc", b"A part.\n")]);
    let root = fs::canonicalize(git.path()).unwrap();
    let (text, code) = computer.job(&root, &asciidoctor_entry(), &[]);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(
            "::error::the repository selects the version writer asciidoc, and holds no \
             AsciiDoc document of its own in which the writer reads a title"
        ),
        "{text}"
    );
    assert!(!text.contains("::group::Find the documents"), "{text}");
}

#[test]
fn a_build_entry_sets_up_its_programs_before_it_builds() {
    let git = Git::new();
    git.write(&[
        (
            ".nebensound/repo.toml",
            "[repo]\naudience = \"public\"\npipeline = { check = [\"dockerfile\"], build = \
             \"docker\" }\n",
        ),
        ("deploy/Dockerfile", "FROM scratch\n"),
    ]);
    git.commit("feat: start");
    let root = fs::canonicalize(git.path()).unwrap();
    let docker = json!({"entry": "build", "build": "docker", "unit": ".",
                        "job": "Build repository", "runs-on": "ubuntu-latest",
                        "fetch-depth": 0});
    let (text, code) = Computer::bare().job(&root, &docker, &[]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("trivy"), "{text}");
    assert!(!text.contains("::group::Write the versions"), "{text}");

    // With Trivy pinned, a unit that selects no version writer builds at
    // once, with nothing written; the build fails here, without Docker.
    let computer = Computer::new();
    computer.pin("trivy", "#!/bin/sh\nexit 0\n");
    let (text, code) = computer.job(&root, &docker, &[]);
    assert_eq!(code, 1, "{text}");
    assert!(!text.contains("::group::Write the versions"), "{text}");
    assert!(
        text.contains("::group::Find the image of the unit"),
        "{text}"
    );
}

/// This repository, as the tool's tests find it.
fn here() -> PathBuf {
    fs::canonicalize(env!("CARGO_MANIFEST_DIR")).unwrap()
}

/// The entries of this repository, as the preparing job hands them on.
fn entries_here() -> Vec<Value> {
    let root = here();
    let analysis = nebensound_repo::repository::Repository::at(&root)
        .analyse_files(&support::central())
        .unwrap();
    assert!(!analysis.failed());
    let plan = plan::plan(&analysis, &support::central());
    let tracked: Vec<RelativePath> = analysis
        .tree
        .files()
        .into_iter()
        .map(|(node, _)| node.path.clone())
        .collect();
    entry::entries(&plan, &Register::builtin().unwrap(), &tracked, &root)
        .iter()
        .map(Entry::to_json)
        .collect()
}

#[test]
fn every_build_and_version_writer_the_tool_carries_out_brings_its_cases() {
    // The xtask holds every folder of cases to the register and runs them;
    // which builds and version writers the tool carries out only the tool
    // knows.
    let register = Register::builtin().unwrap();
    let builds: Vec<&str> = register
        .build
        .keys()
        .map(BuildName::as_str)
        .filter(|name| Build::of(name).is_some())
        .collect();
    assert_eq!(
        builds,
        [
            "asciidoctor",
            "cargo-package",
            "cargo-release",
            "docker",
            "esphome",
            "node-red",
            "platformio",
            "static",
            "typst"
        ]
    );
    let writers = nebensound_repo::writer::WRITTEN.map(|name| ("version", name));
    let owners = builds
        .iter()
        .map(|name| ("build", *name))
        .chain(writers)
        .chain([
            ("target", nebensound_repo::release::crates_io::TARGET),
            ("target", nebensound_repo::release::pages::TARGET),
            ("target", nebensound_repo::release::ghcr::TARGET),
        ]);
    for (category, name) in owners {
        for kind in ["pass", "fail"] {
            let folder = here().join("cases").join(category).join(name).join(kind);
            let cases = fs::read_dir(&folder).map_or(0, Iterator::count);
            assert!(cases > 0, "no case under {}", folder.display());
        }
    }
}

#[test]
fn this_repository_has_a_reading_entry_its_rust_check_and_its_xtask() {
    let entries = entries_here();
    let jobs: Vec<&str> = entries
        .iter()
        .map(|entry| entry["job"].as_str().unwrap())
        .collect();
    assert_eq!(
        jobs,
        ["Check files", "Check rust (repository)", "Check xtask"]
    );
    assert_eq!(entries[0], reading());
}

#[test]
fn the_reading_entry_of_this_repository_runs_through_the_call() {
    let computer = Computer::new();
    let (text, code) = computer.job(&here(), &reading(), &[]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(
        computer.summary(),
        "### Reading checks\n\n\
         | Check | repository |\n\
         | --- | --- |\n\
         | dotenv | passed |\n\
         | json | passed |\n\
         | markdown | passed |\n\
         | toml | passed |\n\
         | yaml | passed |\n"
    );
}

#[test]
fn the_xtask_entry_of_this_repository_runs_through_the_call() {
    let computer = Computer::new();
    let xtask = entries_here().pop().unwrap();
    assert_eq!(xtask["entry"], "xtask");
    let (text, code) = computer.job(&here(), &xtask, &[]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("rustup toolchain install"), "{text}");
    assert!(
        text.contains("cargo xtask check --all with 1.98.1-x86_64-unknown-linux-gnu"),
        "{text}"
    );
    // Nothing is set up for it: rustup provides its toolchain.
    assert!(!text.contains("Checks:"), "{text}");
}
