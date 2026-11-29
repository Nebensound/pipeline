//! The register, the building blocks under `.github/actions/`, the test cases
//! of the checks under `cases/check/` and `nebensound.yml` say the same thing.
//!
//! A check has no block: it is an entry of the register, code of the tool and
//! its test cases, in a folder of its own, `cases/check/<name>/`. Every check
//! the tool runs, one whose register entry names its side (`kind`), has such a
//! folder with at least one passing and one failing case, and every folder
//! there belongs to such a check. The workflow names no check: its jobs of the
//! checks run the entries the preparing job hands on, each the same call of
//! the tool, so a check added to the register and the tool changes no workflow
//! file. A check the register knows and the tool does not run fails by name in
//! the job of the reading checks; that is the tool's, not a list here.
//!
//! A block's directory is named after its register entry, with the category in
//! front: `version-<writer>`, `build-<name>`, `publish-<target>`, the dots of a
//! target turned into hyphens. So the directory is the assignment, and no
//! table has to be kept beside it.
//!
//! Every block belongs to a register entry, and every block of a version
//! writer or a build is called from a step of `nebensound.yml` that is named
//! after the entry and switched on it, in exactly the form the workflow
//! documents for its kind, and in the job of the builds, every version writer
//! above every build. A build step hands its block the plan of phase 0 exactly
//! when the block's `action.yml` declares the input `plan`, since that is when
//! the block's test cases get it. A build the register knows and nobody has
//! written yet has no directory: the step `Not written yet` of the job of the
//! builds fails for it by name, so its list of written builds names exactly
//! the builds that have a block, and stands in the job whose units it fails
//! for. Every block brings its test cases, at least one passing and one
//! failing, and each of its steps carries only the keys a thin block needs
//! ([`BLOCK_STEP_KEYS`]). Beside the blocks lie only the workflow's own
//! machinery ([`MACHINERY`]), which belongs to no register entry; it is called
//! from `nebensound.yml` all the same.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use yaml_rust2::{Yaml, YamlLoader};

use crate::Error;
use crate::action::Action;
use crate::cases::{self, ACTIONS, CHECKS, Case, Expect};

/// The directories under `.github/actions/` that are no building block: the
/// workflow's own machinery.
pub const MACHINERY: &[&str] = &["phase0", "tool"];

/// The register, from the repository root.
pub const REGISTER: &str = "register.toml";

/// The central workflow, from the repository root.
pub const WORKFLOW: &str = ".github/workflows/nebensound.yml";

/// The step that fails for every build without a block.
const NOT_WRITTEN: &str = "Not written yet";

/// The variable of the step [`NOT_WRITTEN`] that lists the written builds.
const WRITTEN_BUILDS: &str = "WRITTEN_BUILDS";

/// The keys of a step that calls a block, in the form `nebensound.yml`
/// documents for it. Any other key changes what the block does in the job:
/// `continue-on-error` keeps the job green whatever the block finds,
/// `timeout-minutes` cuts it short, `env` steers its tools.
const CALL_KEYS: &[&str] = &["if", "name", "uses", "with"];

/// The keys a step of a block may carry: what a thin block needs. Its step is
/// either the call of the tool, a `run` with its `shell` and the block's
/// inputs handed in through `env` rather than written into the script, or an
/// action the block needs, a `uses` with its `with`; `name` names the step in
/// the log, and `id` lets a later step read its outputs, as the upload reads
/// the artifact the build names. Any other key changes what the block does in
/// every caller's job, and no case of the block notices it, since the cases
/// call the tool and not the block's steps: `continue-on-error` keeps the job
/// green whatever the tool finds, and `if` or `working-directory` put a
/// decision or a place into the block instead of the tool.
pub const BLOCK_STEP_KEYS: &[&str] = &["name", "id", "shell", "env", "run", "uses", "with"];

/// The input a step hands a build block: the unit's own path, so that every
/// unit is built where it lies.
const CALL_WITH: (&str, &str) = ("working-directory", "${{ matrix.path }}");

