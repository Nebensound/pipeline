//! `nebensound-repo release`: the release stage on `main`.
//!
//! After a push to `main`, every unit the history gives a version of the
//! pushed commit, that is every unit the commit touches, gets its records: a
//! tag on the commit and a GitHub Release, a full one. The release of the
//! repository is the latest, the release of a component never is. A unit the
//! commit does not touch has no version of the run and gets nothing: a tag on
//! this commit with its current version would not stand on the commit the
//! history gives that version.
//!
//! The stage first decides, from Git alone and before anything is written
//! ([`decide`]):
//!
//! - A tag of the version that stands anywhere but on the pushed commit stops
//!   the stage, named, before anything is written: a version belongs to
//!   exactly one commit.
//! - A newer record of the unit that already holds the pushed commit, as after
//!   a re-run of an older run, leaves the unit out, with a sentence, and the
//!   stage stays green.
//! - Otherwise the unit is released, with notes generated against its previous
//!   record, or one fixed sentence for its first release.
//!
//! Tags and releases are records, and they are read here only for what records
//! answer: the previous record and whether a newer one holds the commit. No
//! version is read from them; the versions are the history's.
//!
//! A unit that publishes to `release-assets` takes the archives its build
//! handed on, which the stage lists and fetches itself ([`artifacts`]).
//! Before anything is written they are held against what its release needs
//! ([`assets::found`]): every target of the build is there, and every archive
//! belongs to the version and the commit of the run. Anything else stops the
//! stage, named, and nothing is written. A unit whose release is published
//! already takes no archive, and the stage reads the releases before it asks
//! for any artifact: a re-run after the run's artifacts expired leaves such a
//! release as it is. A draft still takes them, so a re-run that has to finish
//! a draft needs the artifacts. The write phase reads the releases again; when
//! a release that was published at the decision is not published any more,
//! the stage stops by name before it writes anything, since its unit took
//! nothing from its publish targets.
//!
//! A unit that publishes to `pages` has the site its build handed on deployed
//! to GitHub Pages ([`pages`]), one that publishes to `crates.io` has its
//! crate uploaded there ([`crates_io`]), and one that publishes to `ghcr` has
//! its image pushed to the container registry ([`ghcr`]); each is held
//! against what it needs before anything is written as well.
//!
//! Then it writes, in this order: the tag and the release as a draft of every
//! unit, then the archives attached to the drafts, while the releases still
//! take files, the sites deployed, the crates uploaded and the images pushed,
//! then every release published. An immutable release takes no
//! file once it is published, and GitHub honours the mark of the latest
//! release only in the call that publishes. A re-run completes what an earlier
//! attempt left undone and changes nothing else: a tag on the pushed commit is
//! kept, a draft the attempt left is taken up, an archive the draft holds with
//! the same digest is kept and one with another is replaced, and a published
//! release is left as it is. A published release that is not immutable gets a
//! warning.
//!
//! Everything it does goes into the log, and the summary of the run lists every
//! unit with what it got, or why it got nothing.

pub mod artifacts;
pub mod assets;
pub mod crate_file;
pub mod crates_io;
pub mod curl;
pub mod ghcr;
pub mod github;
pub mod oci;
pub mod pages;
pub mod signature;

use std::cell::{OnceCell, RefCell};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;

use crate::console::Console;
use crate::history::Tag;
use crate::repository::Records;
use crate::run::{Level, annotation_at, data};
use crate::{TagVersion, UnitName, UnitVersion};

pub use artifacts::Artifacts;
pub use assets::{Archive, Declared};
pub use crates_io::Registry;
pub use ghcr::Ghcr;
pub use github::GitHub;
pub use pages::Pages;
pub use signature::Signer;

/// The stage did what it had to.
const OK: u8 = 0;
/// A tag stands in the way, or a call failed.
const FAILED: u8 = 1;

