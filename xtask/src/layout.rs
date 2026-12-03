//! The register, the workflow's machinery under `.github/actions/`, the test
//! cases under `cases/` and `nebensound.yml` say the same thing.
//!
//! A check, a build and a version writer have no building block: each is an
//! entry of the register, code of the tool and its test cases, in a folder of
//! its own named after the register's category and the entry,
//! `cases/<category>/<name>/` ([`CATEGORIES`]). Every check the tool runs, one
//! whose register entry names its side (`kind`), has such a folder with at
//! least one passing and one failing case, and every folder under
//! `cases/check/` belongs to such a check. Every folder under `cases/build/`,
//! `cases/version/` and `cases/target/` belongs to a build, a version writer
//! or a publish target of the register and holds a passing and a failing
//! case; that every build, version writer and publish target the tool carries
//! out with cases has its folder, the tool's own tests hold, since only the
//! tool knows which it carries out. Nothing else stands under
//! `cases/`.
//!
//! The workflow names no check and no build: its jobs run the entries the
//! preparing job hands on, each the same call of the tool, so a check or a
//! build added to the register and the tool changes no workflow file. What
//! the register knows and the tool does not carry out fails by name in the
//! job of the reading checks; that is the tool's, not a list here.
//!
//! Under `.github/actions/` lies only the workflow's own machinery
//! ([`MACHINERY`]), each with its `action.yml` and called from
//! `nebensound.yml`, which calls nothing else there.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use yaml_rust2::YamlLoader;

use crate::Error;
use crate::cases::{self, CASES, Case, Expect, Owner};

/// Where the workflow's machinery lies, from the repository root.
pub const ACTIONS: &str = ".github/actions";

/// The directories under `.github/actions/`: the workflow's own machinery,
/// which belongs to no register entry.
pub const MACHINERY: &[&str] = &["phase0", "tool"];

/// The categories of the register whose entries bring test cases, each a
/// folder under `cases/`.
pub const CATEGORIES: &[&str] = &["check", "version", "build", "target"];

/// The register, from the repository root.
pub const REGISTER: &str = "register.toml";

/// The central workflow, from the repository root.
pub const WORKFLOW: &str = ".github/workflows/nebensound.yml";

/// What the comparison found.
#[derive(Debug)]
pub struct Layout {
    /// The owners whose test cases are to run: every folder under `cases/`
    /// that belongs to a check the tool runs, a version writer or a build of
    /// the register, in the order of [`CATEGORIES`] and each category in the
    /// order of their names.
    pub owners: Vec<Owner>,
    /// Every disagreement, one sentence each.
    pub problems: Vec<String>,
}

/// One folder under `cases/<category>/`: the test cases of one entry.
#[derive(Debug)]
pub struct Folder {
    /// The category it stands under.
    pub category: String,
    /// Its name, which is the name of the entry.
    pub name: String,
    /// Its test cases.
    pub cases: Result<Vec<Case>, Error>,
}

/// One directory under `.github/actions/`.
#[derive(Debug)]
pub struct Directory {
    /// Its name.
    pub name: String,
    /// Whether it holds an `action.yml`.
    pub action: bool,
}

/// Compares the register, the machinery, the test cases and `nebensound.yml`
/// of the repository at `root`.
///
/// # Errors
///
/// When one of them cannot be read at all.
pub fn check(root: &Path) -> Result<Layout, Error> {
    let register = read(&root.join(REGISTER))?;
    let workflow = read(&root.join(WORKFLOW))?;
    let directories = directories(&root.join(ACTIONS))?;
    let (folders, strays) = folders(&root.join(CASES))?;
    compare(&register, &workflow, &directories, &folders, &strays)
}

fn read(path: &Path) -> Result<String, Error> {
    fs::read_to_string(path)
        .map_err(|error| Error::new(format!("cannot read {}: {error}", path.display())))
}

/// The entries of `dir` by name, each with whether it is a directory, in the
/// order of their names, those [`cases::LEFT_BEHIND`] names left out; none
/// when `dir` does not exist.
fn names(dir: &Path) -> Result<Vec<(String, bool)>, Error> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(dir)
        .map_err(|error| Error::new(format!("cannot list {}: {error}", dir.display())))?;
    let mut found: Vec<(String, bool)> = entries
        .map_while(Result::ok)
        .map(|entry| entry.path())
        .map(|path| {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            (name, path.is_dir())
        })
        .filter(|(name, _)| !cases::LEFT_BEHIND.contains(&name.as_str()))
        .collect();
    found.sort();
    Ok(found)
}

