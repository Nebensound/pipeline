//! The publish target `crates.io`: the `.crate` file a unit's build handed on,
//! uploaded to crates.io with the registry's publish call, by the tool itself.
//!
//! Nothing is packaged here and no toolchain runs: the file is the one the
//! build `cargo-package` packaged and tested in a job without a token, and the
//! stage reads it as data ([`super::crate_file`]). The token is a short-lived
//! one that Trusted Publishing gives the job `Publish`; it reaches the stage as
//! the variable [`TOKEN`] and curl on its standard input, never a command
//! line.
//!
//! Before anything is written, for every unit to release that publishes here
//! (`prepare`):
//!
//! - a pre-release is not uploaded, and the stage says so: crates.io receives
//!   full releases from `main` only;
//! - a unit whose release is published already takes nothing from crates.io
//!   and asks nothing of it: a release is published only after its crate is
//!   in the index with its checksum;
//! - the artifact of its build is there, of this version and this commit, no
//!   larger than a crate may be, and holds a crate of this version, whose
//!   name is the
//!   `package.name` of the unit's `Cargo.toml` at the commit ([`with_packages`])
//!   and a valid name of a crate;
//! - the token is there;
//! - the environment [`ENVIRONMENT`] is limited to the branch `main` and
//!   nothing else, which binds a publication that cannot be taken back to a
//!   reviewed branch;
//! - crates.io knows the crate, since Trusted Publishing cannot create one,
//!   under exactly its name, letter for letter;
//! - its version is above every version crates.io holds, yanked ones
//!   included, unless crates.io holds this very version with the same
//!   checksum, as after an earlier attempt; the index is read whole, and a
//!   line of it that does not read fails the stage;
//! - every version it requires of a normal or a build dependency exists on
//!   crates.io and is not yanked, or is uploaded earlier in the same run: a
//!   unit goes after every unit it requires. A dev-dependency neither orders
//!   nor needs its version, since nothing that uses the crate resolves it;
//!   only its crate has to be one crates.io knows.
//!
//! Then, between the drafts and the publishing of the releases, every crate is
//! uploaded in that order, one after the other, without waiting for the index
//! in between: crates.io asks of a dependency only that its crate exists.
//! Only a plain success counts: a refusal, or a success that carries errors,
//! fails the upload. The token lives 30 minutes, so no upload starts once
//! [`UPLOADS_WITHIN`] has passed since the stage began. Then the stage waits
//! once, a bounded time ([`Wait`]), for the index to list every crate with the
//! SHA-256 of its file as its `cksum`; an answer of the index that can pass
//! (none at all, or a status of the 5xx kind) counts as one more attempt.
//! Every request has a limit of time ([`INDEX_TIME`], [`UPLOAD_TIME`]). An
//! upload that fails ends the stage; what went up before stands, and a re-run
//! takes up from there.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use semver::{Version, VersionReq};
use serde_json::Value;

use super::crate_file::{self, Crate};
use super::curl::{self, Body, Service};
use super::github::{Deployable, refused};
use super::{Artifacts, Declared, Existing, GitHub, Planned, Report, assets, published};
use crate::build::cargo_package::encoded;

/// The publish target this module is, as the register names it.
pub const TARGET: &str = crate::publishable::CRATES_IO;

/// Where the registry's web API answers.
pub const API: &str = "https://crates.io";

/// Where the sparse index of crates.io answers.
pub const INDEX: &str = "https://index.crates.io";

/// The variable that names another address of the web API, for a double of
/// it in a test.
pub const API_VARIABLE: &str = "NEBENSOUND_CRATES_IO_API";

/// The variable that names another address of the sparse index, for a double
/// of it in a test.
pub const INDEX_VARIABLE: &str = "NEBENSOUND_CRATES_IO_INDEX";

/// The variable the token of the run reaches the stage in.
pub const TOKEN: &str = "CRATES_IO_TOKEN";

