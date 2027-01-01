//! The publish target `release-assets`: the archives a unit's build handed on,
//! attached to the unit's release while it is a draft.
//!
//! The stage takes the artifacts of the run's builds itself, through the API
//! of GitHub ([`super::artifacts`]). They are data: nothing of them is
//! started.
//!
//! A unit takes archives when its pipeline publishes to `release-assets` and
//! the plan starts its build ([`declared`]). Before anything is written, the
//! stage holds the names the listing of the run gives against what the
//! release needs, and then the artifacts it takes ([`found`]):
//!
//! - every target of the build has its artifact, named as the build names it
//!   (`<kind>-<path>@<version>@<commit>@<target>`, the path percent-encoded);
//!   a build without targets has the one artifact without the last part; an
//!   artifact that expired is missing;
//! - every artifact of the unit's build belongs to the version the stage
//!   releases and to the commit at hand, and is for a target of the build;
//! - every artifact it takes holds exactly one plain file, the archive, whose
//!   name names its target ([`super::artifacts::Artifacts::fetch`]);
//! - an artifact of the kind `firmware` holds an archive of firmware files,
//!   and the release takes each of those files in its place
//!   ([`super::artifacts::Artifacts::firmware`]), since whoever flashes a
//!   board takes the one file for it;
//! - no two archives of one release carry the same name.
//!
//! Where the register asks for it, each archive then gets its signature, a
//! file of its own that goes to the release beside it ([`super::signature`]).
//!
//! Anything else is named, and nothing is written. Artifacts of other units, or
//! of other kinds, are not this target's, are passed over and are not fetched.

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::artifacts::{Artifacts, FIRMWARE_SIZE};
use super::github::Artifact;
use super::signature::Signer;
use crate::build::cargo_package::encoded;
use crate::build::platformio;
use crate::finding::UnitName;
use crate::path::RelativePath;
use crate::{Analysis, Central, plan};

/// The publish target the release stage carries out itself.
pub const TARGET: &str = "release-assets";

/// A unit whose build's archives go to its release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    /// Which unit it is.
    pub name: UnitName,
    /// Where it lives: its artifacts are named after it.
    pub path: RelativePath,
    /// Its build, as the register names it.
    pub build: String,
    /// The kind of artifact its build produces, the first part of the name of
    /// every artifact it hands on.
    pub produces: String,
    /// The targets the register lists for its build, each with an artifact of
    /// its own; empty for a build without targets, which hands on one.
    pub targets: Vec<String>,
    /// The `package.name` of its `Cargo.toml` at the commit at hand, which
    /// the crate it publishes to crates.io carries
    /// ([`super::crates_io::with_packages`]); [`None`] where that was not
    /// read or names none.
    pub package: Option<String>,
    /// Whether the register asks for a signature of every asset of its build
    /// ([`super::signature`]).
    pub signed: bool,
    /// The largest archive it takes, in bytes, refused before it is read;
    /// [`None`] for no bound.
    pub limit: Option<u64>,
}

/// Every unit that publishes to [`TARGET`] and whose build the plan starts, in
/// the order of the plan.
#[must_use]
pub fn declared(analysis: &Analysis, central: &Central) -> Vec<Declared> {
    declared_for(analysis, central, TARGET)
}

/// Every unit that publishes to `target` and whose build the plan starts, in
/// the order of the plan.
#[must_use]
pub fn declared_for(analysis: &Analysis, central: &Central, target: &str) -> Vec<Declared> {
    let plan = plan::plan(analysis, central);
    plan.units
        .iter()
        .filter_map(|unit| {
            let (build, entry) = unit
                .build
                .as_ref()
                .and_then(|build| central.register().build.get_key_value(build))?;
            plan.versions
                .iter()
                .any(|versioned| {
                    versioned.unit.name == unit.name
                        && versioned
                            .targets
                            .iter()
                            .any(|named| named.as_str() == target)
                })
                .then(|| Declared {
                    name: unit.name.clone(),
                    path: unit.path.clone(),
                    build: build.to_string(),
                    produces: entry.produces.to_string(),
                    targets: entry.targets.keys().cloned().collect(),
                    package: None,
                    signed: entry.signed,
                    limit: None,
                })
        })
        .collect()
}

/// The name of the artifact a build of the unit at `path` hands on for a
/// version, a commit and a target, or without one for a build without
/// targets: as the builds name them.
#[must_use]
pub fn artifact(
    produces: &str,
    path: &RelativePath,
    version: &str,
    commit: &str,
    target: Option<&str>,
) -> String {
    let mut name = format!(
        "{produces}-{}@{version}@{commit}",
        encoded(&path.to_string())
    );
    if let Some(target) = target {
        name.push('@');
        name.push_str(target);
    }
    name
}

/// An archive to attach to a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    /// The name it carries on the release: the name of its file.
    pub name: String,
    /// The file.
    pub file: PathBuf,
    /// Its SHA-256, in small hexadecimal digits.
    pub sha256: String,
}