/// What the run hands the stage through its environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// How to reach the repository on GitHub.
    pub github: GitHub,
    /// The file the summary of the run is appended to, if there is one.
    pub summary: Option<PathBuf>,
    /// The number of the workflow run, whose builds' artifacts the stage
    /// takes.
    pub run: u64,
    /// Where the stage creates the folder it unpacks the artifacts into.
    pub scratch: PathBuf,
    /// How to reach crates.io, for the publish target `crates.io`.
    pub crates_io: Registry,
    /// What the publish target `pages` needs of the run.
    pub pages: Pages,
    /// How to reach the container registry, for the publish target `ghcr`.
    pub ghcr: Ghcr,
    /// The private key the assets of a signed build are signed with, as the
    /// run hands it in ([`signature::KEY`]); [`None`] when it hands in none.
    /// It is read only when a unit to release asks for a signature.
    pub signing_key: Option<String>,
}

impl Settings {
    /// Reads the settings from the variables of a workflow run:
    /// `GITHUB_REPOSITORY` (`owner/name`), `GITHUB_API_URL`, `GITHUB_TOKEN`,
    /// the token that may write to the repository, which the workflow hands
    /// to this one step, `GITHUB_RUN_ID`, the number of the run, and
    /// `GITHUB_STEP_SUMMARY`, which may be missing. The folder of the
    /// artifacts is created in the temporary folder of the computer.
    /// For crates.io, `CRATES_IO_TOKEN`, the token of Trusted Publishing,
    /// which may be missing; the addresses of crates.io are the tool's own
    /// ([`crates_io::API`], [`crates_io::INDEX`]), unless
    /// `NEBENSOUND_CRATES_IO_API` and `NEBENSOUND_CRATES_IO_INDEX` name a
    /// double of them, each a loopback address of the computer with a port
    /// ([`curl::loopback`]) and nothing else. A request may use HTTPS only,
    /// and plain HTTP to a loopback address alone ([`curl::protocols`]).
    /// For GitHub Pages, [`pages::REQUEST_URL`] and [`pages::REQUEST_TOKEN`],
    /// which the runner sets for a job that asks for `id-token: write`, and
    /// which may be missing; and [`pages::WAIT_VARIABLE`], the seconds the
    /// stage waits for a deployment, which only a test sets, for a double of
    /// GitHub on a loopback address. For the container registry, the token
    /// of the run, [`ghcr::ACTOR`], the user it belongs to, which may be
    /// missing, and the address [`ghcr::REGISTRY`], unless
    /// [`ghcr::REGISTRY_VARIABLE`] names a double of it on a loopback address
    /// ([`ghcr::Ghcr::read`]). For the assets of a signed build, the private
    /// key [`signature::KEY`], which may be missing.
    ///
    /// # Errors
    ///
    /// Returns a sentence naming the variable that is missing, empty, holds a
    /// control character, does not name a repository as `owner/name` or a run
    /// by its number, names an address of crates.io or of the container
    /// registry that is no loopback address, or shortens the wait for a deployment to GitHub Pages on any
    /// API but a loopback address's, or to no whole number of seconds. It
    /// never repeats a token.
    pub fn read(
        variable: &dyn Fn(&str) -> Option<String>,
        search_path: OsString,
    ) -> Result<Self, String> {
        let required = |name: &str| -> Result<String, String> {
            let value = variable(name)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| format!("the release stage needs {name}, and it is not set"))?;
            if value.chars().any(char::is_control) {
                return Err(format!("{name} holds a control character"));
            }
            Ok(value)
        };
        let repository = required("GITHUB_REPOSITORY")?;
        let well_formed = repository.split_once('/').is_some_and(|(owner, name)| {
            !owner.is_empty() && !name.is_empty() && !name.contains('/')
        });
        if !well_formed {
            return Err(format!(
                "GITHUB_REPOSITORY is {repository:?}, and the release stage needs the repository \
                 as owner/name"
            ));
        }
        let api = required("GITHUB_API_URL")?.trim_end_matches('/').to_owned();
        let token = required("GITHUB_TOKEN")?;
        let run = required("GITHUB_RUN_ID")?;
        let run = run
            .parse::<u64>()
            .ok()
            .filter(|number| *number > 0 && run.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or_else(|| {
                format!(
                    "GITHUB_RUN_ID is {run:?}, and the release stage needs the run by its number"
                )
            })?;
        let optional = |name: &str| -> Result<Option<String>, String> {
            variable(name)
                .filter(|value| !value.is_empty())
                .map(|value| required(name).map(|_| value))
                .transpose()
        };
        // Another address of crates.io is a double's, on the loopback address
        // of the computer, and nothing else: no setting of a run can send the
        // token to another host.
        let address = |name: &str, default: &str| -> Result<String, String> {
            let Some(given) = optional(name)? else {
                return Ok(default.to_owned());
            };
            if !curl::loopback(&given) {
                return Err(format!(
                    "{name} is {given:?}, and it may name only a loopback address of the \
                     computer with a port, such as http://127.0.0.1:4711, for a double of \
                     crates.io in a test"
                ));
            }
            Ok(given.trim_end_matches('/').to_owned())
        };
        let crates_io = Registry {
            api: address(crates_io::API_VARIABLE, crates_io::API)?,
            index: address(crates_io::INDEX_VARIABLE, crates_io::INDEX)?,
            token: optional(crates_io::TOKEN)?,
            search_path: search_path.clone(),
            wait: crates_io::Wait::RUN,
            scratch: std::env::temp_dir(),
            uploads_within: crates_io::UPLOADS_WITHIN,
            clock: crates_io::Clock::default(),
        };
        let pages = Pages::read(&optional, &api)?;
        let owner = repository.split_once('/').map_or("", |(owner, _)| owner);
        let ghcr = Ghcr::read(&optional, owner, &token, search_path.clone())?;
        Ok(Self {
            github: GitHub {
                protocols: curl::protocols(&api).to_owned(),
                api,
                repository,
                token,
                search_path,
            },
            summary: variable("GITHUB_STEP_SUMMARY")
                .filter(|path| !path.is_empty())
                .map(PathBuf::from),
            run,
            scratch: std::env::temp_dir(),
            crates_io,
            pages,
            ghcr,
            // A key in PEM form has several lines, so no control character is
            // refused here: the key is held to its form where it is used.
            signing_key: variable(signature::KEY).filter(|key| !key.trim().is_empty()),
        })
    }
}