/// The environment the job `Publish` runs in when it publishes to crates.io.
pub const ENVIRONMENT: &str = "stable";

/// The one branch the environment may admit.
pub const BRANCH: &str = "main";

/// How long the stage waits for the index after an upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wait {
    /// How long it goes on asking: after this, the attempt under way is the
    /// last.
    pub within: Duration,
    /// How long it waits between two attempts.
    pub interval: Duration,
}

impl Wait {
    /// What a run waits: five minutes, asking every ten seconds.
    pub const RUN: Self = Self {
        within: Duration::from_secs(300),
        interval: Duration::from_secs(10),
    };
}

/// How long a request of the index may take at most, in seconds.
pub const INDEX_TIME: u64 = 30;

/// How long the publish call may take at most, in seconds: crates.io takes a
/// crate of at most 10 MiB.
pub const UPLOAD_TIME: u64 = 120;

/// How to reach crates.io.
#[derive(Clone, PartialEq, Eq)]
pub struct Registry {
    /// The address of the web API, without a slash at the end.
    pub api: String,
    /// The address of the sparse index, without a slash at the end.
    pub index: String,
    /// The token of the run; [`None`] when the run holds none.
    pub token: Option<String>,
    /// Where curl is looked for: the `PATH`.
    pub search_path: OsString,
    /// How long to wait for the index after an upload.
    pub wait: Wait,
    /// Where the body of an upload is written, in a folder of its own.
    pub scratch: PathBuf,
    /// How long after the stage began an upload may still start.
    pub uploads_within: Duration,
    /// The clock the stage reads that time on.
    pub clock: Clock,
}

/// The time since the stage began: the clock of the computer, or, for a
/// test, one that moves on by a fixed step at every reading.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Clock {
    /// The step of a test's clock; [`None`] for the computer's.
    step: Option<Duration>,
    /// How often it was read.
    readings: Cell<u32>,
    /// When it was first read, on the computer's clock.
    began: Cell<Option<Instant>>,
}

impl Clock {
    /// A clock that moves on by `step` at every reading, the first reading
    /// at nought.
    #[must_use]
    pub fn stepping(step: Duration) -> Self {
        Self {
            step: Some(step),
            ..Self::default()
        }
    }

    /// The time since the first reading, which starts it.
    pub fn elapsed(&self) -> Duration {
        let readings = self.readings.get();
        self.readings.set(readings.saturating_add(1));
        if let Some(step) = self.step {
            return step.saturating_mul(readings);
        }
        let began = self.began.get().unwrap_or_else(Instant::now);
        self.began.set(Some(began));
        began.elapsed()
    }
}

/// How long after the stage began an upload may still start in a run: the
/// token of Trusted Publishing lives 30 minutes, and an upload takes at most
/// [`UPLOAD_TIME`].
pub const UPLOADS_WITHIN: Duration = Duration::from_mins(25);

impl std::fmt::Debug for Registry {
    // The token is shown as stars, so that no `{:?}` puts it in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry")
            .field("api", &self.api)
            .field("index", &self.index)
            .field("token", &self.token.as_ref().map(|_| "***"))
            .field("search_path", &self.search_path)
            .field("wait", &self.wait)
            .field("scratch", &self.scratch)
            .field("uploads_within", &self.uploads_within)
            .field("clock", &self.clock)
            .finish()
    }
}

/// Why the index could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexError {
    /// What went wrong, in a sentence.
    pub message: String,
    /// Whether it can pass: no answer at all, or a status of the 5xx kind.
    pub passing: bool,
}

/// A version crates.io holds, as its index lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// The name of the crate, spelt as crates.io holds it.
    pub name: String,
    /// The version.
    pub version: Version,
    /// The SHA-256 of its file.
    pub cksum: String,
    /// Whether it is yanked.
    pub yanked: bool,
}

