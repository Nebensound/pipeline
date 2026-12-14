//! The publish target `pages`: the site a unit's build handed on, deployed to
//! the repository's GitHub Pages by the tool itself, through the API of
//! GitHub, with the three requests `actions/deploy-pages` makes.
//!
//! Nothing of the site is fetched or read here. The unit's build of a site,
//! `asciidoctor` or `static`, packed it into one tar file in the form GitHub
//! Pages reads, and handed it on as an artifact of the run; the stage finds that artifact by the name the
//! build gave it, among the artifacts of the run, and hands its number to the
//! deployment, which GitHub reads itself.
//!
//! Before anything is written, for every unit to release that publishes here
//! (`prepare`):
//!
//! - a unit whose release is published already deploys nothing and asks
//!   nothing of the artifacts: a release is published only after its site is
//!   deployed;
//! - the artifact of its build is there, not expired, of this version and this
//!   commit, by its name in the listing of the run ([`super::assets`]); of
//!   several of that name the one created last counts;
//! - the run can ask for the OIDC token of the job: the runner sets
//!   [`REQUEST_URL`] and [`REQUEST_TOKEN`] for a job that asks for
//!   `id-token: write`.
//!
//! Then, between the drafts and the publishing of the releases, each site is
//! deployed (`deploy`): the tool asks the run for the OIDC token of the job,
//! creates the deployment with the number of the artifact, the commit and
//! that token, and reads its status until it is [`SUCCEEDED`] or one of the
//! [`FINAL`] errors, for [`Wait::RUN`] at most. A transient failure of a read
//! (no answer, a status of the 5xx kind, or 429, too many requests) is one more
//! attempt of that wait; any other refusal ends it. A deployment that does not end in that time, or
//! whose status cannot be read, is cancelled. Either fails the stage by name,
//! and no release is published.
//!
//! The OIDC token reaches curl on its standard input, as every token does
//! ([`super::curl`]). The one place the tool writes it is the workflow command
//! `::add-mask::`, right after it is received and before any request carries
//! it, so that the runner masks it in every later line of the log, as
//! `core.getIDToken()` has it masked for `actions/deploy-pages`: the runner
//! masks the token of the run and the secrets of the repository on its own,
//! but not a token the job is given while it runs. Outside a workflow run the
//! mask is not written at all.

use std::ffi::OsStr;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::curl::{self, Body, Service};
use super::github::{GitHub, refused};
use super::{Artifacts, Declared, Existing, Planned, Report, assets};

/// The publish target this module is, as the register names it.
pub const TARGET: &str = "pages";

/// The variable the runner names the address of the OIDC token of the job
/// in, for a job that asks for `id-token: write`.
pub const REQUEST_URL: &str = "ACTIONS_ID_TOKEN_REQUEST_URL";

/// The variable the runner hands the token in that asks for the OIDC token.
pub const REQUEST_TOKEN: &str = "ACTIONS_ID_TOKEN_REQUEST_TOKEN";

/// The variable that shortens the wait for a deployment, in seconds, for a
/// double of GitHub in a test.
pub const WAIT_VARIABLE: &str = "NEBENSOUND_PAGES_WAIT";

/// How long the request for the OIDC token may take at most, in seconds.
pub const OIDC_TIME: u64 = 30;

/// The status of a deployment that went through.
pub const SUCCEEDED: &str = "succeed";

/// The statuses of a deployment that ended in an error, each with what it
/// means, as `actions/deploy-pages` reads them.
pub const FINAL: [(&str, &str); 4] = [
    ("deployment_failed", "the deployment failed"),
    (
        "deployment_content_failed",
        "the artifact could not be deployed: it holds a hard or a symbolic link, or is larger \
         than GitHub Pages takes",
    ),
    ("deployment_cancelled", "the deployment was cancelled"),
    ("deployment_lost", "the deployment failed to report its end"),
];

/// How long the stage waits for a deployment to end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wait {
    /// How long it goes on reading the status: after this, the deployment is
    /// cancelled.
    pub within: Duration,
    /// How long it waits between two reads, at most.
    pub interval: Duration,
}

impl Wait {
    /// What a run waits: ten minutes, as `actions/deploy-pages` does at most,
    /// reading every five seconds.
    pub const RUN: Self = Self {
        within: Duration::from_mins(10),
        interval: Duration::from_secs(5),
    };
}

/// Where the job asks for its OIDC token.
#[derive(Clone, PartialEq, Eq)]
pub struct Oidc {
    /// The address, as the runner names it in [`REQUEST_URL`].
    pub url: String,
    /// The token that asks, as the runner hands it in [`REQUEST_TOKEN`].
    pub token: String,
}

impl std::fmt::Debug for Oidc {
    // The token is shown as stars, so that no `{:?}` puts it in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Oidc")
            .field("url", &self.url)
            .field("token", &"***")
            .finish()
    }
}

