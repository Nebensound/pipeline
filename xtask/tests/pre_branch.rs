//! A push to a pre-branch is checked, and resolves, builds and publishes
//! nothing.
//!
//! `nebensound.yml` sets `NEBENSOUND_PRE_BRANCH` for the whole run, and the
//! calls of the tool that would read the versions of the branch as those of
//! `main` read it: `declare`, `job` and `gather`, whose tests show what they do
//! with it.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::fs;
use std::path::Path;

use yaml_rust2::{Yaml, YamlLoader};

/// `nebensound.yml`, parsed.
fn workflow() -> Yaml {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/workflows/nebensound.yml");
    YamlLoader::load_from_str(&fs::read_to_string(path).unwrap()).unwrap()[0].clone()
}

#[test]
fn the_workflow_names_the_pre_branches_for_the_whole_run() {
    let value = workflow()["env"]["NEBENSOUND_PRE_BRANCH"]
        .as_str()
        .unwrap()
        .to_owned();
    for part in [
        "github.event_name == 'push'",
        "github.ref == 'refs/heads/pre'",
        "startsWith(github.ref, 'refs/heads/pre-')",
    ] {
        assert!(value.contains(part), "{value}");
    }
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
    assert_eq!(workflow()["jobs"]["check"]["if"].as_str(), Some("always()"));
    assert_eq!(needs("publish"), ["declare", "check"]);
}
