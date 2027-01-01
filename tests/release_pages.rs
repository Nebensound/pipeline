//! The publish target `pages` of the release stage on `main`.
//!
//! Nothing here reaches the network, and nothing is deployed: the GitHub API
//! and the OIDC provider of the run are one double, a small HTTP server on the
//! loopback address in a thread of the test. The stage talks to it through
//! the real curl, over plain HTTP, which a run allows only to the loopback
//! address. The site is handed on as an artifact of the run, which the double
//! lists as the API of GitHub does; the stage hands its number to the
//! deployment and fetches nothing of it. Unix only: the gate runs on Linux.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsString;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use nebensound_repo::console::Console;
use nebensound_repo::names::ComponentName;
use nebensound_repo::path::RelativePath;
use nebensound_repo::release::pages::{self, Oidc, Wait};
use nebensound_repo::release::{self, Declared, GitHub, Pages, Settings};
use nebensound_repo::repository::Records;
use nebensound_repo::{TagVersion, UnitName, UnitVersion};
use serde_json::{Value, json};
use support::artifacts::{LISTING, RUN, Run};

/// The token of the run that asks for the OIDC token.
const REQUEST_TOKEN: &str = "request-token-that-must-stay-secret";

/// The OIDC token the double hands out.
const OIDC: &str = "oidc-token-that-must-stay-secret";

/// The token of the run for the API.
const TOKEN: &str = "github-token-that-must-stay-secret";

/// The repository the double serves.
const REPOSITORY: &str = "acme/site";

/// The commit pushed.
const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

/// The name of the artifact of the unit `site` at 1.0.0.
const ARTIFACT: &str = "site-site@1.0.0@0123456789abcdef0123456789abcdef01234567";

/// The path of the deployment the double creates, below the repository.
const DEPLOYMENT: &str = "pages/deployments/7";

/// One call the double received.
#[derive(Debug, Clone)]
struct Request {
    method: String,
    path: String,
    authorization: Option<String>,
    body: Vec<u8>,
}

/// An answer: a status and a body, or no answer at all, the connection
/// closed.
type Canned = Option<(u16, String)>;

/// What the double holds and has seen.
#[derive(Debug, Default)]
struct State {
    run: Run,
    address: String,
    releases: Vec<Value>,
    requests: Vec<Request>,
    /// Answers given instead of the double's own, by method and path, one
    /// after the other; the last is given again.
    canned: BTreeMap<(String, String), VecDeque<Canned>>,
}

/// The API of GitHub and the OIDC provider of the run, as far as the stage
/// calls them.
struct Double {
    address: String,
    state: Arc<Mutex<State>>,
}

