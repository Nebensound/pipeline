//! The schemas the declaration assigns: what phase 0 holds a `[[schema]]`
//! entry to.
//!
//! An entry assigns a schema file to a file or to every file of a folder, and
//! the YAML check and the JSON check hold each file it covers against the
//! schema ([`crate::run::schemas`] in the program). Phase 0 judges the entry
//! with the rules a reference by path has there:
//!
//! - its `schema` is a file Git tracks, with no link on its path
//!   ([`Rule::MissingSchema`]); that it lies inside the repository is the
//!   path's own rule, decided when the declaration is read;
//! - its `path` names no file whose schema is not the declaration's to give:
//!   the Dependabot configuration and the declaration, whose schemas are
//!   fixed, and a file of a format neither check covers, which nothing would
//!   hold against the schema ([`Rule::UnassignableSchema`]);
//! - its `path` matches a file Git tracks, or it assigns nothing
//!   ([`Rule::PointlessSchema`]).
//!
//! That `path` is no pattern and that no pair of `path` and `schema` stands
//! twice is decided when the declaration is read ([`crate::ReadError`]).
//! Every list here is sorted, so that the findings read the same on every
//! computer.

use std::collections::BTreeSet;
use std::path::Path;

use crate::central::Central;
use crate::finding::{Finding, Rule};
use crate::model::{Assignment, Declaration};
use crate::path::RelativePath;
use crate::pattern::Pattern;
use crate::report::shown;
use crate::tree::Tree;

/// The files whose schema is fixed, whatever an entry assigns: the
/// Dependabot configuration and the declaration.
const FIXED: &[&str] = &[
    ".github/dependabot.yml",
    ".github/dependabot.yaml",
    ".nebensound/repo.toml",
];

/// The checks that hold a file against an assigned schema.
const HOLDING: &[&str] = &["json", "yaml"];

/// The entries, each once, sorted by path and then by schema.
fn entries(declaration: &Declaration) -> BTreeSet<(&Pattern, &RelativePath)> {
    declaration
        .schema
        .iter()
        .map(|Assignment { path, schema }| (path, schema))
        .collect()
}

/// How an entry is named in a finding.
fn named(path: &Pattern, schema: &RelativePath) -> String {
    format!(
        "the [[schema]] entry with the path {} and the schema {}",
        shown(&path.to_string()),
        shown(&schema.to_string())
    )
}

/// What phase 0 finds wrong with the `[[schema]]` entries, from the tree
/// alone: a schema that is no file Git tracks, a path that names a file
/// whose schema the entry cannot assign, and a path that matches nothing.
#[must_use]
pub fn findings(declaration: &Declaration, central: &Central, tree: &Tree) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (path, schema) in entries(declaration) {
        if !tree.files().any(|file| file == schema) {
            findings.push(Finding::error(
                Rule::MissingSchema,
                format!(
                    "{} names a schema that is no file Git tracks, so no file can be held \
                     against it; add the schema file, or correct the path",
                    named(path, schema)
                ),
            ));
        }
        let written = path.to_string();
        let tracked = tree.files().any(|file| path.matches(file));
        if FIXED.contains(&written.as_str()) {
            findings.push(Finding::error(
                Rule::UnassignableSchema,
                format!(
                    "{} names {}, whose schema is fixed: it is held against that schema \
                     whatever an entry assigns; remove the entry",
                    named(path, schema),
                    shown(&written)
                ),
            ));
        } else if tree.files().any(|file| file.to_string() == written)
            && !central
                .register()
                .check_for(&written)
                .is_some_and(|check| HOLDING.contains(&check.as_str()))
        {
            findings.push(Finding::error(
                Rule::UnassignableSchema,
                format!(
                    "{} names {}, which neither the YAML nor the JSON check covers, so \
                     nothing holds it against the schema; remove the entry",
                    named(path, schema),
                    shown(&written)
                ),
            ));
        } else if !tracked {
            findings.push(Finding::warning(
                Rule::PointlessSchema,
                format!(
                    "{} matches no file Git tracks, so it assigns its schema to nothing; \
                     remove the entry, or correct its path",
                    named(path, schema)
                ),
            ));
        }
    }
    findings
}

/// An error for every `[[schema]]` entry whose schema, a file Git tracks, is
/// a link or lies behind one, in the repository at `root`: links are not
/// followed, so the check would not read it.
#[must_use]
pub fn linked(declaration: &Declaration, tree: &Tree, root: &Path) -> Vec<Finding> {
    entries(declaration)
        .into_iter()
        .filter(|(_, schema)| tree.files().any(|file| file == *schema))
        .filter_map(|(path, schema)| {
            let link = link_in(root, &schema.to_string())?;
            Some(Finding::error(
                Rule::MissingSchema,
                format!(
                    "{} names a schema that goes through the link {}, and links are not \
                     followed, so no file can be held against it; name the file the link \
                     points to",
                    named(path, schema),
                    shown(&link)
                ),
            ))
        })
        .collect()
}

/// The first part of `path`, from `root`, that is a symbolic link, if any:
/// links are not followed, wherever they point.
#[must_use]
pub fn link_in(root: &Path, path: &str) -> Option<String> {
    let mut at = root.to_path_buf();
    let mut shown = std::path::PathBuf::new();
    for part in Path::new(path).components() {
        at.push(part);
        shown.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
            return Some(shown.to_string_lossy().into_owned());
        }
    }
    None
}