/// The archives of the unit for its release of `version` from `commit`, from
/// the artifacts of the run, in the order of the targets. The names of the
/// listing decide first, and only when they give nothing to refuse are the
/// artifacts the release takes fetched. With a `signer`, each archive is
/// followed by its signature.
///
/// # Errors
///
/// The inner error is every reason the archives are not the ones the release
/// needs, one sentence each. The outer error is a listing that cannot be read.
pub fn found(
    artifacts: &Artifacts<'_>,
    unit: &Declared,
    version: &str,
    commit: &str,
    signer: Option<&Signer>,
) -> Result<Result<Vec<Archive>, Vec<String>>, String> {
    let taken = match named(artifacts.listing()?, unit, version, commit) {
        Ok(taken) => taken,
        Err(problems) => return Ok(Err(problems)),
    };
    let mut problems = Vec::new();
    let mut archives: Vec<Archive> = Vec::new();
    for (target, listed) in taken {
        let name = &listed.name;
        match artifacts.fetch(listed, unit.limit) {
            Ok(archive) => match target {
                Some(target) if !archive.name.contains(&format!("-{target}.")) => {
                    problems.push(format!(
                        "the artifact {name} holds {}, whose name does not name {target}",
                        archive.name
                    ));
                }
                _ if unit.produces == platformio::PRODUCES => {
                    match artifacts.firmware(&archive, FIRMWARE_SIZE) {
                        Ok(files) => archives.extend(files),
                        Err(problem) => problems.push(format!("the artifact {name}: {problem}")),
                    }
                }
                _ => archives.push(archive),
            },
            Err(problem) => problems.push(problem),
        }
    }
    if let Some(signer) = signer {
        let mut both = Vec::new();
        for archive in archives {
            match signer.sign(&archive) {
                Ok(signature) => both.extend([archive, signature]),
                Err(problem) => problems.push(problem),
            }
        }
        archives = both;
    }
    for (index, archive) in archives.iter().enumerate() {
        if archives[..index]
            .iter()
            .any(|earlier| earlier.name == archive.name)
        {
            problems.push(format!(
                "two artifacts hold an archive named {}, and a release takes one file of a name",
                archive.name
            ));
        }
    }
    Ok(if problems.is_empty() {
        Ok(archives)
    } else {
        Err(problems)
    })
}

/// The artifacts of the listing that the unit's release takes, each with its
/// target, in the order of the targets, decided by their names alone; else
/// every reason the names are not the ones the release needs. Of several
/// artifacts of one name, the one created last counts, the one with the
/// highest number; an artifact that expired is missing.
pub(super) fn named<'l>(
    listing: &'l [Artifact],
    unit: &'l Declared,
    version: &str,
    commit: &str,
) -> Result<Vec<(Option<&'l str>, &'l Artifact)>, Vec<String>> {
    let expected: Vec<Option<&str>> = if unit.targets.is_empty() {
        vec![None]
    } else {
        unit.targets
            .iter()
            .map(|target| Some(target.as_str()))
            .collect()
    };
    let prefix = format!("{}-{}@", unit.produces, encoded(&unit.path.to_string()));
    let mut problems = Vec::new();
    let names: BTreeSet<&str> = listing.iter().map(|listed| listed.name.as_str()).collect();
    for name in names {
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        let parts: Vec<&str> = rest.split('@').collect();
        let (built, from, target) = match (parts.as_slice(), unit.targets.is_empty()) {
            ([built, from], true) => (*built, *from, None),
            ([built, from, target], false) => (*built, *from, Some(*target)),
            _ => {
                problems.push(format!(
                    "the artifact {name} does not read as one of the build {}, which names its \
                     artifacts {}",
                    unit.build,
                    artifact(
                        &unit.produces,
                        &unit.path,
                        "<version>",
                        "<commit>",
                        (!unit.targets.is_empty()).then_some("<target>")
                    )
                ));
                continue;
            }
        };
        if built != version {
            problems.push(format!(
                "the artifact {name} holds an archive of {built}, and this run releases {version}"
            ));
        } else if from != commit {
            problems.push(format!(
                "the artifact {name} was built from {from}, and this run releases {commit}"
            ));
        } else if !expected.contains(&target) {
            problems.push(format!(
                "the artifact {name} is for {}, which the build {} does not list",
                target.unwrap_or_default(),
                unit.build
            ));
        }
    }
    let mut taken = Vec::new();
    for target in &expected {
        let wanted = artifact(&unit.produces, &unit.path, version, commit, *target);
        let what = target.map_or_else(
            || "the archive".to_owned(),
            |target| format!("the archive for {target}"),
        );
        let latest = listing
            .iter()
            .filter(|listed| listed.name == wanted)
            .max_by_key(|listed| listed.id);
        match latest {
            None => problems.push(format!(
                "{what} is missing: the run's builds handed on no artifact {wanted}"
            )),
            Some(listed) if listed.expired => {
                problems.push(format!("{what} is missing: the artifact {wanted} expired"));
            }
            Some(listed) => taken.push((*target, listed)),
        }
    }
    if problems.is_empty() {
        Ok(taken)
    } else {
        Err(problems)
    }
}