/// The plan of phase 0: the one input of a version writer's block, and the
/// one a step hands a build block beside [`CALL_WITH`] exactly when the block
/// declares the input `plan`: a build that labels what it builds with the
/// unit's version. It says what the commit is, not where or how to build.
const CALL_PLAN: (&str, &str) = ("plan", "${{ needs.declare.outputs.plan }}");

/// The matrix of the build job: one entry per unit that builds in the run.
const BUILD_JOB: &str = "${{ fromJSON(needs.declare.outputs.builds) }}";

/// The form of the step that calls a block of one kind.
#[derive(Debug)]
struct Form {
    /// The job the step stands in, by the `strategy.matrix.include` it runs
    /// on: a step in another job runs for other units, or at another time.
    job: &'static str,
    /// The condition the step is switched on, with `{}` for the entry's name.
    switch: &'static str,
    /// What the step hands the block under `with` in any case.
    with: &'static [(&'static str, &'static str)],
    /// Whether the step hands the block [`CALL_PLAN`] beside `with` exactly
    /// when the block declares the input `plan`.
    planned: bool,
}

/// A version writer writes the versions of the plan before the unit's build,
/// in the build job.
const VERSION: Form = Form {
    job: BUILD_JOB,
    switch: "${{ contains(matrix.writers, '{}') }}",
    with: &[CALL_PLAN],
    planned: false,
};

/// A build runs only when every step before it passed: nothing is built from
/// versions that were not written. It stands in the build job, below every
/// version writer.
const BUILD: Form = Form {
    job: BUILD_JOB,
    switch: "${{ matrix.build == '{}' }}",
    with: &[CALL_WITH],
    planned: true,
};

/// What the comparison found.
#[derive(Debug)]
pub struct Layout {
    /// The building blocks, by directory name.
    pub blocks: Vec<String>,
    /// The checks whose test cases are to run, by name: every folder under
    /// `cases/check/` that belongs to a check the tool runs.
    pub checks: Vec<String>,
    /// Every disagreement, one sentence each.
    pub problems: Vec<String>,
}

/// One folder under `cases/check/`: the test cases of one check.
#[derive(Debug)]
pub struct Folder {
    /// Its name, which is the name of the check.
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
    /// Whether its `action.yml` declares the input `plan`, or why that cannot
    /// be read. Without an `action.yml` it declares nothing; that is reported
    /// on its own.
    pub plan: Result<bool, Error>,
    /// The keys each step of its `action.yml` carries, step by step. None
    /// without an `action.yml` or when it cannot be read, which `plan` says.
    pub steps: Vec<Vec<String>>,
    /// Its test cases.
    pub cases: Result<Vec<Case>, Error>,
}

/// Compares the register, the blocks, the test cases of the checks and
/// `nebensound.yml` of the repository at `root`.
///
/// # Errors
///
/// When one of them cannot be read at all.
pub fn check(root: &Path) -> Result<Layout, Error> {
    let register = read(&root.join(REGISTER))?;
    let workflow = read(&root.join(WORKFLOW))?;
    let directories = directories(&root.join(ACTIONS))?;
    let folders = folders(&root.join(CHECKS))?;
    compare(&register, &workflow, &directories, &folders)
}

fn read(path: &Path) -> Result<String, Error> {
    fs::read_to_string(path)
        .map_err(|error| Error::new(format!("cannot read {}: {error}", path.display())))
}

/// Every directory under `dir`, in the order of their names. A directory
/// without an `action.yml` is listed as well, so that a misspelt file cannot
/// hide a block from the comparison.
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
        .map(|path| {
            let action = path.join("action.yml").is_file();
            let (plan, steps) = if action {
                match Action::load(&path) {
                    Ok(read) => (Ok(read.takes(CALL_PLAN.0)), read.steps),
                    Err(error) => (Err(error), Vec::new()),
                }
            } else {
                (Ok(false), Vec::new())
            };
            Directory {
                name: path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                action,
                plan,
                steps,
                cases: cases::discover(&path.join("tests")),
            }
        })
        .collect();
    found.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(found)
}

