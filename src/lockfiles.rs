//! A manifest whose ecosystem knows a lockfile commits that lockfile.
//!
//! What is checked and built should be what was resolved, and only a lockfile
//! Git tracks says what that was. The register names, per ecosystem, the
//! lockfile that belongs to a manifest and where it stands
//! ([`crate::register::Lockfile`]); phase 0 warns, with
//! [`Rule::MissingLockfile`], for every one of them that Git does not track.
//!
//! A manifest that `[[exclude]]` takes out is passed over, like everywhere
//! else. The others that lead to the same lockfile, as the members of a Cargo
//! workspace lead to the `Cargo.lock` of its root, are reported once, at the
//! one nearest the root of the repository: the root's own manifest when it is
//! among them. Taking out only that one moves the finding to the next, so for
//! a workspace the message asks to take out every manifest that leads to the
//! lockfile.
//!
//! It is a **warning**, as a manifest nothing watches is: a missing lockfile
//! leaves what is resolved to the day of the run, and makes no statement of
//! the declaration untrue. Whether a tracked lockfile is up to date is for the
//! check of each language.
//!
//! The same search says when a unit watches an ecosystem for nothing
//! ([`pointless_watches`]): a member of a Cargo workspace never holds the
//! `Cargo.lock` its package leads to, and is right to watch `cargo` all the
//! same where a unit that contains that lockfile watches it.

use std::collections::BTreeMap;

use toml_edit::DocumentMut;

use crate::Analysis;
use crate::annotate::Coverage;
use crate::central::Central;
use crate::finding::{Finding, Rule};
use crate::ignored::{Read, folder};
use crate::path::RelativePath;
use crate::register::{Lockfile, Register, Stands};
use crate::workspace::{self, Manifests};

/// The manifests read so far, each once, through a reader.
struct Parsed<'a, 'r> {
    read: &'a Read<'r>,
    /// [`None`] for a file that is missing or does not read as TOML.
    documents: BTreeMap<RelativePath, Option<DocumentMut>>,
}

impl Manifests for Parsed<'_, '_> {
    fn manifest(&mut self, path: &RelativePath) -> Option<&DocumentMut> {
        let read = self.read;
        self.documents
            .entry(path.clone())
            .or_insert_with(|| read(path).ok().and_then(|text| text.parse().ok()))
            .as_ref()
    }
}

/// Where the lockfile of the manifest at `manifest` stands.
fn expected(
    lockfile: &Lockfile,
    manifests: &mut impl Manifests,
    manifest: &RelativePath,
) -> RelativePath {
    let place = folder(manifest);
    let place = match lockfile.stands {
        Stands::Manifest => place,
        Stands::CargoWorkspaceRoot => workspace::root_of(manifests, &place),
    };
    place.join(&lockfile.name)
}

/// The manifests this lockfile belongs to, without those an `[[exclude]]`
/// entry takes out.
fn leading<'a>(analysis: &'a Analysis, lockfile: &Lockfile) -> Vec<&'a RelativePath> {
    analysis
        .tree
        .files()
        .into_iter()
        .filter(|(node, coverage)| {
            node.path.file_name() == Some(lockfile.manifest.as_str())
                && !matches!(coverage, Coverage::Excluded { .. })
        })
        .map(|(node, _)| &node.path)
        .collect()
}

/// One lockfile Git does not track, and where it is reported.
struct Missing<'a> {
    /// The file name of the manifests that lead to it.
    manifest: &'a str,
    /// Where it stands, seen from them.
    stands: Stands,
    /// The one of them nearest the root of the repository, the first in path
    /// order among those as near.
    at: &'a RelativePath,
}

