//! The schemas the declaration assigns: what phase 0 holds a `[[schema]]`
//! entry to, and which files an entry can hold at all.
//!
//! An entry assigns a schema file to a file or to every file of a folder, and
//! the YAML check and the JSON check hold each file it covers against the
//! schema (`run::schemas` in the program). A file whose schema or reader is
//! fixed is never held against an assigned one ([`is_fixed`]). Phase 0 judges
//! the entry with the rules a reference by path has there:
//!
//! - its `schema` is a file Git tracks, with no link on its path
//!   ([`Rule::MissingSchema`]); that it lies inside the repository is the
//!   path's own rule, decided when the declaration is read;
//! - its `path` names no file that can never be held against an assigned
//!   schema: one whose schema or reader is fixed, or a file of a format
//!   neither check covers ([`Rule::UnassignableSchema`]);
//! - it holds a file as the repository stands, or it assigns its schema to
//!   nothing ([`Rule::PointlessSchema`]), and the warning says why.
//!
//! That `path` is no pattern and that no pair of `path` and `schema` stands
//! twice is decided when the declaration is read ([`crate::ReadError`]).
//! Every list here is sorted, so that the findings read the same on every
//! computer.

use std::collections::BTreeSet;
use std::path::Path;

use crate::central::{Central, Ruling};
use crate::finding::{Finding, Rule};
use crate::model::{Assignment, Declaration};
use crate::path::RelativePath;
use crate::pattern::Pattern;
use crate::register::Register;
use crate::report::shown;
use crate::tree::Tree;

/// The checks that hold a file against an assigned schema.
const HOLDING: &[&str] = &["json", "yaml"];

/// Whether a file is one of a linter's configuration as the register names
/// them, read by its reader: its `$schema` is passed over.
#[must_use]
pub fn is_configuration(register: &Register, file: &str) -> bool {
    register
        .program
        .values()
        .flat_map(|program| {
            program
                .configuration
                .iter()
                .chain(&program.configuration_not_read)
        })
        .any(|name| file == name || file.ends_with(&format!("/{name}")))
}

/// Whether a file keeps the schema or the reader it has, whatever an entry
/// assigns: the Dependabot configuration under either of its names and the
/// declaration, whose schemas are fixed, and a linter's configuration, which
/// its reader judges.
#[must_use]
pub fn is_fixed(register: &Register, file: &str) -> bool {
    crate::dependabot::FILES.contains(&file)
        || file == crate::history::DECLARATION
        || is_configuration(register, file)
}

/// Why a file an entry covers is not held against its schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Unheld {
    /// Neither the YAML nor the JSON check covers its format.
    Format,
    /// An `[[exclude]]` entry takes it out.
    Excluded,
    /// Its schema or its reader is fixed.
    Fixed,
}

impl Unheld {
    /// What the warning says of every file of this kind.
    fn said(self) -> &'static str {
        match self {
            Self::Format => "of a format neither the YAML nor the JSON check covers",
            Self::Excluded => "taken out by an [[exclude]] entry",
            Self::Fixed => "a file whose schema or reader is fixed",
        }
    }
}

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
/// alone: a schema that is no file Git tracks, a path that names a file that
/// can never be held against an assigned schema, and an entry that holds no
/// file as the repository stands.
#[must_use]
pub fn findings(declaration: &Declaration, central: &Central, tree: &Tree) -> Vec<Finding> {
    let register = central.register();
    let holds = |file: &str| {
        register
            .check_for(file)
            .is_some_and(|check| HOLDING.contains(&check.as_str()))
    };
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
        if is_fixed(register, &written) {
            findings.push(Finding::error(
                Rule::UnassignableSchema,
                format!(
                    "{} names {}, whose schema or reader is fixed: it is never held against an \
                     assigned schema; remove the entry",
                    named(path, schema),
                    shown(&written)
                ),
            ));
            continue;
        }
        if tree.files().any(|file| file.to_string() == written) && !holds(&written) {
            findings.push(Finding::error(
                Rule::UnassignableSchema,
                format!(
                    "{} names {}, which neither the YAML nor the JSON check covers, so \
                     nothing holds it against the schema; remove the entry",
                    named(path, schema),
                    shown(&written)
                ),
            ));
            continue;
        }
        let covered: Vec<&RelativePath> = tree.files().filter(|file| path.matches(file)).collect();
        let mut why = BTreeSet::new();
        for file in &covered {
            let text = file.to_string();
            let unheld = if !holds(&text) {
                Unheld::Format
            } else if matches!(
                central.ruling(declaration, file, tree),
                Ruling::Excluded { .. }
            ) {
                Unheld::Excluded
            } else if is_fixed(register, &text) {
                Unheld::Fixed
            } else {
                why.clear();
                break;
            };
            why.insert(unheld);
        }
        let because = if covered.is_empty() {
            "matches no file Git tracks".to_owned()
        } else if why.is_empty() {
            continue;
        } else {
            format!(
                "holds no file: every file it covers is {}",
                why.into_iter()
                    .map(Unheld::said)
                    .collect::<Vec<_>>()
                    .join(", or ")
            )
        };
        findings.push(Finding::warning(
            Rule::PointlessSchema,
            format!(
                "{} {because}, so it assigns its schema to nothing; remove the entry, or \
                 correct its path",
                named(path, schema)
            ),
        ));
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