/// Every folder under `dir`, the test cases of one check each, in the order
/// of their names. Without `dir` there are none, and a check the tool runs is
/// told that its cases are missing.
///
/// # Errors
///
/// When `dir` exists and cannot be listed.
pub fn folders(dir: &Path) -> Result<Vec<Folder>, Error> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(dir)
        .map_err(|error| Error::new(format!("cannot list {}: {error}", dir.display())))?;
    let mut found: Vec<Folder> = entries
        .map_while(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .map(|path| Folder {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            cases: cases::discover(&path),
        })
        .collect();
    found.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(found)
}

/// A register entry a block can belong to.
#[derive(Debug)]
struct Entry {
    category: &'static str,
    name: String,
}

/// What the register says to the layout: every block name it allows, with
/// its entry, the entries whose block names fall together, and the checks
/// the tool runs, those whose entry names their side.
struct Entries {
    blocks: BTreeMap<String, Entry>,
    clashes: Vec<String>,
    checks: BTreeSet<String>,
}

fn entries(register: &str) -> Result<Entries, Error> {
    let table: toml::Table = register
        .parse()
        .map_err(|error| Error::new(format!("the register is no TOML: {error}")))?;
    let mut blocks: BTreeMap<String, Entry> = BTreeMap::new();
    let mut clashes = Vec::new();
    for (category, prefix) in [
        ("version", "version"),
        ("build", "build"),
        ("target", "publish"),
    ] {
        let names: Vec<String> = table
            .get(category)
            .and_then(toml::Value::as_table)
            .map(|names| names.keys().cloned().collect())
            .unwrap_or_default();
        for name in names {
            let block = format!("{prefix}-{}", name.replace('.', "-"));
            let entry = Entry { category, name };
            if let Some(earlier) = blocks.get(&block) {
                clashes.push(format!(
                    "the {} `{}` and the {} `{}` would both be the block `{block}`",
                    earlier.category, earlier.name, entry.category, entry.name
                ));
            } else {
                blocks.insert(block, entry);
            }
        }
    }
    let checks = table
        .get("check")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flatten()
        .filter(|(_, check)| check.get("kind").is_some())
        .map(|(name, _)| name.clone())
        .collect();
    Ok(Entries {
        blocks,
        clashes,
        checks,
    })
}

/// A step of `nebensound.yml` that calls a block.
#[derive(Debug)]
struct Call {
    block: String,
    /// The key of the job the step stands in.
    job: String,
    /// The `strategy.matrix.include` of that job; read empty when it is no
    /// text.
    matrix: String,
    /// The step's place in its job, from 0.
    place: usize,
    name: String,
    condition: String,
    /// Every key of the step, in order; a key that is no text reads empty.
    keys: Vec<String>,
    /// What the step hands the block under `with`; a key or value that is no
    /// text reads empty.
    with: Vec<(String, String)>,
}

/// What `nebensound.yml` says about the blocks.
#[derive(Debug)]
struct Calls {
    /// The steps that call a block.
    steps: Vec<Call>,
    /// The list of written builds, or why there is none.
    builds: Result<Vec<String>, String>,
    /// Every list of written builds that stands outside the job of the
    /// builds, one sentence each.
    misplaced: Vec<String>,
}

