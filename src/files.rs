//! The files one check covers in one unit, as a building block takes them.
//!
//! A building block checks exactly these files and reads no ignore mechanism
//! of its own tools, so `.nebensound/repo.toml` is the only place where a
//! repository takes a file out of a check: what an `[[exclude]]` entry takes
//! out, with its reason, is not in the list of a check. [`excluded`] names it
//! for a build that has to see every file of its kind.
//!
//! How far a unit reaches is decided in one place: every file below its path,
//! for the list of a check and for what is excluded from it alike.
//!
//! The answer is asked for a check and a unit **as the plan starts them**.
//! A check runs once, at the outermost unit it is in force for, and covers
//! every file below that unit; asking for a pair the plan does not start is
//! refused rather than answered with a list nobody checks.
//!
//! Beside these lists, [`below`] names every file of a unit, for the build
//! that publishes the files as they are.

use std::fmt;

use crate::annotate::Coverage;
use crate::path::RelativePath;
use crate::{Analysis, Central};

use crate::plan::plan;
use crate::report::shown;

/// Why there is no list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The register knows no check of this name.
    UnknownCheck(String),
    /// The plan does not start this check at this path.
    NotStarted {
        /// The check that was asked for.
        check: String,
        /// The path that was asked for.
        unit: RelativePath,
    },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownCheck(check) => {
                write!(f, "the register has no check {:?}", shown(check))
            }
            Self::NotStarted { check, unit } => write!(
                f,
                "the plan does not start the {check} check at {}; `plan` says where it runs",
                shown(&unit.to_string())
            ),
        }
    }
}

/// The files the check covers in the unit at this path, in path order.
///
/// # Errors
///
/// Returns [`Refusal`] when the register knows no such check, or when the
/// plan does not start it at this path.
pub fn files<'a>(
    analysis: &'a Analysis,
    central: &Central,
    check: &str,
    unit: &RelativePath,
) -> Result<Vec<&'a RelativePath>, Refusal> {
    let Some(check) = central
        .register()
        .check
        .keys()
        .find(|known| known.as_str() == check)
    else {
        return Err(Refusal::UnknownCheck(check.to_owned()));
    };
    let started = plan(analysis, central)
        .units
        .iter()
        .any(|planned| planned.path == *unit && planned.checks.contains(check));
    if !started {
        return Err(Refusal::NotStarted {
            check: check.to_string(),
            unit: unit.clone(),
        });
    }
    Ok(covered(analysis, check.as_str(), unit))
}

/// The files below this path that the check covers, less what `[[exclude]]`
/// takes out, in path order: the list of [`files`], without asking whether
/// the plan starts the check at this path. A unit below the one that runs the
/// check, such as a unit that builds what it covers, gets its share of that
/// unit's files.
#[must_use]
pub fn covered<'a>(
    analysis: &'a Analysis,
    check: &str,
    unit: &RelativePath,
) -> Vec<&'a RelativePath> {
    reached(analysis, unit)
        .into_iter()
        .filter(
            |(_, coverage)| matches!(coverage, Coverage::Covered(name) if name.as_str() == check),
        )
        .map(|(path, _)| path)
        .collect()
}

/// The files below this path whose kind the check covers and that an
/// `[[exclude]]` entry takes out as a whole, in path order: the files of that
/// kind which [`covered`] leaves out because they are excluded. A build that
/// has to see every file of its kind in the unit fails on each of them.
#[must_use]
pub fn excluded<'a>(
    analysis: &'a Analysis,
    central: &Central,
    check: &str,
    unit: &RelativePath,
) -> Vec<&'a RelativePath> {
    reached(analysis, unit)
        .into_iter()
        .filter(|(path, coverage)| {
            matches!(coverage, Coverage::Excluded { .. })
                && central
                    .register()
                    .check_for(&path.to_string())
                    .is_some_and(|kind| kind.as_str() == check)
        })
        .map(|(path, _)| path)
        .collect()
}

/// The files the unit at this path reaches, each with what holds for it, in
/// path order: every file below its path. [`covered`] and [`excluded`] both
/// ask here, so that the reach of a unit is decided in one place.
fn reached<'a>(
    analysis: &'a Analysis,
    unit: &RelativePath,
) -> Vec<(&'a RelativePath, &'a Coverage)> {
    analysis
        .tree
        .files()
        .into_iter()
        .filter(|(node, _)| unit.contains(&node.path))
        .map(|(node, coverage)| (&node.path, coverage))
        .collect()
}

/// The files below this path that Git tracks, in path order: every file of
/// the unit, whatever kind it is and whichever check covers it, as the build
/// `static` publishes them. An `[[exclude]]` entry concerns the checks, not
/// what a unit holds, so it takes nothing out here.
#[must_use]
pub fn below<'a>(analysis: &'a Analysis, unit: &RelativePath) -> Vec<&'a RelativePath> {
    analysis
        .tree
        .files()
        .into_iter()
        .filter(|(node, _)| unit.contains(&node.path))
        .map(|(node, _)| &node.path)
        .collect()
}

/// The list as it is printed: one path per line, escaped like every other
/// path the tool prints, or with `zero` each path as it stands, ended by a
/// zero byte, for a program to read.
#[must_use]
pub fn render(files: &[&RelativePath], zero: bool) -> String {
    files
        .iter()
        .map(|file| {
            if zero {
                format!("{file}\0")
            } else {
                format!("{}\n", shown(&file.to_string()))
            }
        })
        .collect()
}
