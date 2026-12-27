//! The build `node-red` of one unit: its Node-RED flow files with a manifest,
//! in one archive a device can fetch, named for the action that hands that
//! file on as an artifact of the run.
//!
//! The steps run in this order, each in a group of the log, and the first that
//! fails ends the build:
//!
//! 1. **The flow files of the unit**: every `flows.json` and
//!    `flows_<hostname>.json` below the unit's path that the check `node-red`
//!    checks, as `nebensound-repo files` lists it
//!    ([`Context::covered`]), so that what is published has been checked. One
//!    that an `[[exclude]]` entry takes out of the check fails the build at
//!    that file, since a device would lack it. A unit without a flow file
//!    fails. The modules of Node-RED the files name are read from them
//!    ([`modules`]); two files that name one
//!    module at two versions fail the build. The files are judged once more as
//!    the check judges them ([`judged`]), on their own: the check can run for
//!    a unit around this one and accept a subflow of a flow file outside it,
//!    which the device would lack. The version is the unit's version
//!    of the run, as the plan gives it ([`Context::version`]), and the commit
//!    the one the checkout holds, `HEAD`.
//! 2. **The archive**: the manifest ([`MANIFEST`]) and every flow file, under
//!    its path from the unit's folder, at the top of one archive whose bytes
//!    depend on them alone ([`archive`]). The same commit gives the same
//!    bytes.
//!
//! The archive is named after the unit and its version, and the artifact after
//! the unit's path, its version and the commit: `flows-<path>@<version>@<sha>`,
//! the path percent-encoded as for a crate ([`encoded`]). The step's outputs
//! `artifact` and `path` give the name and the one file, which stays in the
//! build's folder in the temporary directory once the build passed.
//!
//! The build starts no program.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use serde::Serialize;

use super::Context;
use super::cargo_package::{encoded, sha256};
use super::cargo_release::{Entry, archive};
use super::typst::kept;
use crate::path::RelativePath;
use crate::repository::read_plain;
use crate::run::annotation;
use crate::run::node_red::{add, credentials, judged, modules, subflows};
use crate::workflow::{self, Log};

/// The name of the manifest in the archive.
pub const MANIFEST: &str = "manifest.json";

/// What the archive says of itself.
#[derive(Debug, Serialize)]
struct Manifest<'a> {
    /// The component, or the repository by its name.
    unit: &'a str,
    version: &'a str,
    commit: &'a str,
    /// The modules of Node-RED the flows use, each with its version, or
    /// `null` where the flows give none.
    modules: &'a BTreeMap<String, Option<String>>,
}

/// The name of the artifact of the unit at `path`: see [`encoded`].
#[must_use]
pub fn artifact(path: &str, version: &str, commit: &str) -> String {
    format!("flows-{}@{version}@{commit}", encoded(path))
}

/// What the build packs.
struct Found {
    /// The name of the archive.
    name: String,
    artifact: String,
    entries: Vec<Entry>,
}