/// One unit with a version of this run, and what the stage does with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    /// Which unit it is.
    pub name: UnitName,
    /// The name its release carries: the repository's name for the
    /// repository, the component's for a component.
    pub display: String,
    /// The tag of the version: the unit's prefix and the version.
    pub tag: String,
    /// The version of the pushed commit.
    pub version: TagVersion,
    /// What the stage does with it.
    pub what: What,
}

/// What the stage does with a unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// Release it, with notes against its previous record, or as its first
    /// release when it has none.
    Release {
        /// The unit's tag with the highest version below this one, on a
        /// commit the pushed commit contains.
        previous: Option<String>,
    },
    /// Leave it out: a newer record already holds the pushed commit.
    Held {
        /// The unit's tag with the highest version above this one, on a
        /// commit that contains the pushed commit.
        newer: String,
    },
    /// Stop the stage: the tag of the version stands elsewhere.
    Conflict {
        /// The commit it stands on; [`None`] when it stands on no commit.
        commit: Option<String>,
    },
}

impl Planned {
    /// Whether its release is the latest one: only the repository's is.
    #[must_use]
    pub fn latest(&self) -> bool {
        self.name == UnitName::Repository
    }

    /// The title of its release: its name and its version.
    #[must_use]
    pub fn title(&self) -> String {
        format!("{} {}", self.display, self.version)
    }
}

/// What the stage does with every unit that has a version of this run, in the
/// order given, from Git alone. `repository` is the repository's name, which
/// its releases carry.
///
/// A tag is a unit's record when what follows the unit's prefix reads as a
/// version as strictly as phase 0 reads it, a pre-release among them; any
/// other tag that starts with the prefix is passed over.
#[must_use]
pub fn decide(versions: &[UnitVersion], records: &Records, repository: &str) -> Vec<Planned> {
    versions
        .iter()
        .filter_map(|unit| {
            let version = unit.version?;
            let tag = format!("{}{version}", unit.prefix);
            let display = match &unit.name {
                UnitName::Repository => repository.to_owned(),
                UnitName::Component(name) => name.to_string(),
            };
            let own = records.tags.iter().find(|record| record.name == tag);
            let what = if let Some(record) =
                own.filter(|record| record.commit.as_deref() != Some(records.head.as_str()))
            {
                What::Conflict {
                    commit: record.commit.clone(),
                }
            } else if let Some(newer) = nearest(records, &unit.prefix, |found| {
                found > version
                    && records
                        .holding_head
                        .contains(&found_name(&unit.prefix, found))
            }) {
                What::Held { newer }
            } else {
                What::Release {
                    previous: nearest(records, &unit.prefix, |found| {
                        found < version
                            && records
                                .held_by_head
                                .contains(&found_name(&unit.prefix, found))
                    }),
                }
            };
            Some(Planned {
                name: unit.name.clone(),
                display,
                tag,
                version,
                what,
            })
        })
        .collect()
}

