//! A package that goes to crates.io can go there.
//!
//! crates.io takes what a package needs from the `Cargo.toml` inside the file
//! the build packaged, and refuses an upload it cannot take, after the merge,
//! in the job `Publish`. So phase 0 holds every unit that publishes to the
//! target `crates.io` to what the upload needs, on the pull request already:
//!
//! - [`Rule::UnpublishedPathDependency`]: every package it requires by path,
//!   those taken from the workspace with `workspace = true` included, is a
//!   unit that publishes to crates.io itself; a dev-dependency counts only
//!   where it ends up in the package: where it names a version, or points at
//!   a unit the version writer `cargo` gives one. Cargo leaves any other out. crates.io holds no other package, and such a unit is held to the
//!   same rule, so the requirement is followed through;
//! - [`Rule::IncompleteCrateMetadata`]: its package has a `description`, and a
//!   `license` or a `license-file`, also taken from the workspace;
//! - [`Rule::UnpublishableCrate`]: its Cargo `publish` does not exclude
//!   crates.io: neither `false` nor a list without `crates-io`.
//!
//! A unit whose `Cargo.toml` is missing or does not read as TOML, or holds no
//! package, is passed over: the build reports that.

use std::collections::BTreeMap;

use toml_edit::{DocumentMut, Item, TableLike};

use crate::Analysis;
use crate::finding::{Finding, Rule};
use crate::ignored::Read;
use crate::path::RelativePath;
use crate::workspace::{self, Manifests, resolve};

/// The publish target this module holds units to.
pub const CRATES_IO: &str = "crates.io";

/// The name Cargo gives crates.io in a package's `publish`.
const CARGO_NAME: &str = "crates-io";

/// The version writer that gives a unit's package its version.
const CARGO_WRITER: &str = "cargo";

/// The table of a manifest that lists the dependencies of its tests.
const DEV: &str = "dev-dependencies";

/// The tables of a manifest that list dependencies.
const DEPENDENCIES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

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

/// The findings about every unit that publishes to crates.io, each at its
/// `Cargo.toml`.
#[must_use]
pub fn findings(analysis: &Analysis, read: &Read<'_>) -> Vec<Finding> {
    let publishing: Vec<&RelativePath> = analysis
        .units
        .iter()
        .filter(|unit| {
            unit.pipeline
                .targets()
                .iter()
                .any(|target| target.as_str() == CRATES_IO)
        })
        .map(|unit| &unit.path)
        .collect();
    // The units the version writer `cargo` gives a version.
    let writes: Vec<&RelativePath> = analysis
        .units
        .iter()
        .filter(|unit| {
            unit.pipeline
                .version
                .iter()
                .any(|name| name.as_str() == CARGO_WRITER)
        })
        .map(|unit| &unit.path)
        .collect();
    let mut manifests = Parsed {
        read,
        documents: BTreeMap::new(),
    };
    let mut found = Vec::new();
    for unit in analysis
        .units
        .iter()
        .filter(|unit| publishing.contains(&&unit.path))
    {
        let path = unit.path.join("Cargo.toml");
        let root = workspace::root_of(&mut manifests, &unit.path);
        let shared = manifests
            .manifest(&root.join("Cargo.toml"))
            .cloned()
            .unwrap_or_default();
        let Some(manifest) = manifests.manifest(&path) else {
            continue;
        };
        let Some(package) = manifest.get("package").and_then(Item::as_table_like) else {
            continue;
        };
        let name = package
            .get("name")
            .and_then(Item::as_str)
            .unwrap_or("<unnamed>")
            .to_owned();
        let at = |(rule, message): (Rule, String)| {
            Finding::error(rule, message)
                .about(unit.name.clone())
                .at(path.clone())
        };
        found.extend(
            package_findings(package, &shared, &name)
                .into_iter()
                .map(at),
        );
        let needs = needs(manifest, &unit.path, &shared, &root, &writes);
        for (key, needed) in needs {
            if publishing.contains(&&needed) {
                continue;
            }
            found.push(at((
                Rule::UnpublishedPathDependency,
                format!(
                    "the package {name} goes to crates.io, and it requires {key} by path from \
                     {needed}, which does not publish to crates.io itself; crates.io would \
                     refuse a crate that requires a package it does not hold. Let the unit at \
                     {needed} publish to crates.io as well, or drop the dependency"
                ),
            )));
        }
    }
    found
}