impl Oidc {
    /// The OIDC token of the job, which GitHub Pages takes as the proof of
    /// where a deployment comes from. It asks for no audience, as
    /// `actions/deploy-pages` does not.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the request fails, is refused, or its answer
    /// holds no token. It never repeats a token, and names the address only
    /// by its variable.
    pub fn id_token(&self, search_path: &OsStr) -> Result<String, String> {
        let headers = [
            "Accept: application/json".to_owned(),
            format!("Authorization: Bearer {}", self.token),
        ];
        let service = Service {
            name: "The OIDC provider of the run",
            search_path,
            protocols: curl::protocols(&self.url),
            headers: &headers,
            max_time: OIDC_TIME,
            secret_address: true,
        };
        let (status, answer) = curl::request(&service, "GET", &self.url, REQUEST_URL, &Body::None)?;
        if !(200..300).contains(&status) {
            return Err(refused(service.name, "GET", REQUEST_URL, status, &answer));
        }
        serde_json::from_str::<Value>(&answer)
            .ok()
            .and_then(|answer| {
                answer["value"]
                    .as_str()
                    .filter(|token| !token.is_empty())
                    .map(ToOwned::to_owned)
            })
            .ok_or_else(|| {
                format!(
                    "{} answered GET {REQUEST_URL} without a token",
                    service.name
                )
            })
    }
}

/// What the target needs of the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pages {
    /// Where the job asks for its OIDC token; [`None`] when the run names
    /// neither [`REQUEST_URL`] nor [`REQUEST_TOKEN`], or only one of them.
    pub oidc: Option<Oidc>,
    /// How long to wait for a deployment.
    pub wait: Wait,
}

impl Pages {
    /// Reads what the target needs from the variables of the run, through
    /// `optional`, which gives a variable that is set and not empty, and
    /// refuses one with a control character. `api` is the address of the API
    /// of GitHub: only a double of it, on the loopback address of the
    /// computer ([`curl::loopback`]), has the wait shortened by
    /// [`WAIT_VARIABLE`].
    ///
    /// # Errors
    ///
    /// Returns the sentence of `optional`, or one that names
    /// [`WAIT_VARIABLE`] when it is set for any other API, or names no whole
    /// number of seconds.
    pub fn read(
        optional: &dyn Fn(&str) -> Result<Option<String>, String>,
        api: &str,
    ) -> Result<Self, String> {
        let oidc = match (optional(REQUEST_URL)?, optional(REQUEST_TOKEN)?) {
            (Some(url), Some(token)) => Some(Oidc { url, token }),
            _ => None,
        };
        let wait = match optional(WAIT_VARIABLE)? {
            None => Wait::RUN,
            Some(_) if !curl::loopback(api) => {
                return Err(format!(
                    "{WAIT_VARIABLE} is set, and it may be set only for a double of GitHub on a \
                     loopback address of the computer, in a test"
                ));
            }
            Some(given) => {
                let seconds = given
                    .parse::<u64>()
                    .ok()
                    .filter(|_| given.bytes().all(|byte| byte.is_ascii_digit()))
                    .ok_or_else(|| {
                        format!(
                            "{WAIT_VARIABLE} is {given:?}, and it names the seconds the stage \
                             waits for a deployment, a whole number"
                        )
                    })?;
                Wait {
                    within: Duration::from_secs(seconds),
                    ..Wait::RUN
                }
            }
        };
        Ok(Self { oidc, wait })
    }
}

/// A site to deploy, held against the run and ready to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site<'a> {
    /// The label of its unit, for what the stage says.
    pub label: String,
    /// The number of the artifact that holds it.
    pub artifact: u64,
    /// The name of that artifact.
    pub name: String,
    /// Where the job asks for its OIDC token.
    pub oidc: &'a Oidc,
}

/// What `prepare` works with.
pub(super) struct Given<'a> {
    /// The units that publish to GitHub Pages.
    pub declared: &'a [Declared],
    /// The artifacts of the run's builds.
    pub artifacts: &'a Artifacts<'a>,
    /// The releases of the repository, read once.
    pub existing: &'a Existing<'a>,
    /// The commit pushed.
    pub head: &'a str,
    /// What the target needs of the run.
    pub pages: &'a Pages,
}