/// The steps that call a block, and the list of written builds.
fn calls(workflow: &str) -> Result<Calls, Error> {
    let documents = YamlLoader::load_from_str(workflow)
        .map_err(|error| Error::new(format!("nebensound.yml is no YAML: {error}")))?;
    let Some(jobs) = documents
        .first()
        .and_then(|document| document["jobs"].as_hash())
    else {
        return Err(Error::new("nebensound.yml has no jobs".to_owned()));
    };
    let mut found = Vec::new();
    let mut builds = Vec::new();
    let mut misplaced = Vec::new();
    let string = |yaml: &Yaml| yaml.as_str().unwrap_or_default().to_owned();
    for (key, job) in jobs {
        let matrix = string(&job["strategy"]["matrix"]["include"]);
        for (place, step) in job["steps"].as_vec().into_iter().flatten().enumerate() {
            let text = |key: &str| step[key].as_str().unwrap_or_default().to_owned();
            if let Some(block) = text("uses").strip_prefix("$/.github/actions/") {
                found.push(Call {
                    block: block.to_owned(),
                    job: string(key),
                    matrix: matrix.clone(),
                    place,
                    name: text("name"),
                    condition: text("if"),
                    keys: step
                        .as_hash()
                        .into_iter()
                        .flat_map(|hash| hash.keys().map(string))
                        .collect(),
                    with: step["with"]
                        .as_hash()
                        .into_iter()
                        .flat_map(|hash| {
                            hash.iter().map(|(key, value)| (string(key), string(value)))
                        })
                        .collect(),
                });
            }
            let written = &step["env"][WRITTEN_BUILDS];
            if text("name") == NOT_WRITTEN && !written.is_badvalue() {
                builds.push(string(written));
                if matrix.trim() != BUILD_JOB {
                    misplaced.push(format!(
                        "nebensound.yml lists the written builds in `{NOT_WRITTEN}` of a job \
                         whose matrix is not `{BUILD_JOB}`: the units that run the builds would \
                         not fail for one without a block"
                    ));
                }
            }
        }
    }
    Ok(Calls {
        steps: found,
        builds: listed(&builds, NOT_WRITTEN, WRITTEN_BUILDS, "builds"),
        misplaced,
    })
}

/// The one list of written names that the steps named `step` hold in the
/// variable `variable`, or why there is none.
fn listed(lists: &[String], step: &str, variable: &str, what: &str) -> Result<Vec<String>, String> {
    match lists {
        [list] => serde_json::from_str::<Vec<String>>(list).map_err(|error| {
            format!("the list of written {what} in `{step}` is no JSON list of names: {error}")
        }),
        _ => Err(format!(
            "nebensound.yml has {} steps named `{step}` that list the written {what} in \
             `{variable}`, and needs exactly one",
            lists.len()
        )),
    }
}

/// The names a list holds, or none, with why it is missing among `problems`.
fn names_of(list: Result<Vec<String>, String>, problems: &mut Vec<String>) -> BTreeSet<String> {
    match list {
        Ok(list) => list.into_iter().collect(),
        Err(problem) => {
            problems.push(problem);
            BTreeSet::new()
        }
    }
}

/// Compares the four.
///
/// # Errors
///
/// When the register is no TOML, or `nebensound.yml` no workflow.
pub fn compare(
    register: &str,
    workflow: &str,
    directories: &[Directory],
    folders: &[Folder],
) -> Result<Layout, Error> {
    let Entries {
        blocks: entries,
        clashes: mut problems,
        checks: runs,
    } = entries(register)?;
    let Calls {
        steps: calls,
        builds,
        misplaced,
    } = calls(workflow)?;
    problems.extend(misplaced);
    let builds = names_of(builds, &mut problems);
    let names: BTreeSet<&str> = directories.iter().map(|dir| dir.name.as_str()).collect();
    let mut blocks = Vec::new();

    for dir in directories {
        let name = dir.name.as_str();
        if !dir.action {
            problems.push(format!("`{name}` has no action.yml"));
        }
        let called: Vec<&Call> = calls.iter().filter(|call| call.block == name).collect();
        if MACHINERY.contains(&name) {
            if called.is_empty() {
                problems.push(format!("`{name}` is never called from nebensound.yml"));
            }
            continue;
        }
        if let Some(check) = name.strip_prefix("check-") {
            problems.push(format!(
                "`{name}` is a building block of a check, and a check has none: it is an entry \
                 of the register, code of the tool and its test cases under {CHECKS}/{check}/"
            ));
            continue;
        }
        let Some(entry) = entries.get(name) else {
            problems.push(format!(
                "`{name}` belongs to no register entry, and it is no machinery of the workflow \
                 ({})",
                MACHINERY.join(", ")
            ));
            continue;
        };
        blocks.push(name.to_owned());
        let form = match entry.category {
            "version" => &VERSION,
            "build" => &BUILD,
            category => {
                problems.push(format!(
                    "`{name}` is a block for the {category} `{}`, and the xtask knows only how \
                     a version writer and a build are called and tested; it has to learn the \
                     other kind first",
                    entry.name
                ));
                continue;
            }
        };
        problems.extend(held(name, &entry.name, form, &dir.plan, &called));
        problems.extend(foreign_keys(name, &dir.steps));
        if entry.category == "build" && !builds.contains(&entry.name) {
            problems.push(format!(
                "`{name}` exists, but `{NOT_WRITTEN}` still fails for `{}`",
                entry.name
            ));
        }
        problems.extend(without_kind(&dir.cases, &format!("`{name}`"), "tests"));
    }
    problems.extend(order(&entries, &calls));
    for call in &calls {
        if !names.contains(call.block.as_str()) {
            problems.push(format!(
                "nebensound.yml calls `{}`, which does not exist",
                call.block
            ));
        }
    }
    for name in builds
        .iter()
        .filter(|name| !names.contains(format!("build-{name}").as_str()))
    {
        problems.push(format!(
            "`{NOT_WRITTEN}` counts the build `{name}` as written, but it has no block"
        ));
    }
    let (checks, cases) = held_cases(&runs, folders);
    problems.extend(cases);
    Ok(Layout {
        blocks,
        checks,
        problems,
    })
}