impl Double {
    /// A double whose deployment succeeds at the first read.
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = format!("http://{}", listener.local_addr().expect("its address"));
        let state = Arc::new(Mutex::new(State {
            address: address.clone(),
            ..State::default()
        }));
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            for stream in listener.incoming() {
                serve(stream.expect("a connection"), &shared);
            }
        });
        let double = Self { address, state };
        double.statuses(&["succeed"]);
        double
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers a call with these answers, one after the other, the last
    /// again and again. `path` is below the repository, or `/oidc`.
    fn answer(&self, method: &str, path: &str, answers: &[Canned]) {
        self.state().canned.insert(
            (method.to_owned(), path.to_owned()),
            answers.iter().cloned().collect(),
        );
    }

    /// The statuses the reads of the deployment answer, one after the other.
    fn statuses(&self, statuses: &[&str]) {
        let answers: Vec<Canned> = statuses
            .iter()
            .map(|status| Some((200, json!({ "status": status }).to_string())))
            .collect();
        self.answer("GET", DEPLOYMENT, &answers);
    }

    /// Hands on an artifact of this name, as a build does, and returns its
    /// number.
    fn hand_on(&self, name: &str) -> u64 {
        self.state()
            .run
            .hand_on(name, &[("artifact.tar", b"the pages")])
    }

    fn requests(&self) -> Vec<Request> {
        self.state().requests.clone()
    }

    fn calls(&self) -> Vec<String> {
        self.requests()
            .iter()
            .map(|request| format!("{} {}", request.method, request.path))
            .collect()
    }

    /// The one request of this method and path.
    fn request(&self, method: &str, path: &str) -> Request {
        let found: Vec<Request> = self
            .requests()
            .into_iter()
            .filter(|request| request.method == method && request.path == path)
            .collect();
        assert_eq!(found.len(), 1, "{:?}", self.calls());
        found[0].clone()
    }

    /// The settings of a run that may ask for its OIDC token, waiting
    /// `wait` for a deployment.
    fn settings(&self, wait: Wait) -> Settings {
        let path = std::env::var_os("PATH").unwrap_or_default();
        Settings {
            signing_key: None,
            github: GitHub {
                api: format!("{}/github", self.address),
                repository: REPOSITORY.to_owned(),
                token: TOKEN.to_owned(),
                search_path: path.clone(),
                protocols: "=http".to_owned(),
            },
            summary: None,
            run: RUN,
            scratch: std::env::temp_dir(),
            crates_io: release::Registry {
                api: "http://127.0.0.1:9/crates.io".to_owned(),
                index: "http://127.0.0.1:9/index".to_owned(),
                token: None,
                search_path: path,
                wait: release::crates_io::Wait::RUN,
                scratch: std::env::temp_dir(),
                uploads_within: release::crates_io::UPLOADS_WITHIN,
                clock: release::crates_io::Clock::default(),
            },
            pages: Pages {
                oidc: Some(Oidc {
                    url: format!("{}/oidc", self.address),
                    token: REQUEST_TOKEN.to_owned(),
                }),
                wait,
            },
            ghcr: release::Ghcr {
                registry: "http://127.0.0.1:9".to_owned(),
                user: "acme".to_owned(),
                token: TOKEN.to_owned(),
                search_path: OsString::new(),
                scratch: std::env::temp_dir(),
                times: release::ghcr::Times::RUN,
            },
        }
    }
}

/// No wait at all: the first read that does not end the deployment is the
/// last.
const NOW: Wait = Wait {
    within: Duration::ZERO,
    interval: Duration::ZERO,
};

/// A wait long enough for every test, read without a pause.
const LONG: Wait = Wait {
    within: Duration::from_secs(60),
    interval: Duration::from_millis(1),
};

/// Answers one connection.
fn serve(mut stream: TcpStream, state: &Mutex<State>) {
    let mut reader = BufReader::new(stream.try_clone().expect("the stream twice"));
    let mut line = String::new();
    reader.read_line(&mut line).expect("a request line");
    let mut words = line.split_whitespace();
    let method = words.next().unwrap_or_default().to_owned();
    let path = words.next().unwrap_or_default().to_owned();
    let mut length = 0;
    let mut authorization = None;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).expect("a header");
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(": ").unwrap_or((header, ""));
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.parse().expect("a length"),
            "authorization" => authorization = Some(value.to_owned()),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).expect("the body");
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    state.requests.push(Request {
        method: method.clone(),
        path: path.clone(),
        authorization: authorization.clone(),
        body: body.clone(),
    });
    let below = path
        .strip_prefix(&format!("/github/repos/{REPOSITORY}/"))
        .unwrap_or(&path)
        .to_owned();
    let canned = state
        .canned
        .get_mut(&(method.clone(), below.clone()))
        .map(|answers| {
            if answers.len() > 1 {
                answers.pop_front().flatten()
            } else {
                answers.front().cloned().flatten()
            }
            .ok_or(())
        });
    let answer = match canned {
        // No answer at all: the connection is closed.
        Some(Err(())) => return,
        Some(Ok((status, answer))) => support::artifacts::Answer {
            status,
            body: answer.into_bytes(),
            location: None,
            announced: true,
        },
        None => state
            .run
            .answer(&state.address, &method, &below)
            .unwrap_or_else(|| {
                let (status, answer) =
                    route(&mut state, &method, &below, &body, authorization.as_deref());
                support::artifacts::Answer {
                    status,
                    body: answer.into_bytes(),
                    location: None,
                    announced: true,
                }
            }),
    };
    drop(state);
    stream.write_all(&answer.http()).expect("the answer");
}

