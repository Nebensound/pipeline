//! What each event of the caller runs.
//!
//! `nebensound.yml` hands the event and the ref of the run to every call of the
//! tool, and the tool decides from them which run resolves versions of its own
//! (`workflow::off_main`, whose tests show it). The workflow itself decides only
//! what GitHub evaluates before any job: the concurrency group of a run, that
//! Publish runs after a push to `main` alone, and which job holds which
//! permissions.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::fs;
use std::path::Path;

use yaml_rust2::{Yaml, YamlLoader};

/// The text of a file of the repository.
fn text(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(path))
        .unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// `nebensound.yml`, parsed.
fn workflow() -> Yaml {
    YamlLoader::load_from_str(&text(".github/workflows/nebensound.yml")).unwrap()[0].clone()
}

#[test]
fn the_workflow_hands_the_event_and_the_ref_to_the_whole_run() {
    let env = workflow()["env"].as_hash().unwrap().clone();
    let handed: Vec<(&str, &str)> = env
        .iter()
        .map(|(name, value)| (name.as_str().unwrap(), value.as_str().unwrap()))
        .collect();
    assert_eq!(
        handed,
        [
            ("NEBENSOUND_EVENT", "${{ github.event_name }}"),
            ("NEBENSOUND_REF", "${{ github.ref }}"),
        ]
    );
}

#[test]
fn publish_runs_after_a_push_to_main_only() {
    let condition = workflow()["jobs"]["publish"]["if"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        condition.contains("github.event_name == 'push' && github.ref == 'refs/heads/main'"),
        "{condition}"
    );
}

#[test]
fn a_scheduled_run_has_a_group_of_its_own_outside_the_release_queue() {
    let concurrency = workflow()["concurrency"].clone();
    let group = concurrency["group"].as_str().unwrap();
    // A pull request's group, the release queue of the pushes, and one group
    // for every other run, on the schedule or by hand.
    assert_eq!(
        group,
        "${{ github.event_name == 'pull_request' \
         && format('nebensound-{0}-{1}', github.repository, github.ref) \
         || github.event_name == 'push' \
         && format('nebensound-{0}', github.repository) \
         || format('nebensound-{0}-scheduled', github.repository) }}"
    );
    // Only a pull request's run is cancelled; every other run keeps its place
    // in its queue.
    assert_eq!(
        concurrency["cancel-in-progress"].as_str(),
        Some("${{ github.event_name == 'pull_request' }}")
    );
    assert_eq!(
        concurrency["queue"].as_str(),
        Some("${{ github.event_name == 'pull_request' && 'single' || 'max' }}")
    );
}

#[test]
fn only_the_call_of_the_release_stage_reads_a_secret_and_only_the_signing_key() {
    // The caller hands the repository's secrets on, and a secret reaches a
    // job only where the workflow names it. Apart from the one line that
    // hands the step `Release` of Publish the key it signs with, the word does
    // not occur in the workflow or in an action it calls, in any spelling or
    // case: that rules
    // out `secrets.X`, `secrets[..]`, `toJSON(secrets)`, a bare `secrets` and
    // a `secrets:` key that hands everything on to a further workflow.
    let mut files = vec![".github/workflows/nebensound.yml".to_owned()];
    for action in
        fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/actions")).unwrap()
    {
        let name = action.unwrap().file_name().into_string().unwrap();
        files.push(format!(".github/actions/{name}/action.yml"));
    }
    let key = "${{ secrets.RELEASE_SIGNING_KEY }}";
    let allowed = format!("          RELEASE_SIGNING_KEY: {key}");
    let mut read = 0;
    for file in &files {
        for (number, line) in text(file).lines().enumerate() {
            if line == allowed {
                read += 1;
                continue;
            }
            assert!(
                !line.to_lowercase().contains("secrets"),
                "{file}:{}: {line}",
                number + 1
            );
        }
    }
    assert!(files.len() > 1, "{files:?}");
    assert_eq!(read, 1);
    let workflow = workflow();
    let release = workflow["jobs"]["publish"]["steps"]
        .as_vec()
        .unwrap()
        .iter()
        .find(|step| step["name"].as_str() == Some("Release"))
        .unwrap();
    assert_eq!(release["env"]["RELEASE_SIGNING_KEY"].as_str(), Some(key));
}