/// The checks whose cases are to run, and what is wrong with the folders of
/// the cases: a check the tool runs (`runs`) without a folder, a folder of a
/// check the tool does not run, and a folder without a passing or a failing
/// case.
fn held_cases(runs: &BTreeSet<String>, folders: &[Folder]) -> (Vec<String>, Vec<String>) {
    let mut problems = Vec::new();
    let mut checks = Vec::new();
    let found: BTreeSet<&str> = folders.iter().map(|folder| folder.name.as_str()).collect();
    for name in runs.iter().filter(|name| !found.contains(name.as_str())) {
        problems.push(format!(
            "the check `{name}` has no test cases: they belong under {CHECKS}/{name}/pass/ and \
             {CHECKS}/{name}/fail/"
        ));
    }
    for folder in folders {
        let name = &folder.name;
        if !runs.contains(name) {
            problems.push(format!(
                "{CHECKS}/{name}/ belongs to no check the tool runs: the register has no check \
                 `{name}` that names its side"
            ));
            continue;
        }
        checks.push(name.clone());
        problems.extend(without_kind(
            &folder.cases,
            &format!("the check `{name}`"),
            &format!("{CHECKS}/{name}"),
        ));
    }
    (checks, problems)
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
            format!("{what} has no {kind} test case under {place}/{folder}/")
        })
        .collect()
}

/// Every step of the block `name` that carries a key outside
/// [`BLOCK_STEP_KEYS`], one sentence each.
fn foreign_keys<'a>(name: &'a str, steps: &'a [Vec<String>]) -> impl Iterator<Item = String> + 'a {
    steps.iter().enumerate().filter_map(move |(index, keys)| {
        let foreign: Vec<&str> = keys
            .iter()
            .map(String::as_str)
            .filter(|key| !BLOCK_STEP_KEYS.contains(key))
            .collect();
        (!foreign.is_empty()).then(|| {
            format!(
                "step {} of `{name}` carries `{}`: a step of a block carries only `{}`",
                index + 1,
                foreign.join("`, `"),
                BLOCK_STEP_KEYS.join("`, `")
            )
        })
    })
}