/// The name of a unit's record of a version.
fn found_name(prefix: &str, version: TagVersion) -> String {
    format!("{prefix}{version}")
}

/// Of the unit's records whose version `wanted` accepts, the one with the
/// highest version.
fn nearest(records: &Records, prefix: &str, wanted: impl Fn(TagVersion) -> bool) -> Option<String> {
    records
        .tags
        .iter()
        .filter_map(|Tag { name, .. }| {
            let version = TagVersion::parse(name.strip_prefix(prefix)?)?;
            wanted(version).then_some(version)
        })
        .max()
        .map(|version| found_name(prefix, version))
}

/// The units that publish to each publish target the stage carries out.
#[derive(Debug, Clone, Copy, Default)]
pub struct Declarations<'a> {
    /// The units that publish to `release-assets` ([`assets::declared`]).
    pub assets: &'a [Declared],
    /// The units that publish to `crates.io` ([`assets::declared_for`]).
    pub crates: &'a [Declared],
    /// The units that publish to `pages`.
    pub sites: &'a [Declared],
    /// The units that publish to `ghcr`.
    pub images: &'a [Declared],
}

/// Runs the stage: decides, writes, and appends the summary. `declared`
/// names the units of each publish target.
///
/// Returns the exit code: 0 when the stage did what it had to, 1 when a tag
/// stands in the way, the archives are not the ones a release needs, a call
/// failed, or the summary could not be written.
pub fn run(
    versions: &[UnitVersion],
    declared: &Declarations<'_>,
    records: &Records,
    settings: &Settings,
    out: &mut Console<'_>,
) -> u8 {
    let mut report = Report {
        out,
        summary: String::from("### The release stage on main\n\n"),
    };
    let artifacts = Artifacts::new(&settings.github, settings.run, &settings.scratch);
    let handed = Handed {
        declared: declared.assets,
        signing_key: settings.signing_key.as_deref(),
        crates: declared.crates,
        sites: declared.sites,
        images: declared.images,
        artifacts: &artifacts,
        existing: Existing::new(&settings.github),
    };
    // The clock starts with the stage: no upload starts once the time
    // for uploads has passed since now.
    settings.crates_io.clock.elapsed();
    let code = stage(versions, &handed, records, settings, &mut report);
    let Some(path) = &settings.summary else {
        return code;
    };
    let appended = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(report.summary.as_bytes()));
    match appended {
        Ok(()) => code,
        Err(error) => {
            let message = format!(
                "the summary of the run cannot be written to {}: {error}",
                path.display()
            );
            report.error(&message);
            FAILED
        }
    }
}

/// What the stage was handed for its publish targets.
struct Handed<'a> {
    /// The units that publish to `release-assets`.
    declared: &'a [Declared],
    /// The private key for the units among them whose build is signed.
    signing_key: Option<&'a str>,
    /// The units that publish to `crates.io`.
    crates: &'a [Declared],
    /// The units that publish to `pages`.
    sites: &'a [Declared],
    /// The units that publish to `ghcr`.
    images: &'a [Declared],
    /// The artifacts of the run's builds.
    artifacts: &'a Artifacts<'a>,
    /// The releases of the repository, as they stand before anything is
    /// written.
    existing: Existing<'a>,
}

/// The releases of the repository, read once, when a unit first asks whether
/// its release is published, and not at all when none does.
struct Existing<'a> {
    github: &'a GitHub,
    read: OnceCell<Vec<github::Listed>>,
    /// The tags whose releases were found published, so that their units
    /// take nothing from a publish target.
    relied: RefCell<Vec<String>>,
}

impl<'a> Existing<'a> {
    fn new(github: &'a GitHub) -> Self {
        Self {
            github,
            read: OnceCell::new(),
            relied: RefCell::new(Vec::new()),
        }
    }