/// Holds every unit to release that publishes to GitHub Pages against what
/// its deployment needs, writing nothing: the sites to deploy, or [`None`]
/// when something stands in the way, each reason named.
///
/// # Errors
///
/// Returns a sentence when a call fails.
pub(super) fn prepare<'a>(
    releases: &[(&Planned, Option<&str>)],
    given: &Given<'a>,
    report: &mut Report<'_, '_>,
) -> Result<Option<Vec<Site<'a>>>, String> {
    let mut problems = Vec::new();
    let mut found = Vec::new();
    for (unit, _) in releases {
        let Some(declared) = given.declared.iter().find(|each| each.name == unit.name) else {
            continue;
        };
        let label = unit.name.to_string();
        // A release is published only after its site is deployed.
        if given.existing.published(&unit.tag)? {
            report.line(&format!(
                "{label}: the release {} is published already, so its site is not deployed \
                 again.",
                unit.tag
            ));
            continue;
        }
        let listing = given.artifacts.listing()?;
        match assets::named(listing, declared, &unit.version.to_string(), given.head) {
            // A build without targets hands on one artifact.
            Ok(taken) => found.extend(
                taken
                    .into_iter()
                    .map(|(_, artifact)| (label.clone(), artifact.id, artifact.name.clone())),
            ),
            Err(named) => problems.extend(
                named
                    .into_iter()
                    .map(|problem| format!("{label}: {problem}.")),
            ),
        }
    }
    if found.is_empty() && problems.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let oidc = given.pages.oidc.as_ref();
    if oidc.is_none() {
        problems.push(format!(
            "The run cannot ask for the OIDC token of the job, which GitHub Pages takes as the \
             proof of where a deployment comes from: {REQUEST_URL} and {REQUEST_TOKEN} are not \
             both set. The runner sets them for a job that asks for id-token: write, and nothing \
             is deployed without it."
        ));
    }
    let Some(oidc) = oidc.filter(|_| problems.is_empty()) else {
        for problem in problems {
            report.error(&problem);
        }
        return Ok(None);
    };
    let sites: Vec<Site<'a>> = found
        .into_iter()
        .map(|(label, artifact, name)| Site {
            label,
            artifact,
            name,
            oidc,
        })
        .collect();
    for site in &sites {
        report.line(&format!(
            "{}: the site in the artifact {} goes to GitHub Pages.",
            site.label, site.name
        ));
    }
    Ok(Some(sites))
}

/// Deploys a site to GitHub Pages and waits for the deployment to end, for
/// `wait` at most; a deployment that does not end in that time, or whose
/// status cannot be read, is cancelled.
///
/// # Errors
///
/// Returns a sentence that names the unit when the OIDC token cannot be had,
/// the deployment cannot be created, ends in an error, does not end in time,
/// or its status cannot be read.
pub(super) fn deploy(
    github: &GitHub,
    wait: Wait,
    site: &Site<'_>,
    head: &str,
    report: &mut Report<'_, '_>,
) -> Result<(), String> {
    let label = &site.label;
    let token = site
        .oidc
        .id_token(&github.search_path)
        .map_err(|message| format!("{label}: the site is not deployed: {message}"))?;
    // Masked before any request carries it.
    report.mask(&token);
    let deployment = github
        .deploy_pages(site.artifact, head, &token)
        .map_err(|message| {
            format!(
                "{label}: the site is not deployed: {message}. GitHub Pages takes a deployment \
                 only when it is turned on for the repository, with GitHub Actions as its source"
            )
        })?;
    let id = &deployment.id;
    report.line(&format!(
        "{label}: created the deployment {id} of the artifact {} on GitHub Pages, for {head}.",
        site.name
    ));
    let started = Instant::now();
    let mut shown = String::new();
    let mut failed: Option<String> = None;
    loop {
        match github.pages_status(id) {
            Ok(status) if status == SUCCEEDED => {
                report.say(&format!(
                    "{label}: deployed the site of {head} to GitHub Pages: {}",
                    deployment.page
                ));
                return Ok(());
            }
            Ok(status) => {
                if let Some((_, meaning)) = FINAL.iter().find(|(name, _)| *name == status) {
                    return Err(format!(
                        "{label}: the deployment {id} to GitHub Pages ended with {status}: \
                         {meaning}"
                    ));
                }
                if status != shown {
                    report.line(&format!("{label}: the deployment {id} is {status}."));
                    shown = status;
                }
            }
            Err(unread) if unread.transient => failed = Some(unread.message),
            Err(unread) => {
                let why = format!("its status cannot be read: {}", unread.message);
                return Err(cancelled(github, label, id, &why));
            }
        }
        let elapsed = started.elapsed();
        if elapsed >= wait.within {
            break;
        }
        thread::sleep(wait.interval.min(wait.within.saturating_sub(elapsed)));
    }
    let last = failed.map_or_else(String::new, |message| {
        format!(", and a read of its status failed: {message}")
    });
    let seconds = match wait.within.as_secs() {
        1 => "1 second".to_owned(),
        other => format!("{other} seconds"),
    };
    let why = format!("it did not end within {seconds}{last}");
    Err(cancelled(github, label, id, &why))
}

/// The sentence for a deployment that is given up `why`, once it was
/// cancelled, or once cancelling it failed as well.
fn cancelled(github: &GitHub, label: &str, id: &str, why: &str) -> String {
    match github.cancel_pages(id) {
        Ok(()) => format!(
            "{label}: the deployment {id} to GitHub Pages is cancelled: {why}. A re-run deploys \
             the site again"
        ),
        Err(message) => format!(
            "{label}: the deployment {id} to GitHub Pages is given up: {why}, and it cannot be \
             cancelled: {message}"
        ),
    }
}