/// What is wrong with the steps that call the block `name` of the entry
/// `entry`: none at all, or one that is not in the form its kind documents.
/// `plan` says whether the block declares the input `plan`, or why that
/// cannot be told.
fn held(
    name: &str,
    entry: &str,
    form: &Form,
    plan: &Result<bool, Error>,
    called: &[&Call],
) -> Vec<String> {
    let mut problems = Vec::new();
    // An action.yml that cannot be read leaves open whether the block takes
    // the plan, so the step may hand it or not.
    let plan = match plan {
        Ok(plan) => Some(*plan),
        Err(error) => {
            problems.push(error.to_string());
            None
        }
    };
    // The whole condition, as nebensound.yml documents it: a substring
    // would let `!contains(…)` or `contains(…) || true` through.
    let switch = form.switch.replace("{}", entry);
    if called.is_empty() {
        problems.push(format!("`{name}` is never called from nebensound.yml"));
    }
    if called.iter().any(|call| call.matrix.trim() != form.job) {
        problems.push(format!(
            "nebensound.yml calls `{name}` from a job whose matrix is not `{}`",
            form.job
        ));
    }
    if called
        .iter()
        .any(|call| call.name != entry || call.condition.trim() != switch)
    {
        problems.push(format!(
            "nebensound.yml calls `{name}` from a step that is not named `{entry}` and \
             switched on it with `{switch}`"
        ));
    }
    // What the step hands the block, with the plan or without it.
    let handed = |plan: bool| {
        let mut with = form.with.to_vec();
        if plan {
            with.push(CALL_PLAN);
        }
        with.sort_unstable();
        with
    };
    // A block that takes the plan and does not get it runs without it on
    // GitHub, while its test cases get it; one that gets it and does not take
    // it is handed an input nobody reads.
    let allowed: Vec<Vec<(&str, &str)>> = match (form.planned, plan) {
        (false, _) => vec![handed(false)],
        (true, Some(plan)) => vec![handed(plan)],
        (true, None) => vec![handed(false), handed(true)],
    };
    let mut planless = BTreeSet::new();
    let mut unplanned = BTreeSet::new();
    let mut other = false;
    // The rest of the step as well: a block can be silenced through any
    // other key just as through its switch, and pointed at the root
    // instead of the unit through its input.
    for call in called {
        let mut keys: Vec<&str> = call.keys.iter().map(String::as_str).collect();
        keys.sort_unstable();
        let mut with: Vec<(&str, &str)> = call
            .with
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        with.sort_unstable();
        if keys == CALL_KEYS && allowed.contains(&with) {
            continue;
        }
        match plan {
            Some(true) if form.planned && keys == CALL_KEYS && with == handed(false) => {
                planless.insert(call.name.as_str());
            }
            Some(false) if form.planned && keys == CALL_KEYS && with == handed(true) => {
                unplanned.insert(call.name.as_str());
            }
            _ => other = true,
        }
    }
    problems.extend(planless.into_iter().map(|step| {
        format!(
            "the step `{step}` of nebensound.yml hands `{name}` no plan, though its action.yml \
             declares the input `plan`: the step hands it `{}: {}` as well",
            CALL_PLAN.0, CALL_PLAN.1
        )
    }));
    problems.extend(unplanned.into_iter().map(|step| {
        format!(
            "the step `{step}` of nebensound.yml hands `{name}` the plan, though its action.yml \
             declares no input `plan`: the step hands it no `{}`",
            CALL_PLAN.0
        )
    }));
    if other {
        let pairs = |pairs: &Vec<(&str, &str)>| {
            pairs
                .iter()
                .map(|(key, value)| format!("`{key}: {value}`"))
                .collect::<Vec<_>>()
                .join(" and ")
        };
        let allowed: Vec<String> = allowed.iter().map(pairs).collect();
        problems.push(format!(
            "nebensound.yml calls `{name}` from a step with other keys than `{}`, or that \
             hands it other than {}",
            CALL_KEYS.join("`, `"),
            allowed.join(", or ")
        ));
    }
    problems
}

/// Every version writer that a job calls below a build: the build would
/// package what Git holds instead of the version of the run. Each pair of
/// blocks is named once per job.
fn order(entries: &BTreeMap<String, Entry>, calls: &[Call]) -> BTreeSet<String> {
    let of = |category: &str| {
        calls
            .iter()
            .filter(|call| {
                entries
                    .get(&call.block)
                    .is_some_and(|entry| entry.category == category)
            })
            .collect::<Vec<&Call>>()
    };
    let writers = of("version");
    let builds = of("build");
    writers
        .iter()
        .flat_map(|writer| {
            builds
                .iter()
                .filter(|build| build.job == writer.job && build.place < writer.place)
                .map(|build| {
                    format!(
                        "nebensound.yml calls `{}` below `{}` in the job `{}`: every version \
                         writer stands before every build",
                        writer.block, build.block, writer.job
                    )
                })
        })
        .collect()
}