/// The path of a crate's file in the sparse index: by the length of its name,
/// in small letters, `1/<n>`, `2/<n>`, `3/<first>/<n>`, else
/// `<two>/<two>/<n>`.
#[must_use]
pub fn index_path(name: &str) -> String {
    let name = name.to_lowercase();
    let chars: Vec<char> = name.chars().collect();
    let part = |range: std::ops::Range<usize>| encoded(&chars[range].iter().collect::<String>());
    let file = encoded(&name);
    match chars.len() {
        1 => format!("1/{file}"),
        2 => format!("2/{file}"),
        3 => format!("3/{}/{file}", part(0..1)),
        _ => format!("{}/{}/{file}", part(0..2), part(2..4)),
    }
}

/// A version with its build metadata dropped, which crates.io does not tell
/// versions apart by.
fn plain(mut version: Version) -> Version {
    version.build = semver::BuildMetadata::EMPTY;
    version
}

impl Registry {
    /// The versions crates.io holds of the crate, from its index; [`None`]
    /// when crates.io does not know the crate.
    ///
    /// # Errors
    ///
    /// Returns why the call failed, or why a line of the answer does not
    /// read: the index is read whole, since a version left out could be the
    /// highest.
    pub fn versions(&self, name: &str) -> Result<Option<Vec<Listed>>, IndexError> {
        let path = index_path(name);
        let url = format!("{}/{path}", self.index);
        let headers = ["Cache-Control: no-cache".to_owned()];
        let service = Service {
            name: "The index of crates.io",
            search_path: &self.search_path,
            protocols: curl::protocols(&self.index),
            headers: &headers,
            max_time: INDEX_TIME,
        };
        let (status, answer) =
            curl::request(&service, "GET", &url, &path, &Body::None).map_err(|message| {
                IndexError {
                    message,
                    passing: true,
                }
            })?;
        if matches!(status, 404 | 410 | 451) {
            return Ok(None);
        }
        if !(200..300).contains(&status) {
            return Err(IndexError {
                message: refused(service.name, "GET", &path, status, &answer),
                passing: status >= 500,
            });
        }
        let mut listed = Vec::new();
        for line in answer.lines().filter(|line| !line.trim().is_empty()) {
            let entry = serde_json::from_str::<Value>(line).ok();
            let read = entry.as_ref().and_then(|entry| {
                Some(Listed {
                    name: entry["name"].as_str()?.to_owned(),
                    version: plain(Version::parse(entry["vers"].as_str()?).ok()?),
                    cksum: entry["cksum"].as_str()?.to_owned(),
                    yanked: entry["yanked"].as_bool()?,
                })
            });
            let Some(read) = read else {
                return Err(IndexError {
                    message: format!(
                        "the index of crates.io answered GET {path} with a line that is no \
                         entry of a version (`name`, `vers`, `cksum`, `yanked`): {}",
                        line.chars().take(200).collect::<String>()
                    ),
                    passing: false,
                });
            };
            listed.push(read);
        }
        Ok(Some(listed))
    }