    /// Whether the release of `tag` is published, as the releases stood
    /// before anything was written. A release found published is noted: its
    /// unit takes nothing from a publish target, and the write phase holds
    /// that against the releases as they stand then ([`write`]).
    ///
    /// # Errors
    ///
    /// Returns a sentence when the releases cannot be read.
    fn published(&self, tag: &str) -> Result<bool, String> {
        let found = published(self.get()?, tag);
        if found {
            self.relied.borrow_mut().push(tag.to_owned());
        }
        Ok(found)
    }

    /// Every release of the repository.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the releases cannot be read.
    fn get(&self) -> Result<&[github::Listed], String> {
        if self.read.get().is_none() {
            let _ = self.read.set(self.github.releases()?);
        }
        Ok(self.read.get().map_or(&[], Vec::as_slice))
    }
}

/// The stage without the summary file.
fn stage(
    versions: &[UnitVersion],
    handed: &Handed<'_>,
    records: &Records,
    settings: &Settings,
    report: &mut Report<'_, '_>,
) -> u8 {
    let github = &settings.github;
    let name = github
        .repository
        .rsplit_once('/')
        .map_or(github.repository.as_str(), |(_, name)| name);
    let planned = decide(versions, records, name);
    let head = &records.head;
    let Some(releases) = said(&planned, head, report) else {
        return FAILED;
    };
    if releases.is_empty() {
        report.say("Nothing is released in this run.");
        return OK;
    }
    let found = archives(&releases, handed, head, report);
    let Some(archives) = ready(
        found,
        "the archives the builds handed on are not the ones the releases take",
        report,
    ) else {
        return FAILED;
    };
    let on_pages = pages::Given {
        declared: handed.sites,
        artifacts: handed.artifacts,
        existing: &handed.existing,
        head,
        pages: &settings.pages,
    };
    let found = pages::prepare(&releases, &on_pages, report);
    let Some(sites) = ready(
        found,
        "what goes to GitHub Pages is not ready to go",
        report,
    ) else {
        return FAILED;
    };
    let given = crates_io::Given {
        declared: handed.crates,
        artifacts: handed.artifacts,
        existing: &handed.existing,
        head,
        registry: &settings.crates_io,
    };
    let found = crates_io::prepare(&releases, &given, report);
    let Some(uploads) = ready(
        found,
        "what goes to crates.io is not ready to go up",
        report,
    ) else {
        return FAILED;
    };
    let to_registry = ghcr::Given {
        declared: handed.images,
        artifacts: handed.artifacts,
        existing: &handed.existing,
        head,
        repository: &github.repository,
        ghcr: &settings.ghcr,
    };
    let found = ghcr::prepare(&releases, &to_registry, report);
    let Some(images) = ready(
        found,
        "what goes to the container registry is not ready to go up",
        report,
    ) else {
        return FAILED;
    };
    let targets = Targets {
        archives: &archives,
        uploads: &uploads,
        registry: &settings.crates_io,
        sites: &sites,
        wait: settings.pages.wait,
        images: &images,
        ghcr: &settings.ghcr,
        relied: handed.existing.relied.take(),
    };
    match write(&releases, &targets, records, github, report) {
        Ok(()) => OK,
        Err(message) => {
            report.error(&message);
            FAILED
        }
    }
}

/// Says what the stage does with every unit, and returns the units to
/// release, each with its previous record; [`None`] when a tag stands in the
/// way, named.
fn said<'p>(
    planned: &'p [Planned],
    head: &str,
    report: &mut Report<'_, '_>,
) -> Option<Vec<(&'p Planned, Option<&'p str>)>> {
    let mut conflicts = false;
    let mut releases = Vec::new();
    for unit in planned {
        let label = &unit.name;
        let tag = &unit.tag;
        match &unit.what {
            What::Conflict { commit } => {
                let place = commit.as_ref().map_or_else(
                    || "no commit".to_owned(),
                    |commit| format!("the commit {commit}"),
                );
                report.error(&format!(
                    "The tag {tag} stands on {place}, and the history gives {} of {label} to \
                     {head}, the commit pushed. A version belongs to exactly one commit, so \
                     nothing is released in this run. Delete the tag if nobody published it, or \
                     raise minimum-version past it, as for the finding conflicting-tag.",
                    unit.version
                ));
                conflicts = true;
            }
            What::Held { newer } => report.say(&format!(
                "{label}: the newer release {newer} already holds {head}, so {tag} is not \
                 released."
            )),
            What::Release { previous } => {
                let what = if unit.latest() {
                    "a full release, the latest"
                } else {
                    "a full release, not the latest"
                };
                let notes = previous.as_ref().map_or_else(
                    || "its first release".to_owned(),
                    |previous| format!("with notes since {previous}"),
                );
                report.say(&format!("{label}: {tag} on {head}, {what}, {notes}."));
                releases.push((unit, previous.as_deref()));
            }
        }
    }
    (!conflicts).then_some(releases)
}