/// The double's own answer.
fn route(
    state: &mut State,
    method: &str,
    path: &str,
    body: &[u8],
    authorization: Option<&str>,
) -> (u16, String) {
    let request: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    match (method, path) {
        ("GET", "/oidc") => {
            assert_eq!(
                authorization,
                Some(format!("Bearer {REQUEST_TOKEN}").as_str())
            );
            (200, json!({ "count": 1, "value": OIDC }).to_string())
        }
        ("GET", "releases?per_page=100&page=1") => {
            (200, Value::Array(state.releases.clone()).to_string())
        }
        ("POST", "git/refs") => (201, "{}".to_owned()),
        ("POST", "releases") => {
            let id = state.releases.len() + 1;
            let mut release = request;
            release["id"] = json!(id);
            release["upload_url"] = json!("http://127.0.0.1:9/uploads{?name}");
            release["html_url"] = json!(format!("https://github.example/{id}"));
            release["immutable"] = json!(true);
            state.releases.push(release.clone());
            (201, release.to_string())
        }
        ("POST", "pages/deployments") => (
            200,
            json!({
                "id": 7,
                "status_url": "https://api.github.example/pages/deployments/7",
                "page_url": "https://acme.github.example/site/",
            })
            .to_string(),
        ),
        ("POST", "pages/deployments/7/cancel") => (204, String::new()),
        (_, release) => {
            let id: usize = release.strip_prefix("releases/").unwrap().parse().unwrap();
            let found = &mut state.releases[id - 1];
            if let Some(fields) = request.as_object() {
                for (key, value) in fields {
                    found[key] = value.clone();
                }
            }
            (200, found.to_string())
        }
    }
}

/// The component `site` with the version 1.0.0 of this run.
fn unit() -> UnitVersion {
    UnitVersion {
        name: component(),
        path: RelativePath::new("site").unwrap(),
        prefix: "site-v".to_owned(),
        current: TagVersion::parse("1.0.0"),
        version: TagVersion::parse("1.0.0"),
        recorded: false,
    }
}

fn component() -> UnitName {
    UnitName::Component(ComponentName::new("site").unwrap())
}

/// The component publishing to pages from its build asciidoctor.
fn declared() -> Declared {
    Declared {
        name: component(),
        path: RelativePath::new("site").unwrap(),
        build: "asciidoctor".to_owned(),
        produces: "site".to_owned(),
        targets: Vec::new(),
        package: None,
        signed: false,
        limit: None,
    }
}

fn records() -> Records {
    Records {
        head: HEAD.to_owned(),
        tags: Vec::new(),
        holding_head: BTreeSet::default(),
        held_by_head: BTreeSet::default(),
    }
}

/// The stage on the unit `site`, which publishes to pages: its log and its
/// exit code.
fn stage(settings: &Settings) -> (String, u8) {
    let mut out = Vec::new();
    let mut console = Console::new(&mut out, true);
    let code = release::run(
        &[unit()],
        &release::Declarations {
            sites: &[declared()],
            ..release::Declarations::default()
        },
        &records(),
        settings,
        &mut console,
    );
    let code = console.end(code);
    (String::from_utf8(out).unwrap(), code)
}

/// The errors of a log.
fn errors(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|line| line.strip_prefix("::error::"))
        .collect()
}

/// Whether the stage wrote anything to GitHub.
fn wrote(calls: &[String]) -> bool {
    calls.iter().any(|call| !call.starts_with("GET "))
}

/// The calls of the deployment the stage made, in order.
fn deploying(calls: &[String]) -> Vec<String> {
    calls
        .iter()
        .filter(|call| call.contains("/oidc") || call.contains("/pages/"))
        .cloned()
        .collect()
}