    /// Uploads the body of a publish call, which lies in `file`, and returns
    /// the warnings crates.io answers with.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the call fails, crates.io refuses it, or the
    /// run holds no token.
    pub fn upload(&self, file: &Path) -> Result<Vec<String>, String> {
        let path = "api/v1/crates/new";
        let token = self
            .token
            .as_deref()
            .ok_or_else(|| format!("the run holds no token for crates.io in {TOKEN}"))?;
        let headers = [
            "Accept: application/json".to_owned(),
            format!("Authorization: {token}"),
        ];
        let service = Service {
            name: "crates.io",
            search_path: &self.search_path,
            protocols: curl::protocols(&self.api),
            headers: &headers,
            max_time: UPLOAD_TIME,
        };
        let url = format!("{}/{path}", self.api);
        let (status, answer) = curl::request(&service, "PUT", &url, path, &Body::File(file))?;
        let parsed: Value = serde_json::from_str(&answer).unwrap_or(Value::Null);
        // Only a plain success counts: Cargo's reference lets a registry
        // answer a success that carries errors, and that is none.
        let errors = parsed["errors"]
            .as_array()
            .is_some_and(|errors| !errors.is_empty());
        if !(200..300).contains(&status) || errors {
            return Err(refused(service.name, "PUT", path, status, &answer));
        }
        let answer = parsed;
        Ok(["invalid_categories", "invalid_badges", "other"]
            .iter()
            .flat_map(|kind| {
                answer["warnings"][kind]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
            .filter_map(|warning| warning.as_str().map(ToOwned::to_owned))
            .collect())
    }
}

/// The units that publish to crates.io, each with the `package.name` of its
/// `Cargo.toml` at the commit at hand, read as data through `read` (no Cargo
/// runs): the name its crate has to carry. A manifest that cannot be read, is
/// no TOML or names no package leaves it [`None`], and the stage refuses the
/// crate by name. Each takes a crate no larger than the [`crate_file::Limits`]
/// of a run allow, refused before it is read.
#[must_use]
pub fn with_packages(
    mut units: Vec<Declared>,
    read: &dyn Fn(&str) -> Option<String>,
) -> Vec<Declared> {
    for unit in &mut units {
        unit.limit = Some(crate_file::Limits::RUN.file);
        unit.package = read(&unit.path.join("Cargo.toml").to_string())
            .and_then(|text| text.parse::<toml::Table>().ok())
            .and_then(|manifest| {
                manifest
                    .get("package")?
                    .get("name")?
                    .as_str()
                    .map(ToOwned::to_owned)
            });
    }
    units
}

/// What the stage does with a crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Upload it.
    New,
    /// crates.io holds this version with the same checksum already.
    There {
        /// Whether it is yanked.
        yanked: bool,
    },
}

/// A crate of the run, held against crates.io and ready to go up.
#[derive(Debug, Clone, PartialEq)]
pub struct Upload {
    /// The label of its unit, for what the stage says.
    pub label: String,
    /// The crate.
    pub krate: Crate,
    /// The header of the publish call.
    pub header: Value,
    /// What the stage does with it.
    pub state: State,
}

/// What `prepare` works with.
pub(super) struct Given<'a> {
    /// The units that publish to crates.io.
    pub declared: &'a [Declared],
    /// The artifacts of the run's builds.
    pub artifacts: &'a Artifacts<'a>,
    /// The releases of the repository, read once, and through it GitHub,
    /// for the environment.
    pub existing: &'a Existing<'a>,
    /// The commit pushed.
    pub head: &'a str,
    /// crates.io.
    pub registry: &'a Registry,
}

