//! `nebensound-repo gather`: the one result of a run.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use nebensound_repo::gather::{self, Outcome, Run};
use nebensound_repo::output::Output;
use nebensound_repo::workflow::Log;

const ONE: &str = r#"[{"entry":"build","build":"cargo-package","unit":"tools/a"}]"#;

/// Whether the closing job passes, and what it printed in a run.
fn said(run: &Run<'_>) -> (bool, String) {
    let mut out = Vec::new();
    let mut log = Log::new(&mut out, true);
    let passed = gather::gather(run, &mut log);
    drop(log);
    (passed, support::printed(&String::from_utf8(out).unwrap()))
}

/// A run after a push to `main` or on a pull request.
fn run(declare: Outcome, checks: Outcome, builds: Outcome, planned: &str) -> (bool, String) {
    said(&Run {
        declare,
        checks,
        builds,
        planned,
        off_main: false,
    })
}

const CHECKS_PASSED: &str = "Every job of the checks passed.\n";

#[test]
fn every_result_has_the_name_github_gives_it() {
    for (outcome, name) in [
        (Outcome::Success, "success"),
        (Outcome::Failure, "failure"),
        (Outcome::Cancelled, "cancelled"),
        (Outcome::Skipped, "skipped"),
    ] {
        assert_eq!(outcome.as_str(), name);
    }
}

#[test]
fn a_run_passes_only_when_every_job_of_the_checks_passed() {
    let (passed, text) = run(Outcome::Success, Outcome::Success, Outcome::Skipped, "[]");
    assert!(passed, "{text}");
    assert_eq!(
        text,
        format!(
            "{CHECKS_PASSED}Nothing builds in this run: no unit that builds has a version of this \
             run.\n"
        )
    );

    // Declare always hands on the job Check files, so jobs of the checks that
    // did not run are no pass: a ruleset would count a skipped required
    // check as passed.
    let (passed, text) = run(Outcome::Success, Outcome::Skipped, Outcome::Skipped, "[]");
    assert!(!passed, "{text}");
    assert_eq!(
        text,
        "::error::The jobs of the checks did not run, though Declare passed and always hands on \
         the job Check files, so nothing was checked or built.\n"
    );

    // Which check failed is not repeated: the closing job says where to look.
    // Nothing builds after it, whatever the builds would have been.
    for outcome in [Outcome::Failure, Outcome::Cancelled] {
        for planned in ["[]", ONE] {
            let (passed, text) = run(Outcome::Success, outcome, Outcome::Skipped, planned);
            assert!(!passed, "{text}");
            assert_eq!(
                text,
                format!(
                    "::error::At least one job of the checks did not pass ({}), so nothing was \
                     built. The job that did not pass stands in the list of this run with its \
                     log, and the job Check files writes a table of every reading check by unit \
                     into the summary of the run.\n",
                    outcome.as_str()
                )
            );
        }
    }

    for declare in [Outcome::Failure, Outcome::Cancelled, Outcome::Skipped] {
        for checks in [Outcome::Success, Outcome::Skipped, Outcome::Cancelled] {
            let (passed, text) = run(declare, checks, Outcome::Skipped, "[]");
            assert!(!passed, "{text}");
            assert_eq!(
                text,
                format!(
                    "::error::The preparing job Declare did not pass ({}), so nothing was \
                     checked or built. Its log says why.\n",
                    declare.as_str()
                )
            );
        }
    }
}

#[test]
fn a_run_off_main_passes_and_says_why_nothing_built() {
    let (passed, text) = said(&Run {
        declare: Outcome::Success,
        checks: Outcome::Success,
        builds: Outcome::Skipped,
        planned: "[]",
        off_main: true,
    });
    assert!(passed, "{text}");
    assert_eq!(
        text,
        format!(
            "{CHECKS_PASSED}Nothing builds in this run: a run outside a pull request off main \
             resolves no version.\n"
        )
    );
}

#[test]
fn a_run_with_builds_passes_when_every_build_passed() {
    let (passed, text) = run(Outcome::Success, Outcome::Success, Outcome::Success, ONE);
    assert!(passed, "{text}");
    assert_eq!(
        text,
        format!("{CHECKS_PASSED}Every build the plan started passed.\n")
    );
}

#[test]
fn builds_that_did_not_run_or_failed_fail_the_run() {
    for (result, finding) in [
        (
            Outcome::Skipped,
            "::error::The plan names builds, and none of them ran.\n",
        ),
        (
            Outcome::Failure,
            "::error::At least one build did not pass (failure). The job that did not pass \
             stands in the list of this run with its log.\n",
        ),
        (
            Outcome::Cancelled,
            "::error::At least one build did not pass (cancelled). The job that did not pass \
             stands in the list of this run with its log.\n",
        ),
    ] {
        let (passed, text) = run(Outcome::Success, Outcome::Success, result, ONE);
        assert!(!passed, "{result:?}: {text}");
        assert_eq!(text, format!("{CHECKS_PASSED}{finding}"), "{result:?}");
    }
    // What is not a list of entries names builds as well.
    let (passed, text) = run(Outcome::Success, Outcome::Success, Outcome::Skipped, "");
    assert!(!passed, "{text}");
}

fn call(args: &[&str], variables: &[(&str, &str)]) -> (String, u8) {
    support::call_with(args, variables, Output::Workflow)
}

/// The call of the closing job with these results.
fn gather_call<'a>(declare: &'a str, checks: &'a str, builds: &'a str) -> [&'a str; 10] {
    [
        "nebensound-repo",
        "gather",
        "--declare",
        declare,
        "--checks",
        checks,
        "--builds",
        builds,
        "--planned",
        "[]",
    ]
}

#[test]
fn the_closing_job_calls_the_tool_with_the_results_it_is_handed() {
    let (text, code) = call(&gather_call("success", "failure", "skipped"), &[]);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.starts_with("::error::At least one job of the checks did not pass (failure), "),
        "{text}"
    );

    let (text, code) = call(&gather_call("success", "success", "skipped"), &[]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("no unit that builds"), "{text}");
    let (text, code) = call(
        &gather_call("success", "success", "skipped"),
        &[
            ("NEBENSOUND_EVENT", "workflow_dispatch"),
            ("NEBENSOUND_REF", "refs/heads/feature"),
        ],
    );
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("off main resolves no version"), "{text}");

    // A result GitHub does not give is a misuse.
    let (text, code) = call(&gather_call("", "success", "skipped"), &[]);
    assert_eq!(code, 2, "{text}");
}

#[test]
fn a_call_reads_the_variables_of_the_process() {
    // Whether this process runs after a push to a pre-branch decides only
    // which sentence says that nothing builds.
    let (text, code) = support::call(&gather_call("success", "success", "skipped"));
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("Nothing builds in this run: "), "{text}");
}
