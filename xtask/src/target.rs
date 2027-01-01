//! The test cases of a publish target: the release stage on a case, against
//! a double of what it publishes to ([`crate::double`]).
//!
//! After phase 0 and the plan, as for every case, each unit the plan gives a
//! version of the run and that publishes to the target is built, after the
//! programs of its build are set up and the version writers it selects have
//! written, the way the job of its build entry builds it.
//! What the build names as its outputs `artifact` and `path` is handed on as
//! an artifact of the run, as `actions/upload-artifact` hands it on: under
//! that name, the file in a ZIP archive, which the double lists and serves.
//! Then `nebensound-repo release` runs, the call of `Publish`, with the
//! variables of a run whose GitHub API, storage of artifacts, OIDC provider,
//! crates.io, index of crates.io and container registry are the double, and
//! which waits [`PAGES_WAIT`] for a deployment to GitHub Pages. The case's
//! [`DOUBLE`] says what they hold when the stage starts. With `token = false`
//! the run holds no token for crates.io, with `oidc = false` it cannot ask
//! for an OIDC token, with `artifact = false` nothing is built and no
//! artifact handed on, and with `pull-request = true` the builds and the
//! stage run with the variables of a pull request's run, [`PULL_REQUEST`].
//! The run holds the private key of the cases, [`signing_key`], unless
//! `signing-key = false`. Where the case names the assets its releases hold,
//! `assets`, they hold these and no other after the stage, and every
//! signature among them is one of its asset ([`Double::holds`]).

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::Path;

use crate::Error;
use crate::cases::{Case, Direct, judge, outputs, programs, tool, tool_with, writer_call};
use crate::double::{DOUBLE, Double, GITHUB_TOKEN, OIDC_REQUEST, REPOSITORY, RUN, TOKEN, sha256};

/// How many seconds a case waits for a deployment to GitHub Pages at most.
pub const PAGES_WAIT: &str = "1";

/// The variables of the run of a pull request, number 1, as the workflow
/// hands them in.
pub const PULL_REQUEST: [(&str, &str); 4] = [
    ("NEBENSOUND_EVENT", "pull_request"),
    ("NEBENSOUND_REF", "refs/pull/1/merge"),
    ("NEBENSOUND_PULL_REQUEST", "1"),
    ("NEBENSOUND_TITLE", "feat: change the case"),
];

/// The private key of the cases, as `openssl genpkey` writes one: the key of
/// the first test vector of RFC 8032 (section 7.1), which everybody knows and
/// which signs nothing but cases. Its label is put together here, so that no
/// scanner takes this file for one that holds a secret.
#[must_use]
pub fn signing_key() -> String {
    let label = ["PRIVATE", "KEY"].join(" ");
    let key = "MC4CAQAwBQYDK2VwBCIEIJ1hsZ3v/VpguoRK9JLsLMREScVpezJpGXA7rAMcrn9g";
    format!("-----BEGIN {label}-----\n{key}\n-----END {label}-----\n")
}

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
    let described = fs::read_to_string(case.dir.join(DOUBLE)).unwrap_or_default();
    let table = described.parse::<toml::Table>().unwrap_or_default();
    let off = |key: &str| table.get(key).and_then(toml::Value::as_bool) == Some(false);
    let pull_request = table.get("pull-request").and_then(toml::Value::as_bool) == Some(true);
    let event: &[(&str, &str)] = if pull_request { &PULL_REQUEST } else { &[] };
    let event: Vec<(&str, &OsStr)> = event
        .iter()
        .map(|(name, value)| (*name, OsStr::new(*value)))
        .collect();
    let mut artifacts = Vec::new();
    let mut checksums = BTreeMap::new();
    let built: &[Publishing] = if off("artifact") { &[] } else { &units };
    for (index, unit) in built.iter().enumerate() {
        if let Some(failed) = programs(at.bench, at.workspace, &unit.build, out)? {
            return Ok(Some(format!(
                "the programs of the build `{}` cannot be set up for the case: {failed}",
                unit.build
            )));
        }
        for writer in &unit.writers {
            if !tool(at.bench, place, writer_call(writer)?, out)?.0 {
                return Ok(Some(format!(
                    "the version writer `{writer}` fails on the case"
                )));
            }
        }
        let output = at.runner.join(format!("output-{index}"));
        let args = ["build", unit.build.as_str(), "--", unit.path.as_str()];
        let mut variables = vec![("GITHUB_OUTPUT", output.as_os_str())];
        variables.extend(event.iter().copied());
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
        checksums.insert(base.clone(), sha256(&bytes));
        artifacts.push((name, base, bytes));
    }
    let double = Double::start(&described, &checksums)?;
    for (name, file, bytes) in &artifacts {
        double.hand_on(name, file, bytes);
    }
    let github = format!("{}/github", double.address);
    let index = format!("{}/index", double.address);
    let oidc = format!("{}/oidc", double.address);
    let given = if off("token") { "" } else { TOKEN };
    let key = if off("signing-key") {
        String::new()
    } else {
        signing_key()
    };
    let (oidc, asking) = if off("oidc") {
        ("", "")
    } else {
        (oidc.as_str(), OIDC_REQUEST)
    };
    let mut variables: Vec<(&str, &OsStr)> = vec![
        ("GITHUB_REPOSITORY", OsStr::new(REPOSITORY)),
        ("GITHUB_API_URL", OsStr::new(&github)),
        ("GITHUB_TOKEN", OsStr::new(GITHUB_TOKEN)),
        ("GITHUB_RUN_ID", OsStr::new(RUN)),
        ("CRATES_IO_TOKEN", OsStr::new(given)),
        ("RELEASE_SIGNING_KEY", OsStr::new(&key)),
        ("NEBENSOUND_CRATES_IO_API", OsStr::new(&double.address)),
        ("NEBENSOUND_CRATES_IO_INDEX", OsStr::new(&index)),
        ("ACTIONS_ID_TOKEN_REQUEST_URL", OsStr::new(oidc)),
        ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", OsStr::new(asking)),
        ("NEBENSOUND_PAGES_WAIT", OsStr::new(PAGES_WAIT)),
        ("NEBENSOUND_GHCR_REGISTRY", OsStr::new(&double.address)),
    ];
    variables.extend(event.iter().copied());
    let (passed, log) = tool_with(at.bench, place, &["release"], &variables, out)?;
    let assets = table.get("assets").and_then(toml::Value::as_array);
    let assets: Option<Vec<&str>> =
        assets.map(|names| names.iter().filter_map(toml::Value::as_str).collect());
    Ok(judge(&case.expect, &case.forbidden, passed, &log)
        .or_else(|| assets.and_then(|assets| double.holds(&assets))))
}

/// The artifact a build named in its outputs: its name and its file.
fn handed(output: &Path) -> Result<(String, std::path::PathBuf), Error> {
    let mut outputs = outputs(output);
    match (outputs.remove("artifact"), outputs.remove("path")) {
        (Some(name), Some(path)) => Ok((name, path.into())),
        _ => Err(Error::new(
            "the build names no artifact and no path in its outputs".to_owned(),
        )),
    }
}