#[test]
fn the_site_is_deployed_between_the_draft_and_the_published_release() {
    let double = Double::new();
    double.hand_on(ARTIFACT);
    double.statuses(&[
        "deployment_in_progress",
        "deployment_in_progress",
        "syncing_files",
        "succeed",
    ]);
    let summary = tempfile::NamedTempFile::new().unwrap();
    let mut settings = double.settings(LONG);
    settings.summary = Some(summary.path().to_path_buf());

    let (text, code) = stage(&settings);

    assert_eq!(code, 0, "{text}");
    let deployments = format!("/github/repos/{REPOSITORY}/pages/deployments");
    assert_eq!(
        double.calls(),
        [
            format!("GET /github/repos/{REPOSITORY}/releases?per_page=100&page=1"),
            format!("GET /github/repos/{REPOSITORY}/{LISTING}"),
            format!("GET /github/repos/{REPOSITORY}/releases?per_page=100&page=1"),
            format!("POST /github/repos/{REPOSITORY}/git/refs"),
            format!("POST /github/repos/{REPOSITORY}/releases"),
            "GET /oidc".to_owned(),
            format!("POST {deployments}"),
            format!("GET {deployments}/7"),
            format!("GET {deployments}/7"),
            format!("GET {deployments}/7"),
            format!("GET {deployments}/7"),
            format!("PATCH /github/repos/{REPOSITORY}/releases/1"),
            format!("GET /github/repos/{REPOSITORY}/releases/1"),
        ]
    );
    // The deployment as actions/deploy-pages creates it: the number of the
    // artifact, the commit and the OIDC token, with the token of the run, and
    // no environment.
    let created = double.request("POST", &deployments);
    assert_eq!(created.authorization, Some(format!("Bearer {TOKEN}")));
    let body: Value = serde_json::from_slice(&created.body).unwrap();
    assert_eq!(
        body,
        json!({ "artifact_id": 501, "pages_build_version": HEAD, "oidc_token": OIDC })
    );
    // A status is said once, however often it is read.
    assert_eq!(
        text.matches("component site: the deployment 7 is deployment_in_progress.")
            .count(),
        1,
        "{text}"
    );
    assert!(
        text.contains("component site: the deployment 7 is syncing_files."),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "component site: the site in the artifact {ARTIFACT} goes to GitHub Pages."
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "component site: created the deployment 7 of the artifact {ARTIFACT} on GitHub \
             Pages, for {HEAD}."
        )),
        "{text}"
    );
    let deployed = format!(
        "component site: deployed the site of {HEAD} to GitHub Pages: \
         https://acme.github.example/site/"
    );
    assert!(text.contains(&deployed), "{text}");
    assert!(
        std::fs::read_to_string(summary.path())
            .unwrap()
            .contains(&format!("- {deployed}")),
    );
    // No token is ever printed. The OIDC token stands in one line alone: the
    // mask the runner reads, outside a stopped stretch, written before the
    // deployment that carries it is created.
    for secret in [REQUEST_TOKEN, TOKEN] {
        assert!(!text.contains(secret), "{text}");
    }
    let lines: Vec<&str> = text.lines().collect();
    let holding: Vec<usize> = (0..lines.len())
        .filter(|at| lines[*at].contains(OIDC))
        .collect();
    assert_eq!(holding.len(), 1, "{text}");
    let mask = holding[0];
    assert_eq!(lines[mask], format!("::add-mask::{OIDC}"));
    assert!(lines[mask - 1].starts_with("::") && !lines[mask - 1].contains(' '));
    let created = lines
        .iter()
        .position(|line| line.contains("created the deployment"))
        .unwrap();
    assert!(mask < created, "{text}");
}

#[test]
fn a_release_published_already_deploys_nothing_again() {
    let double = Double::new();
    double.state().releases = vec![json!({
        "id": 1,
        "tag_name": "site-v1.0.0",
        "draft": false,
        "upload_url": "http://127.0.0.1:9/uploads{?name}",
    })];

    let (text, code) = stage(&double.settings(NOW));

    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains(
            "component site: the release site-v1.0.0 is published already, so its site is not \
             deployed again."
        ),
        "{text}"
    );
    // Nothing asks for the artifacts, the OIDC token or a deployment.
    assert!(
        deploying(&double.calls()).is_empty(),
        "{:?}",
        double.calls()
    );
    assert!(
        !double.calls().iter().any(|call| call.contains("artifacts")),
        "{:?}",
        double.calls()
    );
}