/// Holds every unit to release that publishes to crates.io against what its
/// upload needs, writing nothing: the crates to upload, in the order they go
/// up, or [`None`] when something stands in the way, each reason named.
///
/// # Errors
///
/// Returns a sentence when a call fails.
pub(super) fn prepare(
    releases: &[&Planned],
    given: &Given<'_>,
    report: &mut Report<'_, '_>,
) -> Result<Option<Vec<Upload>>, String> {
    let mut problems = Vec::new();
    let mut read = Vec::new();
    let mut publishing = Vec::new();
    for unit in releases {
        let Some(declared) = given.declared.iter().find(|each| each.name == unit.name) else {
            continue;
        };
        if unit.version.is_pre() {
            report.say(&format!(
                "{}: {} is a pre-release, and crates.io receives full releases from main only, \
                 so it is not uploaded.",
                unit.name, unit.version
            ));
            continue;
        }
        publishing.push((*unit, declared));
    }
    // A release is published only after its crate is in the index with its
    // checksum, so a unit whose release is published takes nothing from
    // crates.io and asks nothing of it.
    let existing = if publishing.is_empty() {
        &[]
    } else {
        given.existing.get()?
    };
    for (unit, declared) in publishing {
        let label = unit.name.to_string();
        if published(existing, &unit.tag) {
            report.line(&format!(
                "{label}: the release {} is published already, so nothing goes to crates.io.",
                unit.tag
            ));
            continue;
        }
        match crates_of(declared, &unit.version.to_string(), given)? {
            Ok(crates) => read.extend(crates.into_iter().map(|krate| (label.clone(), krate))),
            Err(found) => problems.extend(
                found
                    .into_iter()
                    .map(|problem| format!("{label}: {problem}")),
            ),
        }
    }
    if read.is_empty() && problems.is_empty() {
        return Ok(Some(Vec::new()));
    }
    if given.registry.token.is_none() {
        problems.push(format!(
            "The run holds no token for crates.io: {TOKEN} is empty. The job Publish gets one \
             through Trusted Publishing when Declare says that the run publishes to crates.io, \
             and nothing is uploaded without it."
        ));
    }
    if let Some(problem) = environment(given.existing.github)? {
        problems.push(problem);
    }
    let mut index = Index {
        registry: given.registry,
        known: BTreeMap::new(),
    };
    let mut uploads = Vec::new();
    for (label, krate) in read {
        match held(&label, &krate, &mut index)? {
            Ok(state) => match crate_file::metadata(&krate) {
                Ok(header) => uploads.push(Upload {
                    label,
                    krate,
                    header,
                    state,
                }),
                Err(problem) => problems.push(format!("{label}: {problem}.")),
            },
            Err(problem) => problems.push(problem),
        }
    }
    let uploads = ordered(uploads);
    problems.extend(required(&uploads, &mut index)?);
    if problems.is_empty() {
        for upload in &uploads {
            let what = match upload.state {
                State::New => "goes up to crates.io",
                State::There { .. } => "is on crates.io already",
            };
            report.line(&format!(
                "{}: the crate {} {} {what}.",
                upload.label, upload.krate.name, upload.krate.version
            ));
        }
        return Ok(Some(uploads));
    }
    for problem in problems {
        report.error(&problem);
    }
    Ok(None)
}

/// The crates in the artifact of the unit `declared` for `version`, each read
/// and held to the unit's package; else every reason they are not its. The
/// outer error is a listing of the artifacts that cannot be read.
fn crates_of(
    declared: &Declared,
    version: &str,
    given: &Given<'_>,
) -> Result<Result<Vec<Crate>, Vec<String>>, String> {
    // The build `cargo-package` has no targets, so its one artifact holds
    // one file: the crate.
    let found =
        assets::found(given.artifacts, declared, version, given.head)?.and_then(|archives| {
            archives
                .iter()
                .map(|archive| crate_file::read(&archive.file, version))
                .collect::<Result<Vec<Crate>, String>>()
                .map_err(|problem| vec![problem])
        });
    Ok(found.and_then(|crates| {
        let wrong: Vec<String> = crates
            .iter()
            .filter(|krate| declared.package.as_deref() != Some(krate.name.as_str()))
            .map(|krate| match &declared.package {
                Some(package) => format!(
                    "the artifact holds the crate {}, and the package of the unit at {} is \
                     {package}",
                    krate.name, declared.path
                ),
                None => format!(
                    "the artifact holds the crate {}, and the Cargo.toml of the unit at {} \
                     names no package at the commit of the run",
                    krate.name, declared.path
                ),
            })
            .collect();
        if wrong.is_empty() {
            Ok(crates)
        } else {
            Err(wrong)
        }
    }))
}