/// What the `[package]` of a package named `name` lacks for crates.io, with
/// the fields it takes from the manifest `shared` at the root of its
/// workspace.
fn package_findings(
    package: &dyn TableLike,
    shared: &DocumentMut,
    name: &str,
) -> Vec<(Rule, String)> {
    let mut found = Vec::new();
    let field = |key: &str| field(package, shared, key);
    if field("description").is_none_or(|value| value.as_str().is_none_or(str::is_empty)) {
        found.push((
            Rule::IncompleteCrateMetadata,
            format!(
                "the package {name} goes to crates.io, and it has no description; crates.io \
                 refuses a crate without one. Write `description` under [package]"
            ),
        ));
    }
    let licensed = ["license", "license-file"].iter().any(|key| {
        field(key).is_some_and(|value| value.as_str().is_some_and(|text| !text.is_empty()))
    });
    if !licensed {
        found.push((
            Rule::IncompleteCrateMetadata,
            format!(
                "the package {name} goes to crates.io, and it names neither a license nor a \
                 license file; crates.io refuses a crate without one. Write `license` or \
                 `license-file` under [package]"
            ),
        ));
    }
    if let Some(publish) = field("publish") {
        let excludes = match &publish {
            toml_edit::Value::Boolean(allowed) => !*allowed.value(),
            toml_edit::Value::Array(registries) => !registries
                .iter()
                .any(|registry| registry.as_str() == Some(CARGO_NAME)),
            _ => false,
        };
        if excludes {
            found.push((
                Rule::UnpublishableCrate,
                format!(
                    "the package {name} goes to crates.io, and its `publish` in Cargo.toml is {} \
                     and excludes crates.io. Remove `publish`, or name `{CARGO_NAME}` in it",
                    publish.to_string().trim()
                ),
            ));
        }
    }
    found
}

/// The value of a key of `[package]`, or of `[workspace.package]` in the
/// manifest at the root of the workspace when the package takes it from
/// there with `workspace = true`.
fn field(package: &dyn TableLike, shared: &DocumentMut, key: &str) -> Option<toml_edit::Value> {
    let item = package.get(key)?;
    let inherited = item
        .as_table_like()
        .and_then(|table| table.get("workspace"))
        .and_then(Item::as_bool)
        == Some(true);
    if inherited {
        return shared
            .get("workspace")
            .and_then(|workspace| workspace.get("package"))
            .and_then(|table| table.get(key))
            .and_then(Item::as_value)
            .cloned();
    }
    item.as_value().cloned()
}

/// Every package the manifest at `folder` requires by path, by the key it
/// names it with, also per platform, and through `workspace = true` from the
/// `[workspace.dependencies]` of the manifest `shared` at `root`.
fn needs(
    manifest: &DocumentMut,
    folder: &RelativePath,
    shared: &DocumentMut,
    root: &RelativePath,
    writes: &[&RelativePath],
) -> Vec<(String, RelativePath)> {
    let mut tables: Vec<(&str, &dyn TableLike)> = DEPENDENCIES
        .iter()
        .filter_map(|kind| Some((*kind, manifest.get(kind).and_then(Item::as_table_like)?)))
        .collect();
    if let Some(platforms) = manifest.get("target").and_then(Item::as_table_like) {
        for (_, platform) in platforms.iter() {
            tables.extend(DEPENDENCIES.iter().filter_map(|kind| {
                Some((*kind, platform.get(kind).and_then(Item::as_table_like)?))
            }));
        }
    }
    let workspace = shared
        .get("workspace")
        .and_then(|workspace| workspace.get("dependencies"))
        .and_then(Item::as_table_like);
    let mut found = Vec::new();
    for (kind, table) in tables {
        for (key, dependency) in table.iter() {
            let Some(dependency) = dependency.as_table_like() else {
                continue;
            };
            let inherited = dependency.get("workspace").and_then(Item::as_bool) == Some(true);
            let entry = if inherited {
                workspace.and_then(|shared| shared.get(key))
            } else {
                table.get(key)
            };
            let from = if inherited { root } else { folder };
            let written = entry.and_then(|entry| entry.get("path"));
            let Some(path) = written
                .and_then(Item::as_str)
                .and_then(|path| resolve(from, path))
            else {
                continue;
            };
            // A dev-dependency by path ends up in the package only with a
            // version: one it names, or one the version writer gives the unit
            // it points at. Cargo leaves any other out.
            let versioned = dependency.get("version").is_some()
                || entry.and_then(|entry| entry.get("version")).is_some()
                || writes.contains(&&path);
            if kind != DEV || versioned {
                found.push((key.to_owned(), path));
            }
        }
    }
    found
}