#[test]
fn a_deployment_that_ends_in_an_error_fails_by_name_and_nothing_is_published() {
    for (status, meaning) in pages::FINAL {
        let double = Double::new();
        double.hand_on(ARTIFACT);
        double.statuses(&["deployment_in_progress", status]);

        let (text, code) = stage(&double.settings(LONG));

        assert_eq!(code, 1, "{text}");
        assert_eq!(
            errors(&text),
            [format!(
                "component site: the deployment 7 to GitHub Pages ended with {status}: {meaning}"
            )]
        );
        let calls = double.calls();
        // Not cancelled, since it ended, and no release published.
        assert!(
            !calls.iter().any(|call| call.ends_with("/cancel")),
            "{calls:?}"
        );
        assert!(
            !calls.iter().any(|call| call.starts_with("PATCH ")),
            "{calls:?}"
        );
    }
}

#[test]
fn a_deployment_that_does_not_end_in_time_is_cancelled() {
    let double = Double::new();
    double.hand_on(ARTIFACT);
    double.statuses(&["deployment_in_progress"]);
    let within = Wait {
        within: Duration::from_secs(1),
        interval: Duration::from_millis(50),
    };

    let (text, code) = stage(&double.settings(within));

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [
            "component site: the deployment 7 to GitHub Pages is cancelled: it did not end \
             within 1 second. A re-run deploys the site again"
        ]
    );
    // How often the status is read within the second depends on how fast
    // the machine is; that it was read at least once, and only read, does
    // not.
    let calls = deploying(&double.calls());
    let deployments = format!("/github/repos/{REPOSITORY}/pages/deployments");
    let (cancel, before) = calls.split_last().unwrap();
    assert_eq!(
        cancel,
        &format!("POST /github/repos/{REPOSITORY}/{DEPLOYMENT}/cancel"),
        "{calls:?}"
    );
    assert_eq!(
        before[..2],
        ["GET /oidc".to_owned(), format!("POST {deployments}")]
    );
    assert!(
        before.len() > 2
            && before[2..]
                .iter()
                .all(|call| *call == format!("GET {deployments}/7")),
        "{calls:?}"
    );
    assert!(
        !double.calls().iter().any(|call| call.starts_with("PATCH ")),
        "{:?}",
        double.calls()
    );
}

#[test]
fn a_transient_failure_of_a_read_is_one_more_attempt_and_named_at_the_end() {
    // A status of the 5xx kind, too many requests, and no answer at all are
    // transient: the wait goes on.
    let double = Double::new();
    double.hand_on(ARTIFACT);
    double.answer(
        "GET",
        DEPLOYMENT,
        &[
            Some((502, json!({ "message": "Bad Gateway" }).to_string())),
            Some((429, json!({ "message": "Too Many Requests" }).to_string())),
            None,
            Some((200, json!({ "status": "succeed" }).to_string())),
        ],
    );
    let (text, code) = stage(&double.settings(LONG));
    assert_eq!(code, 0, "{text}");

    // When the time runs out, the last failure is named, and the deployment
    // is cancelled.
    let double = Double::new();
    double.hand_on(ARTIFACT);
    double.answer(
        "GET",
        DEPLOYMENT,
        &[Some((503, json!({ "message": "Unavailable" }).to_string()))],
    );
    let (text, code) = stage(&double.settings(NOW));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [format!(
            "component site: the deployment 7 to GitHub Pages is cancelled: it did not end \
             within 0 seconds, and a read of its status failed: GitHub refused GET {DEPLOYMENT} \
             with 503: Unavailable. A re-run deploys the site again"
        )]
    );
}

#[test]
fn a_status_that_cannot_be_read_cancels_the_deployment() {
    for (answer, why) in [
        (
            (404, json!({ "message": "Not Found" }).to_string()),
            format!("GitHub refused GET {DEPLOYMENT} with 404: Not Found"),
        ),
        (
            (200, json!({ "state": "succeed" }).to_string()),
            format!("GitHub answered GET {DEPLOYMENT} without `status`"),
        ),
        (
            (200, "no JSON".to_owned()),
            format!("GitHub answered GET {DEPLOYMENT} without `status`"),
        ),
    ] {
        let double = Double::new();
        double.hand_on(ARTIFACT);
        double.answer("GET", DEPLOYMENT, &[Some(answer)]);

        let (text, code) = stage(&double.settings(LONG));

        assert_eq!(code, 1, "{text}");
        assert_eq!(
            errors(&text),
            [format!(
                "component site: the deployment 7 to GitHub Pages is cancelled: its status \
                 cannot be read: {why}. A re-run deploys the site again"
            )]
        );
        double.request(
            "POST",
            &format!("/github/repos/{REPOSITORY}/{DEPLOYMENT}/cancel"),
        );
    }
}