/// The jobs a job of `nebensound.yml` waits for.
fn needs(job: &str) -> Vec<String> {
    workflow()["jobs"][job]["needs"]
        .as_vec()
        .unwrap()
        .iter()
        .map(|need| need.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_builds_start_after_the_checks_and_check_gathers_every_job() {
    let jobs = workflow()["jobs"].as_hash().unwrap().clone();
    let names: Vec<&str> = jobs.keys().map(|key| key.as_str().unwrap()).collect();
    assert_eq!(names, ["declare", "checks", "builds", "check", "publish"]);
    // No closing job of the builds: `Check` is the one name a ruleset
    // requires.
    assert!(
        jobs.values()
            .all(|job| job["name"].as_str() != Some("Build")),
        "{names:?}"
    );
    assert_eq!(needs("builds"), ["declare", "checks"]);
    let condition = workflow()["jobs"]["builds"]["if"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        condition.contains("needs.checks.result == 'success'"),
        "{condition}"
    );
    assert_eq!(needs("check"), ["declare", "checks", "builds"]);
    // Check runs whatever the jobs before it found, but ends as cancelled
    // with a cancelled run, so that a run a newer one replaced leaves no
    // failed Check behind.
    assert_eq!(
        workflow()["jobs"]["check"]["if"].as_str(),
        Some("${{ !cancelled() }}")
    );
    assert_eq!(needs("publish"), ["declare", "check"]);
}

/// The permissions a job of `nebensound.yml` asks for, in the order it names
/// them; the workflow's own for a job that names none.
fn permissions(job: &str) -> Vec<(String, String)> {
    let workflow = workflow();
    let asked = &workflow["jobs"][job]["permissions"];
    let asked = if asked.is_badvalue() {
        &workflow["permissions"]
    } else {
        asked
    };
    asked
        .as_hash()
        .unwrap()
        .iter()
        .map(|(name, level)| {
            (
                name.as_str().unwrap().to_owned(),
                level.as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[test]
fn only_publish_may_write_or_deploy_and_it_runs_no_code_of_the_repository() {
    // Every job that runs code of the repository, or reads it, holds a token
    // that only reads.
    for job in ["declare", "checks", "builds", "check"] {
        assert_eq!(
            permissions(job),
            [("contents".to_owned(), "read".to_owned())],
            "{job}"
        );
    }
    // Publish alone writes, and holds what a deployment to GitHub Pages
    // needs, `pages: write` and the OIDC token of the job, and what a push to
    // the container registry needs, `packages: write`.
    let publish = permissions("publish");
    let asked: Vec<(&str, &str)> = publish
        .iter()
        .map(|(name, level)| (name.as_str(), level.as_str()))
        .collect();
    assert_eq!(
        asked,
        [
            ("contents", "write"),
            ("id-token", "write"),
            ("pages", "write"),
            ("packages", "write"),
            ("actions", "read"),
        ]
    );
    // It gets an environment only for crates.io, none for GitHub Pages, and
    // starts no step that runs code of the repository: it checks out, gets
    // the tool, and calls it.
    assert_eq!(
        workflow()["jobs"]["publish"]["environment"].as_str(),
        Some("${{ needs.declare.outputs.crates-io == 'true' && 'stable' || '' }}")
    );
    let runs: Vec<String> = workflow()["jobs"]["publish"]["steps"]
        .as_vec()
        .unwrap()
        .iter()
        .filter_map(|step| step["run"].as_str().map(ToOwned::to_owned))
        .collect();
    assert_eq!(runs, ["nebensound-repo -C \"$GITHUB_WORKSPACE\" release"]);
}