/// What a publish target holds ready, once it was held against what it needs
/// before anything is written; [`None`] when something stands in the way,
/// with the sentence that nothing is released because of `why`, or when a
/// call failed, with its error.
fn ready<T>(
    prepared: Result<Option<T>, String>,
    why: &str,
    report: &mut Report<'_, '_>,
) -> Option<T> {
    match prepared {
        Ok(Some(ready)) => Some(ready),
        Ok(None) => {
            report.say(&format!("Nothing is released in this run: {why}."));
            None
        }
        Err(message) => {
            report.error(&message);
            None
        }
    }
}

/// Fails when a unit whose release was published when the stage decided
/// (`relied`) has a release that is not published now: it took nothing from
/// its publish targets, and a release of it now would lack it.
fn unchanged(
    releases: &[(&Planned, Option<&str>)],
    relied: &[String],
    existing: &[github::Listed],
) -> Result<(), String> {
    match releases
        .iter()
        .find(|(unit, _)| relied.contains(&unit.tag) && !published(existing, &unit.tag))
    {
        Some((unit, _)) => Err(format!(
            "{}: the release {} was published when the stage decided what its publish targets \
             take, and is not published now, so it would be published without them. Nothing is \
             written; a re-run decides again.",
            unit.name, unit.tag
        )),
        None => Ok(()),
    }
}

/// Whether the release of the tag is published already.
fn published(existing: &[github::Listed], tag: &str) -> bool {
    existing
        .iter()
        .any(|release| release.tag == tag && !release.draft)
}

/// The archives each unit attaches to its draft.
type Attached<'p> = Vec<(&'p UnitName, Vec<Archive>)>;

/// The archives of every unit to release that publishes to
/// `release-assets`, each with its signature where the register asks for one,
/// held against what its release needs; [`None`] when they
/// are not the ones, each reason named.
///
/// The releases are read first, still writing nothing: a release published
/// already takes no archive, so its unit asks nothing of the artifacts, and a
/// re-run after the run's artifacts expired leaves it as it is.
///
/// # Errors
///
/// Returns a sentence when the releases or the artifacts of the run cannot be
/// listed.
fn archives<'p>(
    releases: &[(&'p Planned, Option<&str>)],
    handed: &Handed<'_>,
    head: &str,
    report: &mut Report<'_, '_>,
) -> Result<Option<Attached<'p>>, String> {
    let mut archives = Vec::new();
    let mut refused = false;
    for (unit, _) in releases {
        let Some(declared) = handed
            .declared
            .iter()
            .find(|declared| declared.name == unit.name)
        else {
            continue;
        };
        let label = &unit.name;
        if handed.existing.published(&unit.tag)? {
            report.line(&format!(
                "{label}: the release {} is published already and takes no archive.",
                unit.tag
            ));
            continue;
        }
        let signer = match declared
            .signed
            .then(|| Signer::read(handed.signing_key, &declared.build))
            .transpose()
        {
            Ok(signer) => signer,
            Err(problem) => {
                report.error(&format!("{label}: {problem}."));
                refused = true;
                continue;
            }
        };
        let version = unit.version.to_string();
        match assets::found(handed.artifacts, declared, &version, head, signer.as_ref())? {
            Ok(found) => {
                if let Some(signer) = &signer {
                    report.line(&format!(
                        "{label}: the archives are signed, for the public key {}.",
                        signer.public()
                    ));
                }
                let names: Vec<&str> = found.iter().map(|archive| archive.name.as_str()).collect();
                report.line(&format!(
                    "{label}: the archives for {} are {}.",
                    unit.tag,
                    names.join(", ")
                ));
                archives.push((&unit.name, found));
            }
            Err(problems) => {
                for problem in problems {
                    report.error(&format!("{label}: {problem}."));
                }
                refused = true;
            }
        }
    }
    Ok((!refused).then_some(archives))
}