/// Every directory under `dir`, in the order of their names. A directory
/// without an `action.yml` is listed as well, so that a misspelt file cannot
/// hide it from the comparison.
///
/// # Errors
///
/// When `dir` cannot be listed.
pub fn directories(dir: &Path) -> Result<Vec<Directory>, Error> {
    let entries = fs::read_dir(dir)
        .map_err(|error| Error::new(format!("cannot list {}: {error}", dir.display())))?;
    let mut found: Vec<Directory> = entries
        .map_while(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .map(|path| Directory {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            action: path.join("action.yml").is_file(),
        })
        .collect();
    found.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(found)
}

/// Every folder under `dir/<category>/` for each of the [`CATEGORIES`], the
/// test cases of one entry each, in that order and each category in the order
/// of their names; and every other entry of `dir`, by name. Without `dir`
/// there are none, and a check the tool runs is told that its cases are
/// missing.
///
/// # Errors
///
/// When `dir` or the folder of a category exists and cannot be listed.
pub fn folders(dir: &Path) -> Result<(Vec<Folder>, Vec<String>), Error> {
    let strays = names(dir)?
        .into_iter()
        .filter(|(name, is_dir)| !*is_dir || !CATEGORIES.contains(&name.as_str()))
        .map(|(name, _)| name)
        .collect();
    let mut found = Vec::new();
    for category in CATEGORIES {
        let place = dir.join(category);
        for (name, is_dir) in names(&place)? {
            if is_dir {
                found.push(Folder {
                    category: (*category).to_owned(),
                    cases: cases::discover(&place.join(&name)),
                    name,
                });
            }
        }
    }
    Ok((found, strays))
}

/// What the register says to the layout: the checks the tool runs, those
/// whose entry names their side, and the names of the version writers, of
/// the builds and of the publish targets.
struct Entries {
    checks: BTreeSet<String>,
    versions: BTreeSet<String>,
    builds: BTreeSet<String>,
    targets: BTreeSet<String>,
}

fn entries(register: &str) -> Result<Entries, Error> {
    let table: toml::Table = register
        .parse()
        .map_err(|error| Error::new(format!("the register is no TOML: {error}")))?;
    let category = |name: &str| {
        table
            .get(name)
            .and_then(toml::Value::as_table)
            .into_iter()
            .flatten()
    };
    Ok(Entries {
        checks: category("check")
            .filter(|(_, check)| check.get("kind").is_some())
            .map(|(name, _)| name.clone())
            .collect(),
        versions: category("version").map(|(name, _)| name.clone()).collect(),
        builds: category("build").map(|(name, _)| name.clone()).collect(),
        targets: category("target").map(|(name, _)| name.clone()).collect(),
    })
}

/// The actions under `.github/actions/` that `nebensound.yml` calls, by
/// directory name, each once.
fn calls(workflow: &str) -> Result<BTreeSet<String>, Error> {
    let documents = YamlLoader::load_from_str(workflow)
        .map_err(|error| Error::new(format!("nebensound.yml is no YAML: {error}")))?;
    let Some(jobs) = documents
        .first()
        .and_then(|document| document["jobs"].as_hash())
    else {
        return Err(Error::new("nebensound.yml has no jobs".to_owned()));
    };
    Ok(jobs
        .values()
        .flat_map(|job| job["steps"].as_vec().into_iter().flatten())
        .filter_map(|step| step["uses"].as_str())
        .filter_map(|uses| uses.strip_prefix("$/.github/actions/"))
        .map(str::to_owned)
        .collect())
}

/// Compares the four: the register, the directories under
/// `.github/actions/`, the folders of the test cases with every other entry
/// under `cases/` (`strays`), and `nebensound.yml`.
///
/// # Errors
///
/// When the register is no TOML, or `nebensound.yml` no workflow.
pub fn compare(
    register: &str,
    workflow: &str,
    directories: &[Directory],
    folders: &[Folder],
    strays: &[String],
) -> Result<Layout, Error> {
    let entries = entries(register)?;
    let called = calls(workflow)?;
    let mut problems = Vec::new();
    for dir in directories {
        let name = dir.name.as_str();
        if !MACHINERY.contains(&name) {
            problems.push(refused(name));
            continue;
        }
        if !dir.action {
            problems.push(format!("`{name}` has no action.yml"));
        }
        if !called.contains(name) {
            problems.push(format!("`{name}` is never called from nebensound.yml"));
        }
    }
    let names: BTreeSet<&str> = directories.iter().map(|dir| dir.name.as_str()).collect();
    for action in called
        .iter()
        .filter(|action| !names.contains(action.as_str()))
    {
        problems.push(format!(
            "nebensound.yml calls `{action}`, which does not exist"
        ));
    }
    let categories: Vec<String> = CATEGORIES
        .iter()
        .map(|category| format!("{category}/"))
        .collect();
    for stray in strays {
        problems.push(format!(
            "{CASES}/{stray} is no folder of a category whose entries bring test cases: under \
             {CASES}/ stand only {}",
            categories.join(", ")
        ));
    }
    let (owners, cases) = held_cases(&entries, folders);
    problems.extend(cases);
    Ok(Layout { owners, problems })
}

/// Why a directory under `.github/actions/` that is no machinery is refused.
/// A check, a version writer, a build and a publish target have no building
/// block, and a directory named like one is told so.
fn refused(name: &str) -> String {
    let entry = [
        ("check-", "check"),
        ("version-", "version writer"),
        ("build-", "build"),
        ("publish-", "publish target"),
    ]
    .into_iter()
    .find_map(|(prefix, what)| name.strip_prefix(prefix).map(|rest| (what, rest)));
    match entry {
        Some((what, rest)) => format!(
            "`{name}` is a building block of the {what} `{rest}`, and a {what} has none: it is \
             an entry of the register and code of the tool, which the call of a job carries out"
        ),
        None => format!(
            "`{name}` is no machinery of the workflow ({}), and nothing else lies under \
             {ACTIONS}/",
            MACHINERY.join(", ")
        ),
    }
}

/// The owners whose cases are to run, and what is wrong with the folders of
/// the cases: a check the tool runs without a folder, a folder of a check the
/// tool does not run or of a version writer or a build the register does not
/// know, and a folder without a passing or a failing case.
fn held_cases(entries: &Entries, folders: &[Folder]) -> (Vec<Owner>, Vec<String>) {
    let mut problems = Vec::new();
    let mut owners = Vec::new();
    let found: BTreeSet<&str> = folders
        .iter()
        .filter(|folder| folder.category == "check")
        .map(|folder| folder.name.as_str())
        .collect();
    for name in entries
        .checks
        .iter()
        .filter(|name| !found.contains(name.as_str()))
    {
        problems.push(format!(
            "the check `{name}` has no test cases: they belong under {CASES}/check/{name}/pass/ \
             and {CASES}/check/{name}/fail/"
        ));
    }
    for folder in folders {
        let name = &folder.name;
        let place = format!("{CASES}/{}/{name}", folder.category);
        let (known, owner, what) = match folder.category.as_str() {
            "check" => (
                &entries.checks,
                Owner::Check(name.clone()),
                "check the tool runs: the register has no check of that name that names its side",
            ),
            "version" => (
                &entries.versions,
                Owner::Version(name.clone()),
                "version writer: the register has none of that name",
            ),
            "build" => (
                &entries.builds,
                Owner::Build(name.clone()),
                "build: the register has none of that name",
            ),
            _ => (
                &entries.targets,
                Owner::Target(name.clone()),
                "publish target: the register has none of that name",
            ),
        };
        if !known.contains(name) {
            problems.push(format!("{place}/ belongs to no {what}"));
            continue;
        }
        problems.extend(without_kind(&folder.cases, &owner.label(), &place));
        owners.push(owner);
    }
    (owners, problems)
}

/// What is wrong with the cases of `what`, which lie under `place`: they
/// cannot be read, or there is no passing or no failing one among them.
fn without_kind(cases: &Result<Vec<Case>, Error>, what: &str, place: &str) -> Vec<String> {
    let cases = match cases {
        Ok(cases) => cases,
        Err(error) => return vec![error.to_string()],
    };
    [("passing", false), ("failing", true)]
        .into_iter()
        .filter(|(_, failing)| {
            !cases
                .iter()
                .any(|case| matches!(case.expect, Expect::Fail(_)) == *failing)
        })
        .map(|(kind, failing)| {
            let folder = if failing { "fail" } else { "pass" };
            format!("the {what} has no {kind} test case under {place}/{folder}/")
        })
        .collect()
}