/// Runs the build; whether it passed.
pub(super) fn run(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> bool {
    steps(context, unit, log).is_some()
}

fn steps(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> Option<()> {
    let found = log.step("Find the flow files of the unit", |log| {
        find(context, unit, log)
    })?;
    let path = log.step("Pack the archive", |log| pack(context, &found, log))?;
    match workflow::output(
        context.variables,
        &[
            ("artifact", &found.artifact),
            ("path", &path.to_string_lossy()),
        ],
    ) {
        Ok(()) => Some(()),
        Err(message) => {
            log.error(&message);
            None
        }
    }
}

/// The flow files among these paths, which the check `node-red` covers: all but
/// the credentials files, which the check refuses and no archive holds.
fn flows(files: &[RelativePath]) -> Vec<String> {
    files
        .iter()
        .map(ToString::to_string)
        .filter(|path| !credentials(path))
        .collect()
}

/// Whether the flow files, each with its path from the repository root and from
/// the unit's folder, pass as the check judges them with no other flow file
/// beside them; with what is wrong written. A subflow has to be among what is
/// packed.
fn alone(entries: &[(String, String, Vec<u8>)], log: &mut Log<'_>) -> bool {
    let defined: BTreeSet<String> = entries
        .iter()
        .flat_map(|(_, _, bytes)| subflows(bytes))
        .collect();
    let mut passed = true;
    for (file, _, bytes) in entries {
        for finding in judged(bytes, &defined) {
            let place = finding
                .position
                .map(|(line, column)| (line.to_string(), column.to_string()));
            log.annotate(&annotation(
                Some(file),
                place
                    .as_ref()
                    .map(|(line, column)| (line.as_str(), Some(column.as_str()))),
                &finding.message,
            ));
            passed = false;
        }
    }
    passed
}

/// The flow files, each under its path from the unit's folder, behind the
/// manifest; or nothing, with why written.
fn find(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> Option<Found> {
    let shown = unit.to_string();
    let check = crate::run::Check::NodeRed.name();
    let mut usable = true;
    for file in flows(&(context.excluded)(check)) {
        log.error_on(
            &file,
            "is taken out of the check node-red by an [[exclude]] entry, and the build packs only \
             flow files that were checked: remove the entry, or move the file out of the unit",
        );
        usable = false;
    }
    // Each with its path from the repository root and from the unit's folder.
    let mut entries = Vec::new();
    let mut used = BTreeMap::new();
    for file in flows(&(context.covered)(check)) {
        let read = read_plain(context.root, &file)
            .map_err(|error| format!("cannot be read: {error}"))
            .and_then(|bytes| {
                modules(&bytes)?
                    .iter()
                    .try_for_each(|(name, version)| add(&mut used, name, version.as_deref()))
                    .map(|()| bytes)
            });
        match read {
            Ok(bytes) => {
                let inside = file
                    .strip_prefix(&format!("{shown}/"))
                    .unwrap_or(&file)
                    .to_owned();
                entries.push((file.clone(), inside, bytes));
            }
            Err(message) => {
                log.error_on(&file, &message);
                usable = false;
            }
        }
    }
    if !usable {
        return None;
    }
    if !alone(&entries, log) {
        return None;
    }
    if entries.is_empty() {
        log.error(&format!(
            "'{shown}' builds node-red but holds no flow file the check node-red checks, \
             flows.json or flows_<hostname>.json."
        ));
        return None;
    }
    let Some(version) = context.version else {
        log.error(&format!(
            "The plan gives '{shown}' no version of this run, so there is no version for its \
             manifest."
        ));
        return None;
    };
    let commit = match context.repository.head() {
        Ok(commit) => commit,
        Err(error) => {
            log.error(&format!("The commit of the build is not known: {error}"));
            return None;
        }
    };
    let name = context.component.map_or_else(
        || super::docker::repository_name(context),
        ToOwned::to_owned,
    );
    let manifest = Manifest {
        unit: &name,
        version,
        commit: &commit,
        modules: &used,
    };
    // A manifest is text and maps of text, which always write.
    let text = serde_json::to_string_pretty(&manifest).unwrap_or_default() + "\n";
    log.line("The manifest:");
    log.lines(&text);
    let manifest = (MANIFEST.to_owned(), text.into_bytes(), 0o644);
    let entries = std::iter::once(manifest)
        .chain(
            entries
                .into_iter()
                .map(|(_, inside, bytes)| (inside, bytes, 0o644)),
        )
        .collect();
    let archive = format!("{name}-{version}.tar.gz");
    if !kept(&archive) {
        log.error(&format!(
            "The archive would be named {archive}, which GitHub would not keep as the name of a \
             release asset as it is: a name of ASCII letters, digits, '.', '-' and '_' that does \
             not start with a dot is kept."
        ));
        return None;
    }
    Some(Found {
        name: archive,
        artifact: artifact(&shown, version, &commit),
        entries,
    })
}

/// The archive, in a folder of its own that is kept: its path; or nothing,
/// with why written.
fn pack(context: &Context<'_>, found: &Found, log: &mut Log<'_>) -> Option<PathBuf> {
    let written = archive(&found.entries).and_then(|bytes| {
        tempfile::Builder::new()
            .prefix("build-node-red-")
            .tempdir_in(context.temp)
            .and_then(|folder| {
                fs::write(folder.path().join(&found.name), &bytes)
                    .map(|()| (folder.keep().join(&found.name), sha256(&bytes)))
            })
    });
    match written {
        Ok((path, digest)) => {
            log.line(&format!("{digest}  {}", path.display()));
            log.line(&format!(
                "The archive holds {} flow file(s) and the manifest; its artifact is '{}'.",
                found.entries.len() - 1,
                found.artifact
            ));
            Some(path)
        }
        Err(error) => {
            log.error(&format!(
                "the archive {} cannot be written in {}: {error}",
                found.name,
                context.temp.display()
            ));
            None
        }
    }
}