/// What the publish targets carry out between the drafts and the publishing.
struct Targets<'a> {
    /// The archives of `release-assets`, per unit.
    archives: &'a [(&'a UnitName, Vec<Archive>)],
    /// The crates for `crates.io`, in the order they go up.
    uploads: &'a [crates_io::Upload],
    /// The tags whose releases were published when the stage decided, so
    /// that their units took nothing from a publish target.
    relied: Vec<String>,
    /// How to reach crates.io.
    registry: &'a Registry,
    /// The sites for `pages`.
    sites: &'a [pages::Site<'a>],
    /// How long to wait for a deployment to GitHub Pages.
    wait: pages::Wait,
    /// The images for `ghcr`.
    images: &'a [ghcr::Image],
    /// How to reach the container registry.
    ghcr: &'a Ghcr,
}

/// Writes the records of the units to release: every tag and draft, then the
/// archives attached to the drafts, the sites deployed to GitHub Pages, the
/// crates uploaded to crates.io and the images pushed to the container
/// registry, then every release published.
fn write(
    releases: &[(&Planned, Option<&str>)],
    targets: &Targets<'_>,
    records: &Records,
    github: &GitHub,
    report: &mut Report<'_, '_>,
) -> Result<(), String> {
    let head = &records.head;
    let existing = github.releases()?;
    unchanged(releases, &targets.relied, &existing)?;
    let mut drafts = Vec::new();
    for (unit, previous) in releases {
        let label = &unit.name;
        let tag = &unit.tag;
        if published(&existing, tag) {
            report.line(&format!(
                "{label}: the release {tag} is published already; nothing is changed."
            ));
            continue;
        }
        // A tag of the version that stands elsewhere stopped the stage
        // already, so one that is there stands on the pushed commit.
        if records.tags.iter().any(|record| record.name == *tag) {
            report.line(&format!("{label}: the tag {tag} stands on {head} already."));
        } else {
            github.create_tag(tag, head)?;
            report.line(&format!("{label}: tagged {head} as {tag}."));
        }
        let left = existing
            .iter()
            .find(|release| release.tag == *tag && release.draft);
        let draft = if let Some(draft) = left {
            report.line(&format!(
                "{label}: the draft of {tag} that an earlier attempt left is taken up."
            ));
            github::Draft {
                id: draft.id,
                upload: draft.upload.clone(),
            }
        } else {
            let notes = match previous {
                Some(previous) => github.generate_notes(tag, previous)?,
                None => format!(
                    "The first release of {}, so there is no earlier release to list the \
                     changes against.",
                    unit.display
                ),
            };
            let draft = github.create_draft(tag, head, &unit.title(), &notes)?;
            report.line(&format!("{label}: drafted the release {tag}."));
            draft
        };
        drafts.push((*unit, draft));
    }

    carry_out(&drafts, targets, github, head, report)?;

    if drafts.is_empty() {
        report.line("No release is left to publish.");
        return Ok(());
    }
    report
        .summary
        .push_str("\n### Published\n\n| Unit | Release | Kind |\n| ---- | ------- | ---- |\n");
    for (unit, draft) in drafts {
        let label = &unit.name;
        let tag = &unit.tag;
        github.publish(draft.id, unit.latest())?;
        let shown = github.release(draft.id)?;
        let kind = if unit.latest() {
            "full release, latest"
        } else {
            "full release"
        };
        let url = &shown.url;
        report.line(&format!("{label}: published {tag}, {kind}: {url}"));
        let _ = writeln!(report.summary, "| {label} | [{tag}]({url}) | {kind} |");
        if !shown.immutable {
            report.warning(&format!(
                "The release {tag} is published and is not immutable: immutable releases are \
                 switched off in {}, so its tag can still be moved or deleted and its assets \
                 changed. Switch them on in the settings of the repository.",
                github.repository
            ));
        }
    }
    Ok(())
}