/// Every lockfile the register gives a manifest in the tree and Git does not
/// track: one warning per lockfile, at the manifest nearest the root of the
/// repository that leads to it, naming the lockfile.
#[must_use]
pub fn findings(analysis: &Analysis, register: &Register, read: &Read<'_>) -> Vec<Finding> {
    let nodes = analysis.tree.files();
    let mut manifests = Parsed {
        read,
        documents: BTreeMap::new(),
    };
    let mut missing: BTreeMap<RelativePath, Missing<'_>> = BTreeMap::new();
    let lockfiles = register
        .ecosystem
        .values()
        .filter_map(|ecosystem| ecosystem.lockfile.as_ref());
    for lockfile in lockfiles {
        for path in leading(analysis, lockfile) {
            let expected = expected(lockfile, &mut manifests, path);
            if nodes.iter().any(|(other, _)| other.path == expected) {
                continue;
            }
            let found = missing.entry(expected).or_insert(Missing {
                manifest: &lockfile.manifest,
                stands: lockfile.stands,
                at: path,
            });
            if path.segments().len() < found.at.segments().len() {
                found.at = path;
            }
        }
    }
    missing
        .into_iter()
        .map(|(expected, missing)| {
            Finding::warning(
                Rule::MissingLockfile,
                format!(
                    "the lockfile of this {manifest} is {expected}, {stands}, and Git does not \
                     track it; what is checked and built is then resolved anew in each run. \
                     Commit {expected}, or take out {which} with an [[exclude]] entry and its \
                     reason",
                    manifest = missing.manifest,
                    stands = missing.stands,
                    which = match missing.stands {
                        Stands::Manifest => "the manifest",
                        // The members of the workspace lead to the same
                        // lockfile: taking out the one reported only moves
                        // the finding to the next.
                        Stands::CargoWorkspaceRoot => {
                            "every manifest that leads to it, such as the folder of the workspace,"
                        }
                    },
                ),
            )
            .at(missing.at.clone())
        })
        .collect()
}

/// Every unit that has an ecosystem watched and holds no manifest of it: one
/// warning per unit and ecosystem, at the folder of the unit.
///
/// Two are passed over: an ecosystem of the base set, which no unit chose,
/// and a unit whose own manifests lead to a lockfile outside it that another
/// unit watches, as a member of a Cargo workspace leads to the `Cargo.lock`
/// of the root.
///
/// It is a **warning**: a watch without a manifest updates nothing, and makes
/// no statement of the declaration untrue.
#[must_use]
pub fn pointless_watches(analysis: &Analysis, central: &Central, read: &Read<'_>) -> Vec<Finding> {
    let register = central.register();
    let nodes = analysis.tree.files();
    let mut manifests = Parsed {
        read,
        documents: BTreeMap::new(),
    };
    let mut findings = Vec::new();
    for unit in &analysis.units {
        for ecosystem in &unit.pipeline.dependabot {
            let holds = nodes.iter().any(|(node, _)| {
                unit.path.contains(&node.path)
                    && register.ecosystem_of(&node.path.to_string()) == Some(ecosystem)
            });
            if holds || central.base_dependabot().contains(ecosystem) {
                continue;
            }
            let lockfile = register
                .ecosystem
                .get(ecosystem)
                .and_then(|definition| definition.lockfile.as_ref());
            let watched_outside = lockfile.is_some_and(|lockfile| {
                leading(analysis, lockfile)
                    .into_iter()
                    .filter(|path| unit.path.contains(path))
                    .map(|path| expected(lockfile, &mut manifests, path))
                    .filter(|expected| !unit.path.contains(expected))
                    .any(|expected| {
                        analysis.units.iter().any(|other| {
                            other.path.contains(&expected)
                                && other.pipeline.dependabot.contains(ecosystem)
                        })
                    })
            });
            if !watched_outside {
                findings.push(
                    Finding::warning(
                        Rule::PointlessWatch,
                        format!("this unit has {ecosystem} watched and holds no manifest for it"),
                    )
                    .about(unit.name.clone())
                    .at(unit.path.clone()),
                );
            }
        }
    }
    findings
}
