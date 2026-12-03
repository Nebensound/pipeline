//! The test cases of a publish target: the release stage on a case, against
//! a double of what it publishes to ([`crate::double`]).
//!
//! After phase 0 and the plan, as for every case, each unit the plan gives a
//! version of the run and that publishes to the target is built, after the
//! version writers it selects, the way the job of its build entry builds it.
//! What the build names as its outputs `artifact` and `path` is handed on as
//! the job `Publish` fetches it: in a folder of its own named after the
//! artifact. Then `nebensound-repo release --assets <that folder>` runs, the
//! call of `Publish`, with the variables of a run whose GitHub API, crates.io
//! and index of crates.io are the double. The case's [`DOUBLE`] says what they
//! hold when the stage starts, and with `token = false` the run holds no
//! token for crates.io.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::Path;

use crate::Error;
use crate::cases::{Case, Direct, judge, tool, tool_with, writer_call};
use crate::double::{DOUBLE, Double, REPOSITORY, TOKEN, sha256};

/// Where a case runs.
pub struct At<'a> {
    /// The tool and the rest of the bench.
    pub bench: Direct<'a>,
    /// The case's repository.
    pub workspace: &'a Path,
    /// Its temporary folder, `RUNNER_TEMP`.
    pub runner: &'a Path,
}

/// One unit the plan builds and publishes to the target: its path, its build
/// and the version writers it selects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Publishing {
    /// Where it lives.
    pub path: String,
    /// Its build.
    pub build: String,
    /// The version writers it selects.
    pub writers: Vec<String>,
}

/// The units a plan of phase 0 gives a version of the run and that publish to
/// `target`, each with its build.
///
/// # Errors
///
/// When the plan is no plan.
pub fn publishing(plan: &str, target: &str) -> Result<Vec<Publishing>, Error> {
    let plan: serde_json::Value = serde_json::from_str(plan)
        .map_err(|error| Error::new(format!("the plan of phase 0 is no JSON: {error}")))?;
    let units = plan["units"].as_array().cloned().unwrap_or_default();
    let names = |value: &serde_json::Value| -> Vec<String> {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect()
    };
    Ok(plan["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|version| version["version"].is_string())
        .filter(|version| names(&version["targets"]).iter().any(|name| name == target))
        .filter_map(|version| {
            let unit = units
                .iter()
                .find(|unit| unit["kind"] == version["kind"] && unit["name"] == version["name"])?;
            Some(Publishing {
                path: unit["path"].as_str()?.to_owned(),
                build: unit["build"].as_str()?.to_owned(),
                writers: names(&version["writers"]),
            })
        })
        .collect())
}

/// Runs the case of the publish target `target` on the plan of phase 0:
/// nothing when it went as expected, else what went wrong.
///
/// # Errors
///
/// When the case cannot be run at all.
pub fn run(
    at: &At<'_>,
    target: &str,
    case: &Case,
    plan: &str,
    out: &mut dyn Write,
) -> Result<Option<String>, Error> {
    let units = publishing(plan, target)?;
    if units.is_empty() {
        return Ok(Some(format!(
            "no unit of the case publishes to `{target}` with a version of the run, so the \
             target never runs"
        )));
    }
    let place = (at.workspace, at.runner);
    let artifacts = at.runner.join("artifacts");
    let mut checksums = BTreeMap::new();
    for (index, unit) in units.iter().enumerate() {
        for writer in &unit.writers {
            if !tool(at.bench, place, writer_call(writer)?, out)?.0 {
                return Ok(Some(format!(
                    "the version writer `{writer}` fails on the case"
                )));
            }
        }
        let output = at.runner.join(format!("output-{index}"));
        let args = ["build", unit.build.as_str(), "--", unit.path.as_str()];
        let variables = [("GITHUB_OUTPUT", output.as_os_str())];
        if !tool_with(at.bench, place, &args, &variables, out)?.0 {
            return Ok(Some(format!(
                "the build `{}` of {} fails on the case",
                unit.build, unit.path
            )));
        }
        let (name, file) = handed(&output)?;
        let bytes = fs::read(&file)
            .map_err(|error| Error::new(format!("cannot read {}: {error}", file.display())))?;
        let base = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let folder = artifacts.join(&name);
        fs::create_dir_all(&folder)
            .and_then(|()| fs::write(folder.join(&base), &bytes))
            .map_err(|error| Error::new(format!("cannot hand on {name}: {error}")))?;
        checksums.insert(base, sha256(&bytes));
    }
    let described = fs::read_to_string(case.dir.join(DOUBLE)).unwrap_or_default();
    let token = described
        .parse::<toml::Table>()
        .ok()
        .and_then(|table| table.get("token").and_then(toml::Value::as_bool))
        != Some(false);
    let double = Double::start(&described, &checksums)?;
    let github = format!("{}/github", double.address);
    let index = format!("{}/index", double.address);
    let given = if token { TOKEN } else { "" };
    let variables: [(&str, &OsStr); 7] = [
        ("GITHUB_REPOSITORY", OsStr::new(REPOSITORY)),
        ("GITHUB_API_URL", OsStr::new(&github)),
        ("GITHUB_TOKEN", OsStr::new("github-token-of-the-case")),
        ("CRATES_IO_TOKEN", OsStr::new(given)),
        ("NEBENSOUND_CRATES_IO_API", OsStr::new(&double.address)),
        ("NEBENSOUND_CRATES_IO_INDEX", OsStr::new(&index)),
        ("GITHUB_STEP_SUMMARY", OsStr::new("")),
    ];
    let folder = artifacts.to_string_lossy().into_owned();
    let args = ["release", "--assets", folder.as_str()];
    let (passed, log) = tool_with(at.bench, place, &args, &variables, out)?;
    Ok(judge(&case.expect, &case.forbidden, passed, &log))
}

/// The artifact a build named in its outputs: its name and its file.
fn handed(output: &Path) -> Result<(String, std::path::PathBuf), Error> {
    let text = fs::read_to_string(output).unwrap_or_default();
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(&format!("{key}=")))
            .map(str::to_owned)
    };
    match (value("artifact"), value("path")) {
        (Some(name), Some(path)) => Ok((name, path.into())),
        _ => Err(Error::new(
            "the build names no artifact and no path in its outputs".to_owned(),
        )),
    }
}