#[test]
fn a_deployment_that_cannot_be_cancelled_is_named_as_given_up() {
    let double = Double::new();
    double.hand_on(ARTIFACT);
    double.statuses(&["deployment_queued"]);
    double.answer(
        "POST",
        &format!("{DEPLOYMENT}/cancel"),
        &[Some((404, json!({ "message": "Not Found" }).to_string()))],
    );

    let (text, code) = stage(&double.settings(NOW));

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [format!(
            "component site: the deployment 7 to GitHub Pages is given up: it did not end within \
             0 seconds, and it cannot be cancelled: GitHub refused POST {DEPLOYMENT}/cancel with \
             404: Not Found"
        )]
    );
}

#[test]
fn a_deployment_github_does_not_create_fails_by_name() {
    let turn_on = "GitHub Pages takes a deployment only when it is turned on for the \
                   repository, with GitHub Actions as its source";
    for (answer, why) in [
        (
            (404, json!({ "message": "Not Found" }).to_string()),
            "GitHub refused POST pages/deployments with 404: Not Found".to_owned(),
        ),
        (
            (200, json!({ "page_url": "https://x.example/" }).to_string()),
            "GitHub answered POST pages/deployments without the number of a deployment".to_owned(),
        ),
        (
            (
                200,
                json!({ "id": "", "page_url": "https://x.example/" }).to_string(),
            ),
            "GitHub answered POST pages/deployments without the number of a deployment".to_owned(),
        ),
        (
            (200, json!({ "id": 7 }).to_string()),
            "GitHub answered POST pages/deployments without `page_url`".to_owned(),
        ),
    ] {
        let double = Double::new();
        double.hand_on(ARTIFACT);
        double.answer("POST", "pages/deployments", &[Some(answer)]);

        let (text, code) = stage(&double.settings(NOW));

        assert_eq!(code, 1, "{text}");
        assert_eq!(
            errors(&text),
            [format!(
                "component site: the site is not deployed: {why}. {turn_on}"
            )]
        );
        assert!(
            !double.calls().iter().any(|call| call.starts_with("PATCH ")),
            "{:?}",
            double.calls()
        );
    }
}

#[test]
fn a_deployment_named_by_a_text_is_read_by_that_text() {
    let double = Double::new();
    double.hand_on(ARTIFACT);
    double.answer(
        "POST",
        "pages/deployments",
        &[Some((
            200,
            json!({ "id": HEAD, "page_url": "https://acme.github.example/site/" }).to_string(),
        ))],
    );
    double.answer(
        "GET",
        &format!("pages/deployments/{HEAD}"),
        &[Some((200, json!({ "status": "succeed" }).to_string()))],
    );

    let (text, code) = stage(&double.settings(NOW));

    assert_eq!(code, 0, "{text}");
    double.request(
        "GET",
        &format!("/github/repos/{REPOSITORY}/pages/deployments/{HEAD}"),
    );
}

#[test]
fn an_oidc_token_that_cannot_be_had_deploys_nothing() {
    for (answer, why) in [
        (
            Some((403, json!({ "message": "Forbidden" }).to_string())),
            "The OIDC provider of the run refused GET ACTIONS_ID_TOKEN_REQUEST_URL with 403: \
             Forbidden",
        ),
        (
            Some((200, json!({ "value": "" }).to_string())),
            "The OIDC provider of the run answered GET ACTIONS_ID_TOKEN_REQUEST_URL without a \
             token",
        ),
        (
            Some((200, "no JSON".to_owned())),
            "The OIDC provider of the run answered GET ACTIONS_ID_TOKEN_REQUEST_URL without a \
             token",
        ),
    ] {
        let double = Double::new();
        double.hand_on(ARTIFACT);
        double.answer("GET", "/oidc", &[answer]);

        let (text, code) = stage(&double.settings(NOW));

        assert_eq!(code, 1, "{text}");
        assert_eq!(
            errors(&text),
            [format!("component site: the site is not deployed: {why}")]
        );
        assert!(
            !double.calls().iter().any(|call| call.contains("/pages/")),
            "{:?}",
            double.calls()
        );
    }

    // curl's own message is left out: the address is the runner's.
    let double = Double::new();
    double.hand_on(ARTIFACT);
    double.answer("GET", "/oidc", &[None]);
    let (text, code) = stage(&double.settings(NOW));
    assert_eq!(code, 1, "{text}");
    let error = errors(&text)[0];
    assert!(
        error.starts_with(
            "component site: the site is not deployed: curl failed on GET \
             ACTIONS_ID_TOKEN_REQUEST_URL ("
        ),
        "{error}"
    );
    assert!(
        error.ends_with(
            "its own message is left out, since it can name the address, which is secret"
        ),
        "{error}"
    );
    assert!(!error.contains(&double.address), "{error}");
}