/// Why the environment [`ENVIRONMENT`] does not bind the job to `main`, if it
/// does not.
fn environment(github: &GitHub) -> Result<Option<String>, String> {
    let why = match github.deployable(ENVIRONMENT)? {
        Deployable::Named(named)
            if named
                .iter()
                .map(|(name, kind)| (name.as_str(), kind.as_str()))
                .eq([(BRANCH, "branch")]) =>
        {
            return Ok(None);
        }
        Deployable::Missing => "does not exist".to_owned(),
        Deployable::Every => "is open to every branch".to_owned(),
        Deployable::Protected => "is limited to the protected branches, and which branches \
                                  those are the job cannot see"
            .to_owned(),
        Deployable::Named(named) => {
            let mut listed = String::new();
            for (index, (name, kind)) in named.iter().enumerate() {
                let joint = if index == 0 { "" } else { ", " };
                let _ = write!(listed, "{joint}the {kind} {name}");
            }
            if listed.is_empty() {
                listed.push_str("nothing");
            }
            format!("admits {listed}")
        }
    };
    Ok(Some(format!(
        "The environment {ENVIRONMENT} of {} {why}. A publication on crates.io cannot be taken \
         back, so the job that holds its token runs only in an environment limited to the \
         branch {BRANCH} and nothing else: set its deployment branches to selected branches, \
         with {BRANCH} alone.",
        github.repository
    )))
}

/// The versions crates.io holds of each crate asked for, each asked once.
struct Index<'a> {
    registry: &'a Registry,
    known: BTreeMap<String, Option<Vec<Listed>>>,
}

impl Index<'_> {
    fn of(&mut self, name: &str) -> Result<Option<&[Listed]>, String> {
        if !self.known.contains_key(name) {
            let versions = self
                .registry
                .versions(name)
                .map_err(|error| error.message)?;
            self.known.insert(name.to_owned(), versions);
        }
        Ok(self.known.get(name).and_then(Option::as_deref))
    }
}

/// What the stage does with a crate, against the versions crates.io holds of
/// it; the reason when it may not go up. The outer error is a call that
/// failed.
fn held(
    label: &str,
    krate: &Crate,
    index: &mut Index<'_>,
) -> Result<Result<State, String>, String> {
    let name = &krate.name;
    let wanted = &krate.version;
    let Some(listed) = index.of(name)? else {
        return Ok(Err(format!(
            "{label}: crates.io does not know the crate {name}, and Trusted Publishing cannot \
             create a crate. Publish its first version by hand, then set up Trusted Publishing \
             for it, as the reference describes."
        )));
    };
    if let Some(held) = listed.iter().find(|each| each.name != *name) {
        return Ok(Err(format!(
            "{label}: crates.io holds the crate as {}, and the crate of this run is named {name}; \
             crates.io takes a crate only under the name it holds, letter for letter.",
            held.name
        )));
    }
    // The crate's own version is no pre-release here, and the manifest named
    // it: it reads.
    let version = plain(Version::parse(wanted).unwrap_or(Version::new(0, 0, 0)));
    if let Some(same) = listed.iter().find(|each| each.version == version) {
        return Ok(if same.cksum == krate.sha256 {
            Ok(State::There {
                yanked: same.yanked,
            })
        } else {
            Err(format!(
                "{label}: crates.io holds {name} {wanted} already, with the checksum {}, and the \
                 crate of this run has {}. A version on crates.io cannot be replaced.",
                same.cksum, krate.sha256
            ))
        });
    }
    let highest = listed.iter().map(|each| &each.version).max();
    if let Some(highest) = highest.filter(|highest| **highest > version) {
        return Ok(Err(format!(
            "{label}: crates.io holds {name} {highest}, and this run would upload {wanted}, \
             which is lower. Raise minimum-version of {label} above {highest}, so that its \
             versions count on from there."
        )));
    }
    Ok(Ok(State::New))
}

/// The dependencies that require a version: normal and build dependencies.
/// A dev-dependency requires none, since nothing that uses the crate
/// resolves it.
fn requires(need: &crate_file::Dependency) -> bool {
    need.kind != "dev"
}