/// Carries out the publish targets of the units whose releases are `drafts`.
fn carry_out(
    drafts: &[(&Planned, github::Draft)],
    targets: &Targets<'_>,
    github: &GitHub,
    head: &str,
    report: &mut Report<'_, '_>,
) -> Result<(), String> {
    // The publish targets, while the releases are drafts that still take
    // files: the archives of `release-assets`, then the sites of `pages`, then
    // the crates of `crates.io` in the order they go up, then the images of
    // `ghcr`. The sites go before the crates: no upload starts once its time
    // has passed since the stage began, so the wait for a deployment never
    // stretches the job past the life of the token of crates.io. The images
    // go after them for the same reason: their token is the run's, which
    // lives as long as the job. Every other target fails Check before
    // anything is built, so no unit that reaches the stage names one.
    for (unit, draft) in drafts {
        if let Some((_, found)) = targets
            .archives
            .iter()
            .find(|(name, _)| **name == unit.name)
        {
            attach(github, unit, draft, found, report)?;
        }
    }
    for site in targets.sites {
        pages::deploy(github, targets.wait, site, head, report)?;
    }
    for upload in targets.uploads {
        crates_io::upload(targets.registry, upload, report)?;
    }
    crates_io::listed(targets.registry, targets.uploads, report)?;
    for image in targets.images {
        ghcr::push(targets.ghcr, image, report)?;
    }
    Ok(())
}

/// Attaches the archives to the draft of the unit: an asset of the same name
/// and digest that the draft holds is kept, one with another digest, or whose
/// upload broke off, is replaced, and every other archive is uploaded.
fn attach(
    github: &GitHub,
    unit: &Planned,
    draft: &github::Draft,
    archives: &[Archive],
    report: &mut Report<'_, '_>,
) -> Result<(), String> {
    let label = &unit.name;
    let tag = &unit.tag;
    let present = github.assets(draft.id)?;
    for archive in archives {
        let name = &archive.name;
        let digest = format!("sha256:{}", archive.sha256);
        let held = present.iter().find(|asset| asset.name == *name);
        if let Some(asset) = held {
            if asset.uploaded && asset.digest.as_deref() == Some(digest.as_str()) {
                report.line(&format!(
                    "{label}: the draft of {tag} holds {name} with the same digest already."
                ));
                continue;
            }
            github.delete_asset(asset.id)?;
        }
        let uploaded = github.upload(&draft.upload, name, &archive.file)?;
        // An answer without a digest proves nothing, so it fails as well, as
        // the same asset fails the check of a re-run above.
        let given = uploaded.digest.as_deref().unwrap_or("none");
        if !uploaded.uploaded || uploaded.name != *name || given != digest {
            return Err(format!(
                "GitHub holds the upload of {name} to the draft of {tag} as {} with the digest \
                 {given}, {}, and the archive is {name} with {digest}",
                uploaded.name,
                if uploaded.uploaded {
                    "uploaded"
                } else {
                    "not uploaded"
                }
            ));
        }
        let done = if held.is_some() {
            "replaced"
        } else {
            "attached"
        };
        report.line(&format!(
            "{label}: {done} {name} on the draft of {tag}, {digest}."
        ));
    }
    Ok(())
}

/// Where the stage writes: the log, and the summary of the run.
struct Report<'o, 'c> {
    out: &'o mut Console<'c>,
    summary: String,
}

impl Report<'_, '_> {
    /// A line of the log, as text.
    fn line(&mut self, text: &str) {
        self.out.line(text);
    }

    /// A line of the log that the summary lists as well.
    fn say(&mut self, text: &str) {
        self.line(text);
        let _ = writeln!(self.summary, "- {text}");
    }

    /// An error, as an annotation of the run.
    fn error(&mut self, text: &str) {
        self.out
            .annotate(&annotation_at(Level::Error, None, None, text));
    }

    /// Has the runner mask `secret` in every later line of the log: the
    /// workflow command `::add-mask::`, which is the one place a secret is
    /// written, and which nobody sees. Outside a workflow run it is not
    /// written at all ([`crate::console::plain`]).
    fn mask(&mut self, secret: &str) {
        self.out.command(&format!("::add-mask::{}", data(secret)));
    }

    /// A warning, as an annotation of the run.
    fn warning(&mut self, text: &str) {
        self.out
            .annotate(&annotation_at(Level::Warning, None, None, text));
    }
}