#[test]
fn a_run_that_cannot_ask_for_the_oidc_token_writes_nothing() {
    let double = Double::new();
    double.hand_on(ARTIFACT);
    let mut settings = double.settings(NOW);
    settings.pages.oidc = None;

    let (text, code) = stage(&settings);

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [
            "The run cannot ask for the OIDC token of the job, which GitHub Pages takes as the \
             proof of where a deployment comes from: ACTIONS_ID_TOKEN_REQUEST_URL and \
             ACTIONS_ID_TOKEN_REQUEST_TOKEN are not both set. The runner sets them for a job \
             that asks for id-token: write, and nothing is deployed without it."
        ]
    );
    assert!(
        text.contains(
            "Nothing is released in this run: what goes to GitHub Pages is not ready to go."
        ),
        "{text}"
    );
    assert!(!wrote(&double.calls()), "{:?}", double.calls());
}

#[test]
fn the_site_is_the_artifact_of_its_version_and_commit() {
    // None at all.
    let double = Double::new();
    let (text, code) = stage(&double.settings(NOW));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [format!(
            "component site: the archive is missing: the run's builds handed on no artifact \
             {ARTIFACT}."
        )]
    );
    assert!(!wrote(&double.calls()), "{:?}", double.calls());

    // One of another version, as a pull request's build names it, and one of
    // another commit: neither is this release's.
    let double = Double::new();
    double.hand_on(&format!("site-site@1.0.0-pr.3@{HEAD}"));
    double.hand_on("site-site@1.0.0@fedcba");
    let (text, code) = stage(&double.settings(NOW));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [
            format!(
                "component site: the artifact site-site@1.0.0-pr.3@{HEAD} holds an archive of \
                 1.0.0-pr.3, and this run releases 1.0.0."
            ),
            "component site: the artifact site-site@1.0.0@fedcba was built from fedcba, and \
             this run releases 0123456789abcdef0123456789abcdef01234567."
                .to_owned(),
            format!(
                "component site: the archive is missing: the run's builds handed on no artifact \
                 {ARTIFACT}."
            ),
        ]
    );
    assert!(!wrote(&double.calls()), "{:?}", double.calls());

    // One that expired.
    let double = Double::new();
    let id = double.hand_on(ARTIFACT);
    double.state().run.entry(id)["expired"] = json!(true);
    let (text, code) = stage(&double.settings(NOW));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [format!(
            "component site: the archive is missing: the artifact {ARTIFACT} expired."
        )]
    );
}

#[test]
fn of_several_artifacts_of_the_name_the_last_one_is_deployed() {
    let double = Double::new();
    double.hand_on(ARTIFACT);
    let last = double.hand_on(ARTIFACT);

    let (text, code) = stage(&double.settings(NOW));

    assert_eq!(code, 0, "{text}");
    let created = double.request(
        "POST",
        &format!("/github/repos/{REPOSITORY}/pages/deployments"),
    );
    let body: Value = serde_json::from_slice(&created.body).unwrap();
    assert_eq!(body["artifact_id"], json!(last));
}

#[test]
fn a_listing_that_cannot_be_read_fails_before_anything_is_written() {
    let double = Double::new();
    double.answer(
        "GET",
        LISTING,
        &[Some((500, json!({ "message": "down" }).to_string()))],
    );

    let (text, code) = stage(&double.settings(NOW));

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [format!(
            "the artifacts of the run {RUN} cannot be listed: GitHub refused GET {LISTING} with \
             500: down"
        )]
    );
    assert!(!wrote(&double.calls()), "{:?}", double.calls());
}