/// The uploads in the order they go up: each after every crate of the run it
/// requires, otherwise in the order given. A cycle leaves the rest in the
/// order given, and [`required`] names what it misses.
fn ordered(mut left: Vec<Upload>) -> Vec<Upload> {
    let mut done: Vec<Upload> = Vec::new();
    while !left.is_empty() {
        let ready = left.iter().position(|upload| {
            let needs = crate_file::dependencies(&upload.krate.manifest).unwrap_or_default();
            !needs.iter().any(|need| {
                requires(need)
                    && need.registry.is_none()
                    && left.iter().any(|other| {
                        other.krate.name == need.name && other.krate.name != upload.krate.name
                    })
            })
        });
        done.push(left.remove(ready.unwrap_or(0)));
    }
    done
}

/// Every requirement of a crate that goes up which neither crates.io nor a
/// crate uploaded before it in the same run meets, one sentence each. A
/// yanked version meets none. A dev-dependency only has to be a crate
/// crates.io knows: crates.io refuses the upload otherwise.
fn required(uploads: &[Upload], index: &mut Index<'_>) -> Result<Vec<String>, String> {
    let mut problems = Vec::new();
    for (place, upload) in uploads.iter().enumerate() {
        if upload.state != State::New {
            continue;
        }
        let label = &upload.label;
        let needs = crate_file::dependencies(&upload.krate.manifest).unwrap_or_default();
        for need in needs {
            let name = &need.name;
            let requirement = &need.requirement;
            if let Some(registry) = &need.registry {
                problems.push(format!(
                    "{label}: the crate {} requires {name} from the registry {registry}, and a \
                     crate on crates.io requires only crates on crates.io.",
                    upload.krate.name
                ));
                continue;
            }
            if !requires(&need) {
                if index.of(name)?.is_none() {
                    problems.push(format!(
                        "{label}: the crate {} requires {name} for its tests, a crate \
                         crates.io does not know; crates.io refuses the upload.",
                        upload.krate.name
                    ));
                }
                continue;
            }
            let Ok(req) = VersionReq::parse(requirement) else {
                problems.push(format!(
                    "{label}: the crate {} requires {name} at {requirement}, which is no version \
                     requirement.",
                    upload.krate.name
                ));
                continue;
            };
            let earlier = uploads[..place].iter().any(|before| {
                before.krate.name == *name
                    && before.state != (State::There { yanked: true })
                    && Version::parse(&before.krate.version)
                        .is_ok_and(|version| req.matches(&version))
            });
            if earlier {
                continue;
            }
            let met = index.of(name)?.is_some_and(|listed| {
                listed
                    .iter()
                    .any(|each| !each.yanked && req.matches(&each.version))
            });
            if !met {
                problems.push(format!(
                    "{label}: the crate {} requires {name} at {requirement}, and neither \
                     crates.io holds such a version nor does this run upload one before it.",
                    upload.krate.name
                ));
            }
        }
    }
    Ok(problems)
}

