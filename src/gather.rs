//! `nebensound-repo gather`: the one result of a run, as the closing job
//! `Check` gives it.
//!
//! A matrix gives one result per job, and those names change with the
//! repository; a ruleset can only require a name that stays. So `Check` turns
//! the results of the jobs it waits for into one: the preparing job, the jobs
//! of the checks and the jobs of the builds. It reads nothing of the
//! repository: what it is handed is what GitHub says of those jobs, and the
//! list Declare handed the build matrix.
//!
//! The preparing job `Declare` decides which jobs start. When it does not
//! pass, whether for an error of phase 0 or for one in the versions of a pull
//! request, nothing starts, and `Check` fails and names it as the place to
//! look.
//!
//! `Check` does not repeat which check or build failed: the job that failed
//! stands red in the list of the run, and the job `Check files` writes its
//! table of check by unit into the summary of the run. It says where to look.

use clap::ValueEnum;

use crate::workflow::Log;

/// How a job the closing job waits for ended, as GitHub names it in
/// `needs.<job>.result`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Outcome {
    /// Every step passed.
    Success,
    /// A step failed.
    Failure,
    /// The run was cancelled.
    Cancelled,
    /// The job never started: its condition said no.
    Skipped,
}

impl Outcome {
    /// The name GitHub gives it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
            Self::Cancelled => "cancelled",
            Self::Skipped => "skipped",
        }
    }
}

/// How the jobs `Check` waits for ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run<'a> {
    /// How the preparing job ended.
    pub declare: Outcome,
    /// How the jobs of the checks ended.
    pub checks: Outcome,
    /// How the jobs of the builds ended.
    pub builds: Outcome,
    /// The entries Declare handed the build matrix, as JSON.
    pub planned: &'a str,
    /// Whether the run resolves no version: outside a pull request, on a ref
    /// other than `main` ([`crate::workflow::off_main`]).
    pub off_main: bool,
}

/// The result of the run: whether it passes.
///
/// It passes only when Declare and the jobs of the checks passed, and the
/// jobs of the builds passed or nothing builds in this run, as in a run off
/// `main`. When Declare passes, it hands on the entry of the reading
/// checks in every run, so the jobs of the checks are never left out by
/// design: skipped, as cancelled, is no pass. The builds start only when every
/// job of the checks passed, so a build that never started because a check
/// failed is no success either. A ruleset counts a skipped required check as
/// passed, so this job runs whatever happened before it and fails unless
/// everything it waits for passed. Only when the whole run is cancelled does
/// it not run: GitHub then ends the job as cancelled.
pub fn gather(run: &Run<'_>, log: &mut Log<'_>) -> bool {
    if run.declare != Outcome::Success {
        log.error(&format!(
            "The preparing job Declare did not pass ({}), so nothing was checked or built. Its \
             log says why.",
            run.declare.as_str()
        ));
        return false;
    }
    match run.checks {
        Outcome::Success => log.line("Every job of the checks passed."),
        Outcome::Skipped => {
            log.error(
                "The jobs of the checks did not run, though Declare passed and always hands on \
                 the job Check files, so nothing was checked or built.",
            );
            return false;
        }
        other => {
            log.error(&format!(
                "At least one job of the checks did not pass ({}), so nothing was built. The job \
                 that did not pass stands in the list of this run with its log, and the job \
                 Check files writes a table of every reading check by unit into the summary of \
                 the run.",
                other.as_str()
            ));
            return false;
        }
    }
    let nothing = serde_json::from_str::<Vec<serde_json::Value>>(run.planned)
        .is_ok_and(|planned| planned.is_empty());
    if nothing {
        log.line(if run.off_main {
            "Nothing builds in this run: a run outside a pull request off main resolves no \
             version."
        } else {
            "Nothing builds in this run: no unit that builds has a version of this run."
        });
        return true;
    }
    match run.builds {
        Outcome::Success => {
            log.line("Every build the plan started passed.");
            true
        }
        Outcome::Skipped => {
            log.error("The plan names builds, and none of them ran.");
            false
        }
        other => {
            log.error(&format!(
                "At least one build did not pass ({}). The job that did not pass stands in the \
                 list of this run with its log.",
                other.as_str()
            ));
            false
        }
    }
}