fn variables(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: BTreeMap<String, String> = pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    move |name| map.get(name).cloned()
}

const VARIABLES: &[(&str, &str)] = &[
    ("GITHUB_REPOSITORY", "acme/site"),
    ("GITHUB_API_URL", "https://api.github.com"),
    ("GITHUB_TOKEN", TOKEN),
    ("GITHUB_RUN_ID", "4711"),
];

/// The settings of these variables beside [`VARIABLES`], or why they are
/// refused.
fn read(pairs: &[(&str, &str)]) -> Result<Settings, String> {
    let mut all = VARIABLES.to_vec();
    all.extend_from_slice(pairs);
    Settings::read(&variables(&all), OsString::new())
}

#[test]
fn the_settings_of_pages_come_from_the_variables_of_a_run() {
    // A run that asks for no OIDC token, or names only half of it, has none.
    for pairs in [
        &[][..],
        &[("ACTIONS_ID_TOKEN_REQUEST_URL", "https://token.example/")][..],
        &[("ACTIONS_ID_TOKEN_REQUEST_TOKEN", REQUEST_TOKEN)][..],
    ] {
        let settings = read(pairs).unwrap();
        assert_eq!(
            settings.pages,
            Pages {
                oidc: None,
                wait: Wait::RUN
            }
        );
    }
    assert_eq!(Wait::RUN.within, Duration::from_mins(10));

    let settings = read(&[
        (
            "ACTIONS_ID_TOKEN_REQUEST_URL",
            "https://token.example/?api-version=2.0",
        ),
        ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", REQUEST_TOKEN),
    ])
    .unwrap();
    let oidc = settings.pages.oidc.unwrap();
    assert_eq!(oidc.url, "https://token.example/?api-version=2.0");
    assert_eq!(oidc.token, REQUEST_TOKEN);
    // No `{:?}` shows the token.
    let shown = format!("{oidc:?}");
    assert_eq!(
        shown,
        "Oidc { url: \"https://token.example/?api-version=2.0\", token: \"***\" }"
    );

    for name in [
        "ACTIONS_ID_TOKEN_REQUEST_URL",
        "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
        "NEBENSOUND_PAGES_WAIT",
    ] {
        assert_eq!(
            read(&[(name, "a\nb")]).unwrap_err(),
            format!("{name} holds a control character")
        );
    }
}

#[test]
fn only_a_double_of_github_has_the_wait_shortened() {
    let double = [("GITHUB_API_URL", "http://127.0.0.1:4711/github")];
    let settings = read(&[double[0], ("NEBENSOUND_PAGES_WAIT", "1")]).unwrap();
    assert_eq!(
        settings.pages.wait,
        Wait {
            within: Duration::from_secs(1),
            interval: Wait::RUN.interval,
        }
    );

    assert_eq!(
        read(&[("NEBENSOUND_PAGES_WAIT", "1")]).unwrap_err(),
        "NEBENSOUND_PAGES_WAIT is set, and it may be set only for a double of GitHub on a \
         loopback address of the computer, in a test"
    );
    for given in ["soon", "+1", "-1"] {
        assert_eq!(
            read(&[double[0], ("NEBENSOUND_PAGES_WAIT", given)]).unwrap_err(),
            format!(
                "NEBENSOUND_PAGES_WAIT is {given:?}, and it names the seconds the stage waits \
                 for a deployment, a whole number"
            )
        );
    }
}

#[test]
fn releases_that_cannot_be_read_stop_the_stage_before_anything_is_written() {
    let double = Double::new();
    double.hand_on(ARTIFACT);
    double.answer(
        "GET",
        "releases?per_page=100&page=1",
        &[Some((500, json!({ "message": "down" }).to_string()))],
    );

    let (text, code) = stage(&double.settings(NOW));

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        ["GitHub refused GET releases?per_page=100&page=1 with 500: down"]
    );
    assert!(!wrote(&double.calls()), "{:?}", double.calls());
    assert!(
        deploying(&double.calls()).is_empty(),
        "{:?}",
        double.calls()
    );
}