/// Uploads a crate, or leaves it when crates.io holds it already. The index
/// is not waited for here: crates.io asks of a dependency only that its crate
/// exists, and [`listed`] waits once for every crate of the run.
///
/// No upload starts once [`Registry::uploads_within`] has passed since the
/// stage began, read on [`Registry::clock`]: the token of Trusted Publishing
/// lives 30 minutes, and an upload that starts later could outlive it.
///
/// # Errors
///
/// Returns a sentence when the time for uploads has passed or the upload
/// fails.
pub(super) fn upload(
    registry: &Registry,
    upload: &Upload,
    report: &mut Report<'_, '_>,
) -> Result<(), String> {
    let label = &upload.label;
    let name = &upload.krate.name;
    let version = &upload.krate.version;
    if let State::There { yanked } = upload.state {
        report.say(&format!(
            "{label}: crates.io holds {name} {version} with the same checksum already."
        ));
        if yanked {
            report.warning(&format!(
                "crates.io holds {name} {version} with the same checksum, and it is yanked: \
                 nobody gets it as a new dependency. Unyank it on crates.io if that was not \
                 meant."
            ));
        }
        return Ok(());
    }
    let elapsed = registry.clock.elapsed();
    if elapsed >= registry.uploads_within {
        return Err(format!(
            "{name} {version} is not uploaded: {} minutes have passed since the stage began, and \
             it starts no upload after {}, since the token of Trusted Publishing lives 30 \
             minutes. What went up stands; a re-run takes up from there.",
            elapsed.as_secs() / 60,
            registry.uploads_within.as_secs() / 60
        ));
    }
    // The body goes to curl as a file, in a folder of the stage's own that
    // goes when the upload is done; it holds no token.
    let body = crate_file::body(&upload.header, &upload.krate.bytes);
    let (_folder, file) = tempfile::tempdir_in(&registry.scratch)
        .and_then(|folder| {
            let file = folder.path().join("body");
            std::fs::write(&file, body).map(|()| (folder, file))
        })
        .map_err(|error| format!("the upload of {name} {version} cannot be written: {error}"))?;
    let warnings = registry.upload(&file)?;
    for warning in warnings {
        report.warning(&format!(
            "crates.io warns about {name} {version}: {warning}"
        ));
    }
    report.line(&format!(
        "{label}: uploaded {name} {version} to crates.io, sha256:{}.",
        upload.krate.sha256
    ));
    Ok(())
}

/// Waits once, a bounded time ([`Wait`]), for the index to list every crate
/// the run uploaded with the checksum of its file. An answer that can pass
/// counts as one more attempt of the wait.
///
/// # Errors
///
/// Returns a sentence when the index lists one with another checksum,
/// refuses a call, or does not list every one in the time [`Wait`] gives.
pub(super) fn listed(
    registry: &Registry,
    uploads: &[Upload],
    report: &mut Report<'_, '_>,
) -> Result<(), String> {
    let mut pending: Vec<&Upload> = uploads
        .iter()
        .filter(|upload| upload.state == State::New)
        .collect();
    if pending.is_empty() {
        return Ok(());
    }
    let started = Instant::now();
    let mut failed: Option<String> = None;
    loop {
        let mut left = Vec::new();
        for upload in pending {
            let name = &upload.krate.name;
            let version = &upload.krate.version;
            let wanted = plain(Version::parse(version).unwrap_or(Version::new(0, 0, 0)));
            match registry.versions(name) {
                Ok(listed) => {
                    let listed = listed.unwrap_or_default();
                    match listed.iter().find(|each| each.version == wanted) {
                        Some(entry) if entry.cksum == upload.krate.sha256 => report.say(&format!(
                            "{}: published {name} {version} on crates.io, and its index lists \
                             the checksum of the file.",
                            upload.label
                        )),
                        Some(entry) => {
                            return Err(format!(
                                "the index of crates.io lists {name} {version} with the checksum \
                                 {}, and the file uploaded has {}",
                                entry.cksum, upload.krate.sha256
                            ));
                        }
                        None => left.push(upload),
                    }
                }
                Err(error) if error.passing => {
                    failed = Some(error.message);
                    left.push(upload);
                }
                Err(error) => return Err(error.message),
            }
        }
        pending = left;
        if pending.is_empty() {
            return Ok(());
        }
        if started.elapsed() >= registry.wait.within {
            break;
        }
        thread::sleep(registry.wait.interval);
    }
    let missing: Vec<String> = pending
        .iter()
        .map(|upload| format!("{} {}", upload.krate.name, upload.krate.version))
        .collect();
    let last = failed.map_or_else(String::new, |message| {
        format!(", and an answer failed: {message}")
    });
    Err(format!(
        "the index of crates.io does not list {} within {} seconds{last}. The uploads went \
         through; a re-run ends green once the index lists them.",
        missing.join(", "),
        registry.wait.within.as_secs()
    ))
}
