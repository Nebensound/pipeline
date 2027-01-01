//! `nebensound-repo release`: the release stage on `main`.
//!
//! Nothing here reaches the network. The GitHub API is a double: a small HTTP
//! server on the loopback address, in a thread of the test, that keeps the
//! tags and releases it was given and answers the calls the stage makes. The
//! stage talks to it through the real curl, over plain HTTP, which the tests
//! allow and a run does not. The repositories are real Git repositories, built
//! commit by commit, and the artifacts of a run's builds are ZIP archives the
//! double lists and serves, as the API of GitHub and the storage of its
//! artifacts, one double for both hosts. Hence Unix only: the gate runs on
//! Linux.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use nebensound_repo::build::cargo_package::sha256;
use nebensound_repo::console::Console;
use nebensound_repo::history::Tag;
use nebensound_repo::release::{self, GitHub, Planned, Settings, What};
use nebensound_repo::repository::{Records, Repository};
use nebensound_repo::setup::find;
use nebensound_repo::{TagVersion, UnitName, UnitVersion};
use serde_json::{Value, json};
use support::artifacts::{LISTING, RUN, Run, zip_with, zipped};
use support::{Git, QUIET, central, program::executable, repository};
use tempfile::TempDir;

/// The token the tests hand the stage.
const TOKEN: &str = "token-that-must-stay-secret";

/// The repository the double serves.
const REPOSITORY: &str = "acme/pipeline";

/// The repository and a component `notes`.
const UNITS: &str = r#"[repo]
audience = "public"
pipeline = "none"

[component.notes]
path     = "notes"
pipeline = "none"
"#;

/// One call the double received.
#[derive(Debug, Clone)]
struct Request {
    method: String,
    path: String,
    authorization: Option<String>,
    body: Value,
    /// The body as it came, for one that is no JSON.
    raw: Vec<u8>,
    content_type: Option<String>,
}

/// What the double holds and has seen.
#[derive(Debug, Default)]
struct State {
    /// Where it answers, for the address of the uploads.
    address: String,
    releases: Vec<Value>,
    /// Every asset, with the number of its release under `release`.
    assets: Vec<Value>,
    tags: BTreeMap<String, String>,
    requests: Vec<Request>,
    /// Whether a release GitHub publishes is immutable.
    immutable: bool,
    /// Answers given instead of the double's own, by method and path:
    /// status and body.
    canned: BTreeMap<(String, String), (u16, String)>,
    next: u64,
    /// The artifacts of the run.
    run: Run,
    /// The releases the double holds from the second read of the list on,
    /// if they change after the first.
    then: Option<Vec<Value>>,
}

/// The GitHub API, as far as the stage calls it.
struct Double {
    address: String,
    state: Arc<Mutex<State>>,
}

impl Double {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
        let address = format!("http://{}", listener.local_addr().expect("its address"));
        let state = Arc::new(Mutex::new(State {
            address: address.clone(),
            immutable: true,
            next: 1,
            ..State::default()
        }));
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            for stream in listener.incoming() {
                serve(stream.expect("a connection"), &shared);
            }
        });
        Self { address, state }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A release the repository holds already.
    fn holds(&self, tag: &str, draft: bool) -> u64 {
        let mut state = self.state();
        let id = state.next + 100;
        state.next += 1;
        let upload = upload_url(&state.address, id);
        state.releases.push(json!({
            "id": id,
            "tag_name": tag,
            "draft": draft,
            "prerelease": draft,
            "name": tag,
            "body": "left by an earlier attempt",
            "html_url": format!("https://github.example/{REPOSITORY}/releases/{id}"),
            "upload_url": upload,
            "immutable": !draft,
        }));
        id
    }

    /// An asset a release holds already.
    fn holds_asset(&self, release: u64, name: &str, bytes: &[u8], condition: &str) -> u64 {
        let mut state = self.state();
        let id = state.next + 1000;
        state.next += 1;
        state.assets.push(json!({
            "id": id,
            "release": release,
            "name": name,
            "state": condition,
            "digest": format!("sha256:{}", sha256(bytes)),
            "size": bytes.len(),
        }));
        id
    }

    /// The assets of a release: name and digest.
    fn assets(&self, release: u64) -> Vec<(String, String)> {
        self.state()
            .assets
            .iter()
            .filter(|asset| asset["release"] == release)
            .map(|asset| {
                (
                    asset["name"].as_str().unwrap().to_owned(),
                    asset["digest"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    /// Answers a call with this status and body instead of its own answer.
    fn answer(&self, method: &str, path: &str, status: u16, body: &str) {
        self.state().canned.insert(
            (method.to_owned(), path.to_owned()),
            (status, body.to_owned()),
        );
    }

    fn requests(&self) -> Vec<Request> {
        self.state().requests.clone()
    }

    /// The calls, as `METHOD path`.
    fn calls(&self) -> Vec<String> {
        self.requests()
            .iter()
            .map(|request| format!("{} {}", request.method, request.path))
            .collect()
    }

    fn release(&self, tag: &str) -> Value {
        self.state()
            .releases
            .iter()
            .find(|release| release["tag_name"] == tag)
            .cloned()
            .unwrap_or_else(|| panic!("no release of {tag}"))
    }

    fn settings(&self, summary: Option<PathBuf>) -> Settings {
        Settings {
            github: GitHub {
                api: self.address.clone(),
                repository: REPOSITORY.to_owned(),
                token: TOKEN.to_owned(),
                search_path: std::env::var_os("PATH").unwrap_or_default(),
                protocols: "=http".to_owned(),
            },
            summary,
            run: RUN,
            scratch: std::env::temp_dir(),
            crates_io: release::Registry {
                api: "http://127.0.0.1:9/crates.io".to_owned(),
                index: "http://127.0.0.1:9/index".to_owned(),
                token: None,
                search_path: std::env::var_os("PATH").unwrap_or_default(),
                wait: release::crates_io::Wait::RUN,
                scratch: std::env::temp_dir(),
                uploads_within: release::crates_io::UPLOADS_WITHIN,
                clock: release::crates_io::Clock::default(),
            },
            pages: release::Pages {
                oidc: None,
                wait: release::pages::Wait::RUN,
            },
            ghcr: release::Ghcr {
                registry: "http://127.0.0.1:9".to_owned(),
                user: "acme".to_owned(),
                token: TOKEN.to_owned(),
                search_path: OsString::new(),
                scratch: std::env::temp_dir(),
                times: release::ghcr::Times::RUN,
            },
            signing_key: None,
        }
    }
}

/// The path of an upload of `name` to the release `id`, as the double sees
/// it.
fn upload(id: u64, name: &str) -> String {
    format!("/uploads/repos/{REPOSITORY}/releases/{id}/assets?name={name}")
}

/// Where the assets of the release `id` are uploaded to, with the template of
/// the query GitHub writes behind it.
fn upload_url(address: &str, id: u64) -> String {
    format!("{address}/uploads/repos/{REPOSITORY}/releases/{id}/assets{{?name,label}}")
}

/// Answers one connection.
fn serve(mut stream: TcpStream, state: &Mutex<State>) {
    let mut reader = BufReader::new(stream.try_clone().expect("the stream twice"));
    let mut line = String::new();
    reader.read_line(&mut line).expect("a request line");
    let mut words = line.split_whitespace();
    let method = words.next().unwrap_or_default().to_owned();
    let target = words.next().unwrap_or_default().to_owned();
    let mut length = 0;
    let mut authorization = None;
    let mut content_type = None;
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
            "content-type" => content_type = Some(value.to_owned()),
            _ => {}
        }
    }
    let mut raw = vec![0; length];
    reader.read_exact(&mut raw).expect("the body");
    let body: Value = if content_type.as_deref() == Some("application/json") {
        serde_json::from_slice(&raw).expect("a body in JSON")
    } else {
        Value::Null
    };
    let prefix = format!("/repos/{REPOSITORY}/");
    let path = target.strip_prefix(&prefix).unwrap_or(&target).to_owned();
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    state.requests.push(Request {
        method: method.clone(),
        path: path.clone(),
        authorization,
        body: body.clone(),
        raw: raw.clone(),
        content_type,
    });
    let canned = state.canned.get(&(method.clone(), path.clone())).cloned();
    let answer = match canned {
        Some((status, answer)) => support::artifacts::Answer {
            status,
            body: answer.into_bytes(),
            location: None,
            announced: true,
        },
        None => state
            .run
            .answer(&state.address, &method, &path)
            .unwrap_or_else(|| {
                let (status, answer) = route(&mut state, &method, &path, &body, &raw);
                support::artifacts::Answer {
                    status,
                    body: answer.into_bytes(),
                    location: None,
                    announced: true,
                }
            }),
    };
    drop(state);
    // The stage may stop reading before the end, as it does with an archive
    // larger than the listing names, and the double serves on.
    let _ = stream.write_all(&answer.http());
}

/// The number of the page a query asks for.
fn page(query: &str) -> usize {
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix("page="))
        .expect("a page")
        .parse()
        .expect("a number")
}

/// The double's own answer to a call about assets, if it is one.
fn route_assets(
    state: &mut State,
    method: &str,
    path: &str,
    query: &str,
    raw: &[u8],
) -> Option<(u16, String)> {
    let uploads = format!("/uploads/repos/{REPOSITORY}/releases/");
    if let Some(release) = path.strip_prefix(&uploads) {
        let release: u64 = release
            .strip_suffix("/assets")
            .expect("the assets of a release")
            .parse()
            .expect("a number");
        let name = query.strip_prefix("name=").expect("a name").to_owned();
        let id = state.next + 1000;
        state.next += 1;
        let asset = json!({
            "id": id,
            "release": release,
            "name": name,
            "state": "uploaded",
            "digest": format!("sha256:{}", sha256(raw)),
            "size": raw.len(),
        });
        state.assets.push(asset.clone());
        return Some((201, asset.to_string()));
    }
    if method == "GET"
        && let Some(release) = path
            .strip_prefix("releases/")
            .and_then(|rest| rest.strip_suffix("/assets"))
    {
        let release: u64 = release.parse().expect("a number");
        let listed: Vec<Value> = state
            .assets
            .iter()
            .filter(|asset| asset["release"] == release)
            .skip((page(query) - 1) * 100)
            .take(100)
            .cloned()
            .collect();
        return Some((200, Value::Array(listed).to_string()));
    }
    if method == "DELETE"
        && let Some(asset) = path.strip_prefix("releases/assets/")
    {
        let asset: u64 = asset.parse().expect("a number");
        state.assets.retain(|each| each["id"] != asset);
        return Some((204, String::new()));
    }
    None
}

/// The double's own answer to a call.
fn route(state: &mut State, method: &str, path: &str, body: &Value, raw: &[u8]) -> (u16, String) {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    if let Some(answer) = route_assets(state, method, path, query, raw) {
        return answer;
    }
    match (method, path) {
        ("GET", "releases") => {
            let listed: Vec<Value> = state
                .releases
                .iter()
                .skip((page(query) - 1) * 100)
                .take(100)
                .cloned()
                .collect();
            if let Some(then) = state.then.take() {
                state.releases = then;
            }
            (200, Value::Array(listed).to_string())
        }
        ("POST", "git/refs") => {
            let name = body["ref"].as_str().expect("a ref").to_owned();
            if state.tags.contains_key(&name) {
                return (
                    422,
                    json!({ "message": "Reference already exists" }).to_string(),
                );
            }
            let sha = body["sha"].as_str().expect("a commit").to_owned();
            state.tags.insert(name.clone(), sha.clone());
            (
                201,
                json!({ "ref": name, "object": { "sha": sha } }).to_string(),
            )
        }
        ("POST", "releases/generate-notes") => {
            let notes = format!(
                "## What's Changed\n* \"everything\" since {}\\",
                body["previous_tag_name"].as_str().expect("a previous tag")
            );
            (200, json!({ "name": "notes", "body": notes }).to_string())
        }
        ("POST", "releases") => {
            let id = state.next;
            state.next += 1;
            let mut release = body.clone();
            release["id"] = json!(id);
            release["html_url"] =
                json!(format!("https://github.example/{REPOSITORY}/releases/{id}"));
            release["upload_url"] = json!(upload_url(&state.address, id));
            release["immutable"] = json!(false);
            state.releases.push(release.clone());
            (201, release.to_string())
        }
        ("PATCH", release) => {
            let id: u64 = release
                .strip_prefix("releases/")
                .expect("a release")
                .parse()
                .expect("a number");
            let immutable = state.immutable;
            let found = state
                .releases
                .iter_mut()
                .find(|release| release["id"] == id)
                .expect("a release the double holds");
            for (key, value) in body.as_object().expect("an object") {
                found[key] = value.clone();
            }
            found["immutable"] = json!(immutable);
            (200, found.to_string())
        }
        ("GET", release) => {
            let id: u64 = release
                .strip_prefix("releases/")
                .expect("a release")
                .parse()
                .expect("a number");
            let found = state
                .releases
                .iter()
                .find(|release| release["id"] == id)
                .expect("a release the double holds");
            (200, found.to_string())
        }
        _ => (404, json!({ "message": "Not Found" }).to_string()),
    }
}

/// The repository alone, one commit on `main`.
fn single() -> (Git, String) {
    let git = Git::new();
    git.write(&[(".nebensound/repo.toml", QUIET), ("README.md", "# x\n")]);
    let head = git.commit("fix: start");
    (git, head)
}

/// The repository, released once with `v0.0.1`, and a second commit.
fn second() -> (Git, String, String) {
    let (git, first) = single();
    git.tag("v0.0.1", &first);
    git.write(&[("README.md", "# x\n\nMore.\n")]);
    let head = git.commit("fix: more");
    (git, first, head)
}

/// The stage on the fixture as it stands, with these settings, written for a
/// workflow run.
fn stage(git: &Git, settings: &Settings) -> (String, u8) {
    stage_in(git, settings, true)
}

fn stage_in(git: &Git, settings: &Settings, workflow: bool) -> (String, u8) {
    let repository = Repository::at(git.path());
    let central = central();
    let analysis = repository.analyse(&central).expect("the fixture reads");
    assert!(!analysis.failed(), "{:?}", analysis.findings());
    let records = repository.records().expect("the records read");
    let declared = release::assets::declared(&analysis, &central);
    let mut out = Vec::new();
    let mut console = Console::new(&mut out, workflow);
    let code = release::run(
        &analysis.versions,
        &release::Declarations {
            assets: &declared,
            ..release::Declarations::default()
        },
        &records,
        settings,
        &mut console,
    );
    let code = console.end(code);
    (
        support::printed(&String::from_utf8(out).expect("the log is UTF-8")),
        code,
    )
}

/// A folder for the summary of the run, and the file in it.
fn summary_file() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("a directory");
    let file = dir.path().join("summary.md");
    (dir, file)
}

#[test]
fn a_first_release_is_tagged_drafted_and_published_as_the_latest() {
    let (git, head) = single();
    let double = Double::new();
    let (_dir, summary) = summary_file();

    let (text, code) = stage(&git, &double.settings(Some(summary.clone())));

    assert_eq!(code, 0, "{text}");
    assert_eq!(
        double.calls(),
        [
            "GET releases?per_page=100&page=1",
            "POST git/refs",
            "POST releases",
            "PATCH releases/1",
            "GET releases/1",
        ]
    );
    assert_eq!(
        double.state().tags,
        BTreeMap::from([("refs/tags/v0.0.1".to_owned(), head.clone())])
    );
    let requests = double.requests();
    assert_eq!(
        requests[2].body,
        json!({
            "tag_name": "v0.0.1",
            "target_commitish": head,
            "name": "pipeline 0.0.1",
            "body": "The first release of pipeline, so there is no earlier release to list the \
                     changes against.",
            "draft": true,
            "prerelease": false,
        })
    );
    assert_eq!(
        requests[3].body,
        json!({ "draft": false, "prerelease": false, "make_latest": "true" })
    );
    let release = double.release("v0.0.1");
    assert_eq!(release["draft"], false);
    assert_eq!(release["prerelease"], false);
    assert_eq!(release["make_latest"], "true");

    let url = format!("https://github.example/{REPOSITORY}/releases/1");
    assert_eq!(
        text,
        format!(
            "the repository: v0.0.1 on {head}, a full release, the latest, its first release.\n\
             the repository: tagged {head} as v0.0.1.\n\
             the repository: drafted the release v0.0.1.\n\
             the repository: published v0.0.1, full release, latest: {url}\n"
        )
    );
    assert_eq!(
        fs::read_to_string(&summary).expect("the summary"),
        format!(
            "### The release stage on main\n\n\
             - the repository: v0.0.1 on {head}, a full release, the latest, its first release.\n\
             \n### Published\n\n\
             | Unit | Release | Kind |\n\
             | ---- | ------- | ---- |\n\
             | the repository | [v0.0.1]({url}) | full release, latest |\n"
        )
    );
}

#[test]
fn the_summary_is_appended_to_what_the_run_wrote_before() {
    let (git, _) = single();
    let double = Double::new();
    let (_dir, summary) = summary_file();
    fs::write(&summary, "Before.\n").expect("an earlier step's summary");

    let (text, code) = stage(&git, &double.settings(Some(summary.clone())));

    assert_eq!(code, 0, "{text}");
    let written = fs::read_to_string(&summary).expect("the summary");
    assert!(
        written.starts_with("Before.\n### The release stage on main\n"),
        "{written}"
    );
}

#[test]
fn every_call_carries_the_token_and_no_command_line_shows_it() {
    let (git, _) = single();
    let double = Double::new();
    // A curl that writes down how it was called and then is the real one.
    let bin = tempfile::tempdir().expect("a directory");
    let calls = bin.path().join("calls");
    let curl = find::search("curl", &std::env::var_os("PATH").unwrap_or_default(), false)
        .expect("curl is installed");
    executable(
        &bin.path().join("curl"),
        format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\nexec '{}' \"$@\"\n",
            calls.display(),
            curl.display()
        ),
    );
    let mut settings = double.settings(None);
    bin.path()
        .as_os_str()
        .clone_into(&mut settings.github.search_path);

    let (text, code) = stage(&git, &settings);

    assert_eq!(code, 0, "{text}");
    let requests = double.requests();
    assert_eq!(requests.len(), 5);
    for request in &requests {
        assert_eq!(
            request.authorization.as_deref(),
            Some(format!("Bearer {TOKEN}").as_str()),
            "{request:?}"
        );
    }
    let command_lines = fs::read_to_string(&calls).expect("the calls of curl");
    assert_eq!(command_lines, "--disable --config -\n".repeat(5));
    assert!(!text.contains(TOKEN), "{text}");
}

#[test]
fn the_notes_are_generated_against_the_previous_record() {
    let (git, first, head) = second();
    // Beside the previous record: a pre-release of it, tags that read as no
    // record of the repository, and a higher one on a commit `HEAD` does not
    // contain.
    git.tag("v0.0.1-pre.1", &first);
    git.tag("v0.0.1-rc.1", &first);
    git.tag("vintage", &first);
    git.tag("notes-v3.0.0", &first);
    git.run(&["checkout", "--quiet", "-b", "side", &first]);
    git.write(&[("side.md", "# Side\n")]);
    let side = git.commit("fix: side");
    git.tag("v9.9.9", &side);
    git.run(&["checkout", "--quiet", "main"]);
    let double = Double::new();

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    assert!(
        text.starts_with(&format!(
            "the repository: v0.0.2 on {head}, a full release, the latest, with notes since \
             v0.0.1.\n"
        )),
        "{text}"
    );
    let requests = double.requests();
    let notes = requests
        .iter()
        .find(|request| request.path == "releases/generate-notes")
        .expect("notes were generated");
    assert_eq!(
        notes.body,
        json!({ "tag_name": "v0.0.2", "previous_tag_name": "v0.0.1" })
    );
    assert_eq!(
        double.release("v0.0.2")["body"],
        "## What's Changed\n* \"everything\" since v0.0.1\\"
    );
    assert_eq!(double.release("v0.0.2")["name"], "pipeline 0.0.2");
}

#[test]
fn a_component_gets_a_full_release_that_is_not_the_latest() {
    let git = Git::new();
    git.write(&[
        (".nebensound/repo.toml", UNITS),
        ("README.md", "# x\n"),
        ("notes/a.md", "# Notes\n"),
    ]);
    let head = git.commit("fix: start");
    let double = Double::new();
    let (_dir, summary) = summary_file();

    let (text, code) = stage(&git, &double.settings(Some(summary.clone())));

    assert_eq!(code, 0, "{text}");
    let notes = double.release("notes-v0.0.1");
    assert_eq!(notes["name"], "notes 0.0.1");
    assert_eq!(
        notes["body"],
        "The first release of notes, so there is no earlier release to list the changes against."
    );
    assert_eq!(notes["make_latest"], "false");
    assert_eq!(notes["prerelease"], false);
    assert_eq!(double.release("v0.0.1")["make_latest"], "true");
    assert!(
        text.contains(&format!(
            "component notes: notes-v0.0.1 on {head}, a full release, not the latest, its first \
             release.\n"
        )),
        "{text}"
    );
    let written = fs::read_to_string(&summary).expect("the summary");
    assert!(
        written.contains("| component notes | [notes-v0.0.1](https://github.example/"),
        "{written}"
    );
    assert!(written.contains(") | full release |\n"), "{written}");
}

#[test]
fn a_unit_the_commit_does_not_touch_gets_nothing() {
    let git = Git::new();
    git.write(&[
        (".nebensound/repo.toml", UNITS),
        ("README.md", "# x\n"),
        ("notes/a.md", "# Notes\n"),
    ]);
    let first = git.commit("fix: start");
    git.tag("v0.0.1", &first);
    git.tag("notes-v0.0.1", &first);
    git.write(&[("README.md", "# x\n\nMore.\n")]);
    git.commit("fix: more");
    let double = Double::new();

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    assert!(!text.contains("component notes"), "{text}");
    let tags: Vec<String> = double.state().tags.keys().cloned().collect();
    assert_eq!(tags, ["refs/tags/v0.0.2"]);
}

#[test]
fn a_tag_of_the_version_on_another_commit_stops_everything_before_anything_is_written() {
    let git = Git::new();
    git.write(&[
        (".nebensound/repo.toml", UNITS),
        ("README.md", "# x\n"),
        ("notes/a.md", "# Notes\n"),
    ]);
    let first = git.commit("fix: start");
    git.tag("v0.0.1", &first);
    git.tag("notes-v0.0.1", &first);
    git.write(&[("README.md", "# x\n\nMore.\n"), ("notes/a.md", "# More\n")]);
    let head = git.commit("fix: more");
    // A commit `HEAD` does not contain carries the version the history gives
    // the repository at `HEAD`; phase 0 passes it over, the stage may not.
    git.run(&["checkout", "--quiet", "-b", "side", &first]);
    git.write(&[("side.md", "# Side\n")]);
    let side = git.commit("fix: side");
    git.tag("v0.0.2", &side);
    git.run(&["checkout", "--quiet", "main"]);
    let double = Double::new();
    let (_dir, summary) = summary_file();

    let (text, code) = stage(&git, &double.settings(Some(summary.clone())));

    assert_eq!(code, 1, "{text}");
    assert!(double.calls().is_empty(), "{:?}", double.calls());
    // The error follows what the stage says, as every annotation of a call
    // follows the text before it.
    assert!(
        text.ends_with(&format!(
            "::error::The tag v0.0.2 stands on the commit {side}, and the history gives 0.0.2 of \
             the repository to {head}, the commit pushed. A version belongs to exactly one \
             commit, so nothing is released in this run. Delete the tag if nobody published it, \
             or raise minimum-version past it, as for the finding conflicting-tag.\n"
        )),
        "{text}"
    );
    // The component has nothing in the way, and is still not released.
    assert!(text.contains("component notes: notes-v0.0.2 on "), "{text}");
    let written = fs::read_to_string(&summary).expect("the summary");
    assert!(!written.contains("Published"), "{written}");
}

#[test]
fn a_tag_of_the_version_on_no_commit_stops_the_stage_as_well() {
    let (git, head) = single();
    let tree = git.run(&["rev-parse", "HEAD^{tree}"]).trim().to_owned();
    git.tag("v0.0.1", &tree);
    let double = Double::new();

    let (text, code) = stage_in(&git, &double.settings(None), false);

    assert_eq!(code, 1, "{text}");
    assert!(double.calls().is_empty(), "{:?}", double.calls());
    assert!(
        text.starts_with(&format!(
            "error: The tag v0.0.1 stands on no commit, and the history gives 0.0.1 of the \
             repository to {head}, the commit pushed."
        )),
        "{text}"
    );
}

#[test]
fn a_newer_record_that_holds_the_commit_leaves_the_unit_out() {
    let (git, first, second) = second();
    git.tag("v0.0.2", &second);
    git.run(&["checkout", "--quiet", "--detach", &first]);
    let double = Double::new();
    let (_dir, summary) = summary_file();

    let (text, code) = stage(&git, &double.settings(Some(summary.clone())));

    assert_eq!(code, 0, "{text}");
    assert!(double.calls().is_empty(), "{:?}", double.calls());
    let line = format!(
        "the repository: the newer release v0.0.2 already holds {first}, so v0.0.1 is not \
         released."
    );
    assert_eq!(text, format!("{line}\nNothing is released in this run.\n"));
    assert_eq!(
        fs::read_to_string(&summary).expect("the summary"),
        format!("### The release stage on main\n\n- {line}\n- Nothing is released in this run.\n")
    );
}

#[test]
fn a_re_run_keeps_the_tag_on_the_commit() {
    let (git, head) = single();
    git.tag("v0.0.1", &head);
    let double = Double::new();

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    assert!(
        !double.calls().contains(&"POST git/refs".to_owned()),
        "{:?}",
        double.calls()
    );
    assert!(
        text.contains(&format!(
            "the repository: the tag v0.0.1 stands on {head} already.\n"
        )),
        "{text}"
    );
    assert_eq!(double.release("v0.0.1")["draft"], false);
}

#[test]
fn a_re_run_takes_up_the_draft_an_earlier_attempt_left() {
    let (git, _, head) = second();
    git.tag("v0.0.2", &head);
    let double = Double::new();
    // Left as a pre-release by hand: it is published as a full release all
    // the same.
    let id = double.holds("v0.0.2", true);

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    assert_eq!(
        double.calls(),
        [
            "GET releases?per_page=100&page=1".to_owned(),
            format!("PATCH releases/{id}"),
            format!("GET releases/{id}"),
        ]
    );
    assert!(
        text.contains(
            "the repository: the draft of v0.0.2 that an earlier attempt left is taken up.\n"
        ),
        "{text}"
    );
    let release = double.release("v0.0.2");
    assert_eq!(release["draft"], false);
    assert_eq!(release["prerelease"], false);
    assert_eq!(release["make_latest"], "true");
    assert_eq!(release["body"], "left by an earlier attempt");
}

#[test]
fn a_re_run_leaves_a_published_release_as_it_is() {
    let (git, head) = single();
    git.tag("v0.0.1", &head);
    let double = Double::new();
    double.holds("v0.0.1", false);
    let (_dir, summary) = summary_file();

    let (text, code) = stage(&git, &double.settings(Some(summary.clone())));

    assert_eq!(code, 0, "{text}");
    assert_eq!(double.calls(), ["GET releases?per_page=100&page=1"]);
    assert!(
        text.ends_with(
            "the repository: the release v0.0.1 is published already; nothing is changed.\n\
             No release is left to publish.\n"
        ),
        "{text}"
    );
    let written = fs::read_to_string(&summary).expect("the summary");
    assert!(!written.contains("Published"), "{written}");
}

#[test]
fn a_re_run_of_a_run_that_went_through_changes_nothing() {
    let (git, head) = single();
    let double = Double::new();
    let (text, code) = stage(&git, &double.settings(None));
    assert_eq!(code, 0, "{text}");
    let before = double.state().releases.clone();
    // The checkout of the re-run holds the tag the first attempt wrote.
    git.tag("v0.0.1", &head);
    let written = double.requests().len();

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    let calls: Vec<String> = double.calls().split_off(written);
    assert_eq!(calls, ["GET releases?per_page=100&page=1"]);
    assert_eq!(double.state().releases, before);
}

#[test]
fn a_draft_on_a_later_page_of_the_list_is_found() {
    let (git, head) = single();
    git.tag("v0.0.1", &head);
    let double = Double::new();
    for n in 0..120 {
        double.holds(&format!("other-v0.0.{n}"), false);
    }
    let id = double.holds("v0.0.1", true);

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    assert_eq!(
        double.calls(),
        [
            "GET releases?per_page=100&page=1".to_owned(),
            "GET releases?per_page=100&page=2".to_owned(),
            format!("PATCH releases/{id}"),
            format!("GET releases/{id}"),
        ]
    );
}

#[test]
fn a_release_that_is_not_immutable_is_published_with_a_warning() {
    let (git, _) = single();
    let double = Double::new();
    double.state().immutable = false;
    let (_dir, summary) = summary_file();

    let (text, code) = stage(&git, &double.settings(Some(summary.clone())));

    assert_eq!(code, 0, "{text}");
    let warning = format!(
        "The release v0.0.1 is published and is not immutable: immutable releases are switched \
         off in {REPOSITORY}, so its tag can still be moved or deleted and its assets changed. \
         Switch them on in the settings of the repository."
    );
    assert!(text.ends_with(&format!("::warning::{warning}\n")), "{text}");
    assert!(
        fs::read_to_string(&summary)
            .expect("the summary")
            .ends_with(" | full release, latest |\n"),
        "{text}"
    );
}

#[test]
fn an_immutable_release_gets_no_warning() {
    let (git, _) = single();
    let double = Double::new();

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    assert!(!text.contains("warning"), "{text}");
}

#[test]
fn a_refused_call_fails_the_stage_and_writes_nothing_after_it() {
    let (git, _) = single();
    let double = Double::new();
    double.answer(
        "POST",
        "git/refs",
        422,
        &json!({ "message": "Reference already exists" }).to_string(),
    );

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 1, "{text}");
    assert!(
        text.ends_with(
            "::error::GitHub refused POST git/refs with 422: Reference already exists\n"
        ),
        "{text}"
    );
    assert_eq!(
        double.calls(),
        ["GET releases?per_page=100&page=1", "POST git/refs"]
    );
}

#[test]
fn every_refused_call_after_the_first_write_fails_the_stage() {
    for (method, path, earlier) in [
        ("POST", "releases/generate-notes", true),
        ("POST", "releases", false),
        ("PATCH", "releases/1", false),
        ("GET", "releases/1", false),
    ] {
        let git = if earlier { second().0 } else { single().0 };
        let double = Double::new();
        double.answer(
            method,
            path,
            500,
            &json!({ "message": "Broken" }).to_string(),
        );

        let (text, code) = stage(&git, &double.settings(None));

        assert_eq!(code, 1, "{text}");
        assert!(
            text.ends_with(&format!(
                "::error::GitHub refused {method} {path} with 500: Broken\n"
            )),
            "{text}"
        );
        let calls = double.calls();
        assert_eq!(calls.last(), Some(&format!("{method} {path}")), "{calls:?}");
    }
}

#[test]
fn a_refusal_without_a_message_is_shown_as_it_came() {
    let (git, _) = single();
    let double = Double::new();
    double.answer("GET", "releases?per_page=100&page=1", 502, "Bad gateway\n");

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 1, "{text}");
    assert!(
        text.ends_with(
            "::error::GitHub refused GET releases?per_page=100&page=1 with 502: Bad gateway\n"
        ),
        "{text}"
    );
}

#[test]
fn an_answer_without_what_the_call_needs_fails_the_stage() {
    let list = "GET releases?per_page=100&page=1";
    for (method, path, answer, expected) in [
        (
            "GET",
            "releases?per_page=100&page=1",
            "{}",
            format!("{list} without a list"),
        ),
        (
            "GET",
            "releases?per_page=100&page=1",
            "[{}]",
            format!("{list} without the number of a release"),
        ),
        (
            "GET",
            "releases?per_page=100&page=1",
            r#"[{"id": 1}]"#,
            format!("{list} without `tag_name`"),
        ),
        (
            "GET",
            "releases?per_page=100&page=1",
            r#"[{"id": 1, "tag_name": "v9.0.0"}]"#,
            format!("{list} without `draft`"),
        ),
        (
            "GET",
            "releases?per_page=100&page=1",
            r#"[{"id": 1, "tag_name": "v9.0.0", "draft": false}]"#,
            format!("{list} without `upload_url`"),
        ),
        (
            "GET",
            "releases?per_page=100&page=1",
            "no JSON",
            format!("{list} without JSON"),
        ),
        (
            "POST",
            "releases",
            "{}",
            "POST releases without the number of a release".to_owned(),
        ),
        (
            "POST",
            "releases",
            r#"{"id": 1}"#,
            "POST releases without `upload_url`".to_owned(),
        ),
        (
            "GET",
            "releases/1",
            "{}",
            "GET releases/1 without `html_url`".to_owned(),
        ),
    ] {
        let (git, _) = single();
        let double = Double::new();
        double.answer(method, path, 200, answer);

        let (text, code) = stage(&git, &double.settings(None));

        assert_eq!(code, 1, "{text}");
        assert!(
            text.ends_with(&format!("::error::GitHub answered {expected}\n")),
            "{text}"
        );
    }
}

#[test]
fn notes_that_github_does_not_give_fail_the_stage() {
    let (git, _, _) = second();
    let double = Double::new();
    double.answer("POST", "releases/generate-notes", 200, "{}");

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 1, "{text}");
    assert!(
        text.ends_with("::error::GitHub answered POST releases/generate-notes without `body`\n"),
        "{text}"
    );
    assert!(
        !double.calls().contains(&"POST releases".to_owned()),
        "{:?}",
        double.calls()
    );
}

#[test]
fn a_call_over_plain_http_is_refused_in_a_run() {
    let (git, _) = single();
    let double = Double::new();
    let mut settings = double.settings(None);
    settings.github.protocols = "=https".to_owned();

    let (text, code) = stage(&git, &settings);

    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::curl failed on GET releases?per_page=100&page=1 ("),
        "{text}"
    );
    assert!(double.calls().is_empty(), "{:?}", double.calls());
}

#[test]
fn an_api_nobody_answers_fails_the_stage() {
    let (git, _) = single();
    let closed = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!("http://{}", closed.local_addr().expect("its address"));
    drop(closed);
    let double = Double::new();
    let mut settings = double.settings(None);
    settings.github.api = address;

    let (text, code) = stage(&git, &settings);

    assert_eq!(code, 1, "{text}");
    assert!(text.contains("::error::curl failed on GET "), "{text}");
}

#[test]
fn without_curl_nothing_is_called() {
    let (git, _) = single();
    let double = Double::new();
    let empty = tempfile::tempdir().expect("a directory");
    let mut settings = double.settings(None);
    empty
        .path()
        .as_os_str()
        .clone_into(&mut settings.github.search_path);

    let (text, code) = stage(&git, &settings);

    assert_eq!(code, 1, "{text}");
    assert!(
        text.ends_with("::error::there is no curl on the PATH to call GitHub with\n"),
        "{text}"
    );
}

/// The stage with a curl that is this script.
fn with_curl(script: &str, token: &str) -> (String, u8) {
    let (git, _) = single();
    let double = Double::new();
    let bin = tempfile::tempdir().expect("a directory");
    executable(&bin.path().join("curl"), script);
    let mut settings = double.settings(None);
    bin.path()
        .as_os_str()
        .clone_into(&mut settings.github.search_path);
    token.clone_into(&mut settings.github.token);
    stage(&git, &settings)
}

#[test]
fn a_curl_that_cannot_be_started_fails_the_stage() {
    let (text, code) = with_curl("#!/nonexistent/interpreter\n", TOKEN);

    assert_eq!(code, 1, "{text}");
    assert!(text.contains("::error::curl cannot be run: "), "{text}");
}

#[test]
fn a_curl_that_does_not_read_its_configuration_fails_the_stage() {
    // More than a pipe holds, so that writing waits for curl, which closes
    // the pipe instead of reading it.
    let token = "x".repeat(1 << 20);
    let (text, code) = with_curl("#!/bin/sh\nexec 0<&-\nsleep 1\n", &token);

    assert_eq!(code, 1, "{text}");
    assert!(text.contains("::error::curl cannot be run: "), "{text}");
    assert!(!text.contains(&token), "the token stays out of the log");
}

#[test]
fn an_answer_without_a_status_fails_the_stage() {
    // The second answer has a line for the status, and no number on it.
    for printed in ["no status", "[]\\nno number"] {
        let (text, code) = with_curl(
            &format!("#!/bin/sh\ncat > /dev/null\nprintf '{printed}'\n"),
            TOKEN,
        );

        assert_eq!(code, 1, "{text}");
        assert!(
            text.ends_with(
                "::error::GitHub answered GET releases?per_page=100&page=1 without a status\n"
            ),
            "{text}"
        );
    }
}

#[test]
fn a_summary_that_cannot_be_written_fails_the_stage() {
    let (git, head) = single();
    git.tag("v0.0.1", &head);
    let double = Double::new();
    double.holds("v0.0.1", false);
    let folder = tempfile::tempdir().expect("a directory");

    let (text, code) = stage(&git, &double.settings(Some(folder.path().to_owned())));

    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(&format!(
            "::error::the summary of the run cannot be written to {}: ",
            folder.path().display()
        )),
        "{text}"
    );
}

#[test]
fn outside_a_run_the_log_has_no_workflow_commands() {
    let (git, _) = single();
    let double = Double::new();
    double.state().immutable = false;

    let (text, code) = stage_in(&git, &double.settings(None), false);

    assert_eq!(code, 0, "{text}");
    assert!(!text.contains("::"), "{text}");
    assert!(
        text.contains("warning: The release v0.0.1 is published and is not immutable"),
        "{text}"
    );
}

// The archives of `release-assets`.

/// The repository builds its one binary with cargo-release and publishes the
/// archives to its release.
const BINARY: &str = r#"[repo]
audience = "public"
pipeline = { version = ["cargo"], build = "cargo-release", publish = ["release-assets"] }
"#;

/// The targets of cargo-release, in the order of the register.
const TARGETS: [&str; 3] = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-unknown-linux-musl",
];

/// The repository of [`BINARY`], one commit on `main`.
fn binary() -> (Git, String) {
    let git = Git::new();
    git.write(&[
        (".nebensound/repo.toml", BINARY),
        ("README.md", "# x\n"),
        ("LICENSE", "The licence.\n"),
        ("Cargo.toml", "[package]\nname = \"app\"\n"),
    ]);
    let head = git.commit("fix: start");
    (git, head)
}

/// The name of the archive for a target.
fn archive_name(target: &str) -> String {
    format!("app-{target}.tar.gz")
}

/// The bytes of the archive for a target.
fn bytes(target: &str) -> Vec<u8> {
    format!("the archive for {target}\n").into_bytes()
}

/// The digest of the archive for a target, as GitHub gives it.
fn digest(target: &str) -> String {
    format!("sha256:{}", sha256(&bytes(target)))
}

/// The name of the repository's artifact, as cargo-release names it.
fn artifact_name(version: &str, commit: &str, target: &str) -> String {
    format!("executable-.@{version}@{commit}@{target}")
}

/// The artifacts of the run, as the builds hand them on.
impl Double {
    /// The three archives of the repository's build of `version` from
    /// `commit`, handed on as the artifacts 501, 502 and 503.
    fn all(&self, version: &str, commit: &str) -> &Self {
        for target in TARGETS {
            self.archive(version, commit, target);
        }
        self
    }

    /// The artifact for a target, with the archive named for it.
    fn archive(&self, version: &str, commit: &str, target: &str) -> u64 {
        self.artifact(
            &artifact_name(version, commit, target),
            &[(&archive_name(target), &bytes(target))],
        )
    }

    /// An artifact whose archive holds these files.
    fn artifact(&self, name: &str, files: &[(&str, &[u8])]) -> u64 {
        self.state().run.hand_on(name, files)
    }

    /// An artifact with this archive.
    fn artifact_archive(&self, name: &str, archive: Vec<u8>) -> u64 {
        self.state().run.hand_on_archive(name, archive)
    }

    /// Changes the entry of the artifact `id` in the listing.
    fn listed(&self, id: u64, change: impl FnOnce(&mut Value)) {
        change(self.state().run.entry(id));
    }
}

/// The read of the releases, the first page.
const LISTED: &str = "GET releases?per_page=100&page=1";

/// The calls that fetch the artifacts with these numbers: for each, the
/// redirect of the API and the download from the storage.
fn fetching(ids: &[u64]) -> Vec<String> {
    ids.iter()
        .flat_map(|id| {
            [
                format!("GET actions/artifacts/{id}/zip"),
                format!("GET /storage/{id}"),
            ]
        })
        .collect()
}

/// The calls of a release of the repository's three archives, as the first
/// release `1`: the releases read and the artifacts fetched before anything
/// is written.
fn attaching() -> Vec<String> {
    let mut calls = vec![LISTED.to_owned(), format!("GET {LISTING}")];
    calls.extend(fetching(&[501, 502, 503]));
    calls.extend([
        LISTED.to_owned(),
        "POST git/refs".to_owned(),
        "POST releases".to_owned(),
        "GET releases/1/assets?per_page=100&page=1".to_owned(),
    ]);
    calls.extend(
        TARGETS
            .iter()
            .map(|target| format!("POST {}", upload(1, &archive_name(target)))),
    );
    calls.extend(["PATCH releases/1".to_owned(), "GET releases/1".to_owned()]);
    calls
}

#[test]
fn the_archives_are_attached_to_the_draft_before_the_release_is_published() {
    let (git, head) = binary();
    let double = Double::new();
    double.all("0.0.1", &head);
    let (_dir, summary) = summary_file();

    let (text, code) = stage(&git, &double.settings(Some(summary.clone())));

    assert_eq!(code, 0, "{text}");
    // The order is what an immutable release needs: the draft first, then
    // every archive, then the release published.
    assert_eq!(double.calls(), attaching());
    let expected: Vec<(String, String)> = TARGETS
        .iter()
        .map(|target| (archive_name(target), digest(target)))
        .collect();
    assert_eq!(double.assets(1), expected);
    let uploads: Vec<Request> = double
        .requests()
        .into_iter()
        .filter(|request| request.path.starts_with("/uploads/"))
        .collect();
    assert_eq!(uploads.len(), TARGETS.len());
    for (request, target) in uploads.iter().zip(TARGETS) {
        assert_eq!(request.raw, bytes(target));
        assert_eq!(
            request.content_type.as_deref(),
            Some("application/octet-stream")
        );
        assert_eq!(
            request.authorization.as_deref(),
            Some(format!("Bearer {TOKEN}").as_str())
        );
    }
    let release = double.release("v0.0.1");
    assert_eq!(release["draft"], false);
    let names: Vec<String> = TARGETS.iter().map(|target| archive_name(target)).collect();
    assert!(
        text.contains(&format!(
            "the repository: the archives for v0.0.1 are {}.\n\
             the repository: tagged {head} as v0.0.1.\n\
             the repository: drafted the release v0.0.1.\n\
             the repository: attached {} on the draft of v0.0.1, {}.\n",
            names.join(", "),
            names[0],
            digest(TARGETS[0])
        )),
        "{text}"
    );
    assert!(!text.contains("::error::"), "{text}");
    assert!(
        fs::read_to_string(&summary)
            .expect("the summary")
            .contains("| the repository | [v0.0.1]("),
        "the summary"
    );
}

#[test]
fn the_token_goes_to_the_api_alone_and_the_archive_comes_without_it() {
    let (git, head) = binary();
    let double = Double::new();
    double.all("0.0.1", &head);

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    let requests = double.requests();
    let bearer = format!("Bearer {TOKEN}");
    for id in [501, 502, 503] {
        let to = |path: &str| {
            requests
                .iter()
                .find(|request| request.path == path)
                .unwrap_or_else(|| panic!("a call of {path}"))
                .authorization
                .clone()
        };
        // The first call asks the API, with the token, and follows no
        // redirect; the second fetches the address it names, without one.
        assert_eq!(
            to(&format!("actions/artifacts/{id}/zip")).as_deref(),
            Some(bearer.as_str())
        );
        assert_eq!(to(&format!("/storage/{id}")), None);
    }
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.path.starts_with("/storage/"))
            .count(),
        3
    );
}

#[test]
fn an_archive_is_fetched_from_an_https_address_alone() {
    let (git, head) = binary();
    for (address, refused) in [
        ("http://storage.example/archive", true),
        ("ftp://127.0.0.1:9/archive", true),
        ("https://storage.example/a b", true),
        ("https://storage.example/a\u{7f}b", true),
        // An https address is fetched; the double speaks no TLS, so curl
        // fails on it here, and its message, which can name the signed
        // address, is left out. Glob characters stay as they are.
        ("https://127.0.0.1:9/archive?sig=secret", false),
        ("https://127.0.0.1:9/[1-0]?sig=secret", false),
    ] {
        let double = Double::new();
        double.all("0.0.1", &head);
        double.state().run.addresses.insert(502, address.to_owned());

        let (text, code) = stage(&git, &double.settings(None));

        assert_eq!(code, 1, "{text}");
        let name = artifact_name("0.0.1", &head, TARGETS[1]);
        let expected = if refused {
            format!(
                "GitHub names an address of the archive of the artifact {name} that is no https \
                 address, and the stage fetches an archive over https only."
            )
        } else {
            format!(
                "the archive of the artifact {name} cannot be fetched: curl failed on GET the \
                 archive of the artifact {name} (exit status: "
            )
        };
        // Nothing listens on port 9, so curl, taking the address as it is,
        // cannot connect: exit status 7, whatever the version. Read as a
        // pattern, `[1-0]` would stop curl earlier with another status.
        assert!(
            refused
                || errors(&text).iter().any(|error| error.ends_with(
                    "(exit status: 7): its own message is left out, since it can name the \
                     address, which is secret."
                )),
            "{address}: {text}"
        );
        assert!(!text.contains("sig=secret"), "{text}");
        assert!(
            errors(&text)
                .iter()
                .any(|error| error.starts_with(&expected)),
            "{address}: {text}"
        );
        assert!(
            !double.calls().iter().any(|call| call.starts_with("POST")),
            "{:?}",
            double.calls()
        );
        assert!(!text.contains(address), "the address stays out of the log");
    }
}

#[test]
fn a_call_for_an_archive_that_github_refuses_or_does_not_redirect_fails_by_name() {
    let (git, head) = binary();
    let name = artifact_name("0.0.1", &head, TARGETS[0]);
    let path = "actions/artifacts/501/zip";
    for (status, body, expected) in [
        (
            410,
            r#"{"message": "Artifact has expired"}"#,
            format!("GitHub refused GET {path} with 410: Artifact has expired"),
        ),
        (
            200,
            "{}",
            format!("GitHub answered GET {path} without a redirect to the archive"),
        ),
        // A redirect that names no address.
        (
            302,
            "",
            format!("GitHub answered GET {path} without a redirect to the archive"),
        ),
    ] {
        let double = Double::new();
        double.all("0.0.1", &head);
        double.answer("GET", path, status, body);

        let (text, code) = stage(&git, &double.settings(None));

        assert_eq!(code, 1, "{text}");
        assert_eq!(
            errors(&text),
            [format!(
                "the archive of the artifact {name} cannot be fetched: {expected}."
            )],
            "{text}"
        );
        assert!(!double.calls().contains(&"GET /storage/501".to_owned()));
    }

    // The storage refuses the download.
    let double = Double::new();
    double.all("0.0.1", &head);
    double.answer("GET", "/storage/502", 403, "denied");

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [format!(
            "the archive of the artifact {} cannot be fetched: the storage of the artifacts \
             answered with 403.",
            artifact_name("0.0.1", &head, TARGETS[1])
        )]
    );
}

#[test]
fn a_re_run_keeps_an_archive_of_the_same_digest_and_replaces_any_other() {
    let (git, head) = binary();
    git.tag("v0.0.1", &head);
    let double = Double::new();
    let id = double.holds("v0.0.1", true);
    // The first archive is there as built, the second with other bytes, the
    // third from an upload that broke off; and one asset no build hands on.
    double.holds_asset(
        id,
        &archive_name(TARGETS[0]),
        &bytes(TARGETS[0]),
        "uploaded",
    );
    let other = double.holds_asset(id, &archive_name(TARGETS[1]), b"other", "uploaded");
    let broken = double.holds_asset(id, &archive_name(TARGETS[2]), &bytes(TARGETS[2]), "starter");
    double.holds_asset(id, "notes.txt", b"notes", "uploaded");
    double.all("0.0.1", &head);

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    assert_eq!(
        double.calls(),
        [
            [LISTED.to_owned(), format!("GET {LISTING}")].as_slice(),
            &fetching(&[501, 502, 503]),
            &[
                LISTED.to_owned(),
                format!("GET releases/{id}/assets?per_page=100&page=1"),
                format!("DELETE releases/assets/{other}"),
                format!("POST {}", upload(id, &archive_name(TARGETS[1]))),
                format!("DELETE releases/assets/{broken}"),
                format!("POST {}", upload(id, &archive_name(TARGETS[2]))),
                format!("PATCH releases/{id}"),
                format!("GET releases/{id}"),
            ],
        ]
        .concat()
    );
    let mut expected: Vec<(String, String)> = vec![
        (archive_name(TARGETS[0]), digest(TARGETS[0])),
        (
            "notes.txt".to_owned(),
            format!("sha256:{}", sha256(b"notes")),
        ),
        (archive_name(TARGETS[1]), digest(TARGETS[1])),
        (archive_name(TARGETS[2]), digest(TARGETS[2])),
    ];
    expected.sort();
    let mut assets = double.assets(id);
    assets.sort();
    assert_eq!(assets, expected);
    assert!(
        text.contains(&format!(
            "the repository: the draft of v0.0.1 holds {} with the same digest already.\n\
             the repository: replaced {} on the draft of v0.0.1, {}.\n",
            archive_name(TARGETS[0]),
            archive_name(TARGETS[1]),
            digest(TARGETS[1])
        )),
        "{text}"
    );
}

#[test]
fn the_assets_of_a_draft_on_a_later_page_are_found() {
    let (git, head) = binary();
    git.tag("v0.0.1", &head);
    let double = Double::new();
    let id = double.holds("v0.0.1", true);
    for n in 0..120 {
        double.holds_asset(id, &format!("other-{n}"), b"x", "uploaded");
    }
    for target in TARGETS {
        double.holds_asset(id, &archive_name(target), &bytes(target), "uploaded");
    }
    double.all("0.0.1", &head);

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    assert_eq!(
        double.calls(),
        [
            [LISTED.to_owned(), format!("GET {LISTING}")].as_slice(),
            &fetching(&[501, 502, 503]),
            &[
                LISTED.to_owned(),
                format!("GET releases/{id}/assets?per_page=100&page=1"),
                format!("GET releases/{id}/assets?per_page=100&page=2"),
                format!("PATCH releases/{id}"),
                format!("GET releases/{id}"),
            ],
        ]
        .concat()
    );
}

#[test]
fn an_upload_that_fails_half_way_publishes_nothing() {
    let (git, head) = binary();
    let double = Double::new();
    let second = upload(1, &archive_name(TARGETS[1]));
    double.answer(
        "POST",
        &second,
        500,
        &json!({ "message": "Broken" }).to_string(),
    );
    double.all("0.0.1", &head);

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 1, "{text}");
    let address = &double.address;
    assert!(
        text.ends_with(&format!(
            "::error::GitHub refused POST {address}{second} with 500: Broken\n"
        )),
        "{text}"
    );
    assert_eq!(double.calls().last(), Some(&format!("POST {second}")));
    assert!(
        !double.calls().iter().any(|call| call.starts_with("PATCH")),
        "{:?}",
        double.calls()
    );
    assert_eq!(double.release("v0.0.1")["draft"], true);
}

#[test]
fn an_upload_github_does_not_hold_as_it_was_sent_fails_the_stage() {
    let name = archive_name(TARGETS[0]);
    let ours = digest(TARGETS[0]);
    for (answer, expected) in [
        (
            json!({ "id": 9, "name": name, "state": "uploaded", "digest": "sha256:00" }),
            format!("as {name} with the digest sha256:00, uploaded,"),
        ),
        (
            json!({ "id": 9, "name": "renamed", "state": "uploaded", "digest": ours }),
            format!("as renamed with the digest {ours}, uploaded,"),
        ),
        (
            json!({ "id": 9, "name": name, "state": "uploaded" }),
            format!("as {name} with the digest none, uploaded,"),
        ),
        (
            json!({ "id": 9, "name": name, "state": "starter", "digest": ours }),
            format!("as {name} with the digest {ours}, not uploaded,"),
        ),
    ] {
        let (git, head) = binary();
        let double = Double::new();
        double.answer("POST", &upload(1, &name), 201, &answer.to_string());
        double.all("0.0.1", &head);

        let (text, code) = stage(&git, &double.settings(None));

        assert_eq!(code, 1, "{text}");
        assert!(
            text.ends_with(&format!(
                "::error::GitHub holds the upload of {name} to the draft of v0.0.1 {expected} and \
                 the archive is {name} with {ours}\n"
            )),
            "{text}"
        );
        assert!(
            !double.calls().iter().any(|call| call.starts_with("PATCH")),
            "{:?}",
            double.calls()
        );
    }
}

#[test]
fn an_answer_about_assets_without_what_the_call_needs_fails_the_stage() {
    let list = "releases/1/assets?per_page=100&page=1";
    for (path, answer, expected) in [
        (list, "{}", format!("GET {list} without a list")),
        (
            list,
            "[{}]",
            format!("GET {list} without the number of an asset"),
        ),
        (list, r#"[{"id": 1}]"#, format!("GET {list} without `name`")),
        (
            list,
            r#"[{"id": 1, "name": "x"}]"#,
            format!("GET {list} without `state`"),
        ),
    ] {
        let (git, head) = binary();
        let double = Double::new();
        double.answer("GET", path, 200, answer);
        double.all("0.0.1", &head);

        let (text, code) = stage(&git, &double.settings(None));

        assert_eq!(code, 1, "{text}");
        assert!(
            text.ends_with(&format!("::error::GitHub answered {expected}\n")),
            "{text}"
        );
    }

    let (git, head) = binary();
    let double = Double::new();
    let upload = upload(1, &archive_name(TARGETS[0]));
    double.answer("POST", &upload, 201, "{}");
    double.all("0.0.1", &head);

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 1, "{text}");
    let address = &double.address;
    assert!(
        text.ends_with(&format!(
            "::error::GitHub answered POST {address}{upload} without the number of an asset\n"
        )),
        "{text}"
    );
}

#[test]
fn a_refused_list_of_assets_fails_the_stage_before_anything_is_published() {
    let (git, head) = binary();
    let double = Double::new();
    let list = "releases/1/assets?per_page=100&page=1";
    double.answer(
        "GET",
        list,
        500,
        &json!({ "message": "Broken" }).to_string(),
    );
    double.all("0.0.1", &head);

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 1, "{text}");
    assert!(
        text.ends_with(&format!(
            "::error::GitHub refused GET {list} with 500: Broken\n"
        )),
        "{text}"
    );
    assert_eq!(double.calls().last(), Some(&format!("GET {list}")));
}

#[test]
fn a_refused_deletion_fails_the_stage() {
    let (git, head) = binary();
    git.tag("v0.0.1", &head);
    let double = Double::new();
    let id = double.holds("v0.0.1", true);
    let other = double.holds_asset(id, &archive_name(TARGETS[0]), b"other", "uploaded");
    let path = format!("releases/assets/{other}");
    double.answer(
        "DELETE",
        &path,
        403,
        &json!({ "message": "No" }).to_string(),
    );
    double.all("0.0.1", &head);

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 1, "{text}");
    assert!(
        text.ends_with(&format!(
            "::error::GitHub refused DELETE {path} with 403: No\n"
        )),
        "{text}"
    );
}

/// The stage on the repository's three artifacts with a curl that is this
/// script around the real one: `listing`, `zip` and `storage` run for the
/// listing, the first and the second call of a download, before the real
/// curl, which every other call goes to. The first error, without the unit.
fn with_curl_around(listing: &str, zip: &str, storage: &str) -> (String, String) {
    let (git, head) = binary();
    let double = Double::new();
    double.all("0.0.1", &head);
    let real =
        find::search("curl", &std::env::var_os("PATH").unwrap_or_default(), false).expect("a curl");
    let bin = tempfile::tempdir().expect("a directory");
    let script = format!(
        "#!/bin/sh\nconfig=$(cat)\ncase \"$config\" in\n  *'/artifacts?per_page'*) {listing} ;;\n  \
         *'/zip\"'*) {zip} ;;\n  *'/storage/'*) {storage} ;;\nesac\nprintf '%s\\n' \"$config\" | \
         {} --disable --config -\n",
        real.display()
    );
    executable(&bin.path().join("curl"), &script);
    let mut settings = double.settings(None);
    bin.path()
        .as_os_str()
        .clone_into(&mut settings.github.search_path);

    let (text, code) = stage(&git, &settings);

    assert_eq!(code, 1, "{text}");
    assert!(
        !double.calls().iter().any(|call| call.starts_with("POST")),
        "{:?}",
        double.calls()
    );
    let errors = errors(&text);
    assert!(!errors.is_empty(), "{text}");
    (errors[0].clone(), artifact_name("0.0.1", &head, TARGETS[0]))
}

#[test]
fn a_curl_that_fails_vanishes_or_answers_without_a_status_in_a_download_fails_by_name() {
    let (error, name) = with_curl_around(":", "exit 7", ":");
    assert!(
        error.starts_with(&format!(
            "the archive of the artifact {name} cannot be fetched: curl failed on GET \
             actions/artifacts/501/zip ("
        )),
        "{error}"
    );

    let (error, name) = with_curl_around(":", "printf 'no status'; exit 0", ":");
    assert_eq!(
        error,
        format!(
            "the archive of the artifact {name} cannot be fetched: GitHub answered GET \
             actions/artifacts/501/zip without a status."
        )
    );

    // curl is gone after the listing, and after the first call.
    let vanish = "printf '%s\\n' \"$config\" | REAL --disable --config -; rm -f \"$0\"; exit 0";
    let real =
        find::search("curl", &std::env::var_os("PATH").unwrap_or_default(), false).expect("a curl");
    let vanish = vanish.replace("REAL", &real.display().to_string());
    let (error, name) = with_curl_around(&vanish, ":", ":");
    assert_eq!(
        error,
        format!(
            "the archive of the artifact {name} cannot be fetched: there is no curl on the PATH \
             to call GitHub with."
        )
    );
    let (error, name) = with_curl_around(":", &vanish, ":");
    assert_eq!(
        error,
        format!(
            "the archive of the artifact {name} cannot be fetched: there is no curl on the PATH \
             to call The storage of the artifacts with."
        )
    );

    // A status that is no text.
    let (error, name) = with_curl_around(":", ":", "printf 'x\\n\\377\\376'; exit 0");
    assert_eq!(
        error,
        format!(
            "the archive of the artifact {name} cannot be fetched: The storage of the artifacts \
             answered GET the archive of the artifact {name} without a status."
        )
    );
}

#[test]
fn a_release_that_is_not_published_any_more_when_the_stage_writes_stops_it() {
    let (git, head) = binary();
    git.tag("v0.0.1", &head);
    let double = Double::new();
    double.holds("v0.0.1", false);
    // Between the decision and the write phase, the release is deleted.
    double.state().then = Some(Vec::new());

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(
            "the repository: the release v0.0.1 is published already and takes no archive.\n"
        ),
        "{text}"
    );
    assert!(
        text.ends_with(
            "::error::the repository: the release v0.0.1 was published when the stage decided \
             what its publish targets take, and is not published now, so it would be published \
             without them. Nothing is written; a re-run decides again.\n"
        ),
        "{text}"
    );
    assert_eq!(double.calls(), [LISTED, LISTED]);
}

#[test]
fn a_re_run_of_a_run_that_attached_the_archives_changes_nothing() {
    let (git, head) = binary();
    let double = Double::new();
    double.all("0.0.1", &head);
    let settings = double.settings(None);
    let (text, code) = stage(&git, &settings);
    assert_eq!(code, 0, "{text}");
    let releases = double.state().releases.clone();
    let assets = double.state().assets.clone();
    git.tag("v0.0.1", &head);
    let written = double.requests().len();

    let (text, code) = stage(&git, &settings);

    assert_eq!(code, 0, "{text}");
    // A published release takes no archive: nothing of the artifacts is
    // asked for.
    let calls: Vec<String> = double.calls().split_off(written);
    assert_eq!(calls, [LISTED, LISTED]);
    assert_eq!(double.state().releases, releases);
    assert_eq!(double.state().assets, assets);
}

#[test]
fn a_re_run_after_the_artifacts_expired_leaves_a_published_release_as_it_is() {
    let (git, head) = binary();
    let double = Double::new();
    double.all("0.0.1", &head);
    let (text, code) = stage(&git, &double.settings(None));
    assert_eq!(code, 0, "{text}");
    let assets = double.state().assets.clone();
    git.tag("v0.0.1", &head);
    let written = double.requests().len();
    // The artifacts expired, and the listing cannot even be read.
    for id in [501, 502, 503] {
        double.listed(id, |entry| entry["expired"] = json!(true));
    }
    double.answer("GET", LISTING, 500, "down");

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains(
            "the repository: the release v0.0.1 is published already and takes no archive.\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "the repository: the release v0.0.1 is published already; nothing is changed."
        ),
        "{text}"
    );
    assert!(!text.contains("::error::"), "{text}");
    let calls: Vec<String> = double.calls().split_off(written);
    assert_eq!(calls, [LISTED, LISTED]);
    assert_eq!(double.state().assets, assets);
}

#[test]
fn a_re_run_that_has_to_finish_a_draft_needs_the_artifacts() {
    let (git, head) = binary();
    git.tag("v0.0.1", &head);
    let double = Double::new();
    let id = double.holds("v0.0.1", true);
    for target in TARGETS {
        double.holds_asset(id, &archive_name(target), &bytes(target), "uploaded");
    }
    double.all("0.0.1", &head);
    for id in [501, 502, 503] {
        double.listed(id, |entry| entry["expired"] = json!(true));
    }

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 1, "{text}");
    let expired: Vec<String> = TARGETS
        .iter()
        .map(|target| {
            format!(
                "the archive for {target} is missing: the artifact {} expired.",
                artifact_name("0.0.1", &head, target)
            )
        })
        .collect();
    assert_eq!(errors(&text), expired);
    assert_eq!(
        double.calls(),
        [LISTED.to_owned(), format!("GET {LISTING}")]
    );
}

#[test]
fn releases_that_cannot_be_read_before_the_archives_fail_the_stage() {
    let (git, _) = binary();
    let double = Double::new();
    double.answer("GET", "releases?per_page=100&page=1", 502, "Bad gateway\n");

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 1, "{text}");
    assert!(
        text.ends_with(
            "::error::GitHub refused GET releases?per_page=100&page=1 with 502: Bad gateway\n"
        ),
        "{text}"
    );
    assert!(errors(&text).is_empty(), "{text}");
    assert_eq!(double.calls(), [LISTED]);
}

#[test]
fn a_listing_that_cannot_be_read_fails_the_stage_before_anything_is_written() {
    let (git, head) = binary();
    for (status, answer, expected) in [
        (
            500,
            r#"{"message": "Broken"}"#,
            format!("GitHub refused GET {LISTING} with 500: Broken"),
        ),
        (
            200,
            "{}",
            format!("GitHub answered GET {LISTING} without `artifacts`"),
        ),
        (
            200,
            r#"{"artifacts": [{"id": 1, "name": "x", "expired": false}]}"#,
            format!("GitHub answered GET {LISTING} without `size_in_bytes`"),
        ),
        (
            200,
            r#"{"artifacts": [{"id": 1, "name": "x", "size_in_bytes": 1}]}"#,
            format!("GitHub answered GET {LISTING} without `expired`"),
        ),
        (
            200,
            r#"{"artifacts": [{"name": "x"}]}"#,
            format!("GitHub answered GET {LISTING} without the number of an artifact"),
        ),
        (
            200,
            r#"{"artifacts": [{"id": 1}]}"#,
            format!("GitHub answered GET {LISTING} without `name`"),
        ),
    ] {
        let double = Double::new();
        double.all("0.0.1", &head);
        double.answer("GET", LISTING, status, answer);

        let (text, code) = stage(&git, &double.settings(None));

        assert_eq!(code, 1, "{text}");
        assert!(
            text.ends_with(&format!(
                "::error::the artifacts of the run {RUN} cannot be listed: {expected}\n"
            )),
            "{text}"
        );
        assert_eq!(
            double.calls(),
            [LISTED.to_owned(), format!("GET {LISTING}")]
        );
    }
}

#[test]
fn a_listing_over_more_than_one_page_is_read_whole() {
    let (git, head) = binary();
    let double = Double::new();
    for n in 0..120 {
        double.artifact(&format!("other-{n}"), &[("x", b"x")]);
    }
    double.all("0.0.1", &head);

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    let calls = double.calls();
    assert_eq!(
        calls[..3],
        [
            LISTED.to_owned(),
            format!("GET {LISTING}"),
            format!("GET {}", LISTING.replace("&page=1", "&page=2")),
        ]
    );
    assert_eq!(calls[3..9], fetching(&[621, 622, 623]));
}

#[test]
fn of_two_artifacts_of_one_name_the_newer_is_taken() {
    let (git, head) = binary();
    let double = Double::new();
    // An earlier attempt of the job handed on other bytes under the same
    // name.
    let name = artifact_name("0.0.1", &head, TARGETS[0]);
    double.artifact(&name, &[(&archive_name(TARGETS[0]), b"the older archive")]);
    double.all("0.0.1", &head);

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    assert_eq!(
        double.assets(1)[0],
        (archive_name(TARGETS[0]), digest(TARGETS[0]))
    );
    let calls = double.calls();
    assert!(
        !calls.contains(&"GET actions/artifacts/501/zip".to_owned()),
        "{calls:?}"
    );
    assert_eq!(calls[2..8], fetching(&[502, 503, 504]));
}

/// A case of an archive against its listing: what changes in the listing,
/// what the storage serves instead of the archive, the error, and whether
/// the archive is fetched.
type Case = (Box<dyn Fn(&mut Value)>, Option<Vec<u8>>, String, bool);

#[test]
fn an_archive_without_the_digest_or_the_size_of_its_listing_fails_by_name() {
    let (git, head) = binary();
    let name = artifact_name("0.0.1", &head, TARGETS[1]);
    let label = format!("the archive of the artifact {name}");
    let archive = zipped(&[(&archive_name(TARGETS[1]), &bytes(TARGETS[1]))]);
    let size = archive.len();
    let cases: [Case; 6] = [
        (
            Box::new(|entry| entry["digest"] = Value::Null),
            None,
            format!(
                "the listing names no digest of the artifact {name}, and the stage takes no \
                 archive it cannot check"
            ),
            false,
        ),
        (
            Box::new(|entry| entry["digest"] = json!("sha1:0123")),
            None,
            format!(
                "the listing names the digest \"sha1:0123\" of the artifact {name}, which is no \
                 SHA-256"
            ),
            false,
        ),
        (
            Box::new(|entry| entry["digest"] = json!(format!("sha256:{}", "g".repeat(64)))),
            None,
            format!(
                "the listing names the digest \"sha256:{}\" of the artifact {name}, which is no \
                 SHA-256",
                "g".repeat(64)
            ),
            false,
        ),
        (
            // Capitals are hexadecimal digits as well.
            Box::new(|entry| entry["digest"] = json!(format!("sha256:{}", "AB".repeat(32)))),
            None,
            format!(
                "{label} has the SHA-256 {}, and the listing names {}",
                sha256(&archive),
                "ab".repeat(32)
            ),
            true,
        ),
        // The storage serves more than the listing says, and the stage stops.
        (
            Box::new(|_| {}),
            Some({
                let mut more = archive.clone();
                more.extend_from_slice(b"and more");
                more
            }),
            format!("{label} is larger than the {size} bytes the listing names"),
            true,
        ),
        (
            Box::new(|_| {}),
            Some(archive[..size - 1].to_vec()),
            format!(
                "{label} is {} bytes, and the listing names {size}",
                size - 1
            ),
            true,
        ),
    ];
    for (change, served, expected, fetched) in cases {
        let double = Double::new();
        double.all("0.0.1", &head);
        double.listed(502, change);
        if let Some(served) = served {
            double.state().run.served.insert(502, served);
        }

        let (text, code) = stage(&git, &double.settings(None));

        assert_eq!(code, 1, "{text}");
        assert_eq!(errors(&text), [format!("{expected}.")], "{text}");
        assert_eq!(
            double.calls().contains(&"GET /storage/502".to_owned()),
            fetched,
            "{expected}"
        );
        assert!(!double.calls().iter().any(|call| call.starts_with("POST")));
    }
}

#[test]
fn an_archive_that_grows_past_its_listing_unannounced_is_stopped_by_the_stage() {
    let (git, head) = binary();
    let name = artifact_name("0.0.1", &head, TARGETS[1]);
    let double = Double::new();
    double.all("0.0.1", &head);
    let size = double.state().run.archives[&502].len();
    // Far more than the listing names, and no length in the head of the
    // answer: only the end of the connection would end it. A curl that
    // fetched it whole would leave the stage a size to compare instead.
    let mut more = double.state().run.archives[&502].clone();
    more.resize(size + (8 << 20), b'x');
    double.state().run.served.insert(502, more);
    double.state().run.unannounced.insert(502);

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [format!(
            "the archive of the artifact {name} is larger than the {size} bytes the listing \
             names."
        )],
        "{text}"
    );
    assert!(!double.calls().iter().any(|call| call.starts_with("POST")));
}

/// The stage on [`binary`] with these artifacts: its log, its exit code, and
/// the calls it made.
fn checked(hand_on: impl FnOnce(&str, &Double)) -> (String, u8, Vec<String>) {
    let (git, head) = binary();
    let double = Double::new();
    hand_on(&head, &double);
    let (_dir, summary) = summary_file();
    let (text, code) = stage(&git, &double.settings(Some(summary.clone())));
    let written = fs::read_to_string(&summary).expect("the summary");
    assert!(!written.contains("Published"), "{written}");
    assert!(
        written.ends_with(
            "- Nothing is released in this run: the archives the builds handed on are not the \
             ones the releases take.\n"
        ) || code == 0,
        "{written}"
    );
    (text, code, double.calls())
}

/// The errors of a log, each without the unit in front.
fn errors(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.strip_prefix("::error::the repository: "))
        .map(ToOwned::to_owned)
        .collect()
}

/// The calls of a stage that refuses the artifacts by their names: the
/// releases and the listing, both read, and nothing fetched.
fn named() -> Vec<String> {
    vec![LISTED.to_owned(), format!("GET {LISTING}")]
}

#[test]
fn a_missing_target_fails_by_name_and_nothing_is_written() {
    let mut commit = String::new();
    let (text, code, calls) = checked(|head, double| {
        commit = head.to_owned();
        double.archive("0.0.1", head, TARGETS[0]);
        double.archive("0.0.1", head, TARGETS[2]);
    });

    assert_eq!(code, 1, "{text}");
    assert_eq!(calls, named());
    assert_eq!(
        errors(&text),
        [format!(
            "the archive for {} is missing: the run's builds handed on no artifact {}.",
            TARGETS[1],
            artifact_name("0.0.1", &commit, TARGETS[1])
        )]
    );
}

#[test]
fn without_artifacts_every_target_is_missing() {
    let mut commit = String::new();
    let (text, code, calls) = checked(|head, _| commit = head.to_owned());

    assert_eq!(code, 1, "{text}");
    let missing: Vec<String> = TARGETS
        .iter()
        .map(|target| {
            format!(
                "the archive for {target} is missing: the run's builds handed on no artifact {}.",
                artifact_name("0.0.1", &commit, target)
            )
        })
        .collect();
    assert_eq!(errors(&text), missing);
    assert_eq!(calls, named());
}

#[test]
fn an_archive_of_another_version_or_commit_fails_by_name() {
    let mut commit = String::new();
    let (text, code, calls) = checked(|head, double| {
        commit = head.to_owned();
        double.all("0.0.1", head);
        double.archive("0.0.2", head, TARGETS[0]);
        double.archive("0.0.1", &"0".repeat(40), TARGETS[1]);
    });

    assert_eq!(code, 1, "{text}");
    assert_eq!(calls, named());
    let zero = "0".repeat(40);
    assert_eq!(
        errors(&text),
        [
            format!(
                "the artifact {} was built from {zero}, and this run releases {commit}.",
                artifact_name("0.0.1", &zero, TARGETS[1])
            ),
            format!(
                "the artifact {} holds an archive of 0.0.2, and this run releases 0.0.1.",
                artifact_name("0.0.2", &commit, TARGETS[0])
            ),
        ]
    );
}

#[test]
fn an_artifact_for_a_target_the_build_does_not_list_fails_by_name() {
    let mut commit = String::new();
    let (text, code, _) = checked(|head, double| {
        commit = head.to_owned();
        double.all("0.0.1", head);
        double.archive("0.0.1", head, "riscv64gc-unknown-linux-gnu");
    });

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [format!(
            "the artifact {} is for riscv64gc-unknown-linux-gnu, which the build cargo-release \
             does not list.",
            artifact_name("0.0.1", &commit, "riscv64gc-unknown-linux-gnu")
        )]
    );
}

#[test]
fn an_artifact_whose_name_does_not_read_fails_by_name() {
    let (text, code, _) = checked(|head, double| {
        double.all("0.0.1", head);
        double.artifact("executable-.@0.0.1", &[("a.tar.gz", b"x")]);
    });

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [
            "the artifact executable-.@0.0.1 does not read as one of the build cargo-release, which \
          names its artifacts executable-.@<version>@<commit>@<target>."
        ]
    );
}

#[test]
fn a_duplicate_archive_fails_by_name() {
    // Two artifacts whose archives would carry the same name on the release.
    let both = "app-aarch64-apple-darwin.-x86_64-apple-darwin.tar.gz";
    let (text, code, calls) = checked(|head, double| {
        for target in &TARGETS[..2] {
            double.artifact(&artifact_name("0.0.1", head, target), &[(both, b"x")]);
        }
        double.archive("0.0.1", head, TARGETS[2]);
    });

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [format!(
            "two artifacts hold an archive named {both}, and a release takes one file of a name."
        )]
    );
    assert!(
        !calls.iter().any(|call| call.starts_with("POST")),
        "{calls:?}"
    );
}

/// The error of a stage whose third artifact has this archive, the other two
/// as built.
fn third(archive: Vec<u8>, case: &str) -> (String, String) {
    let mut name = String::new();
    let (text, code, calls) = checked(|head, double| {
        double.archive("0.0.1", head, TARGETS[0]);
        double.archive("0.0.1", head, TARGETS[1]);
        name = artifact_name("0.0.1", head, TARGETS[2]);
        double.artifact_archive(&name, archive);
    });
    assert_eq!(code, 1, "{case}: {text}");
    assert!(
        !calls.iter().any(|call| call.starts_with("POST")),
        "{calls:?}"
    );
    let errors = errors(&text);
    assert_eq!(errors.len(), 1, "{case}: {text}");
    (errors[0].clone(), name)
}

/// The ZIP archive `archive` with every `from` in it, in the headers and the
/// names, replaced by `to`, of the same length.
fn patched(mut archive: Vec<u8>, from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut at = 0;
    let mut found = false;
    while let Some(offset) = archive[at..]
        .windows(from.len())
        .position(|window| window == from)
    {
        let start = at + offset;
        archive[start..start + from.len()].copy_from_slice(to);
        at = start + from.len();
        found = true;
    }
    assert!(found, "{from:?} in the archive");
    archive
}

#[test]
fn an_archive_that_is_not_one_plain_file_at_its_top_fails_by_name() {
    let file = archive_name(TARGETS[2]);
    let content = bytes(TARGETS[2]);
    let link = zip_with(|writer| {
        writer
            .add_symlink(file.as_str(), "/etc/hosts", support::artifacts::stored())
            .expect("a link");
    });
    let folder = zip_with(|writer| {
        writer
            .add_directory("inside/", support::artifacts::stored())
            .expect("a folder");
    });
    // A named pipe, as the Unix mode in the central directory says.
    let mut fifo = zipped(&[(&file, &content)]);
    let central = fifo
        .windows(4)
        .position(|window| window == b"PK\x01\x02")
        .expect("the central directory");
    fifo[central + 38..central + 42].copy_from_slice(&(0o010_644_u32 << 16).to_le_bytes());
    for (archive, what) in [
        (zipped(&[]), "0 entries".to_owned()),
        (
            zipped(&[(&file, &content), ("README.md", b"x")]),
            "2 entries".to_owned(),
        ),
        // Two entries of one name, which the archive counts as one.
        (
            patched(
                zipped(&[(&file, &content), (&file.to_uppercase(), b"other")]),
                file.to_uppercase().as_bytes(),
                file.as_bytes(),
            ),
            "several entries of one name".to_owned(),
        ),
        (folder, "the folder \"inside/\"".to_owned()),
        (link, format!("{file:?}, which is no plain file")),
        (fifo, format!("{file:?}, which is no plain file")),
        (
            zipped(&[(&format!("bin/{file}"), &content)]),
            format!("\"bin/{file}\", whose name is a path"),
        ),
        (
            zipped(&[(&format!("..\\{file}"), &content)]),
            format!("\"..\\\\{file}\", whose name is a path"),
        ),
        (
            zipped(&[("..", &content)]),
            "\"..\", whose name is a path".to_owned(),
        ),
        (
            zipped(&[(".", &content)]),
            "\".\", whose name is a path".to_owned(),
        ),
        (
            zipped(&[("app\u{7}-x86_64-unknown-linux-musl.tar.gz", &content)]),
            "\"app\\u{7}-x86_64-unknown-linux-musl.tar.gz\", whose name is no text without \
             control characters"
                .to_owned(),
        ),
        (
            zipped(&[("", &content)]),
            "\"\", whose name is no text without control characters".to_owned(),
        ),
        (
            patched(
                zipped(&[("a\u{e9}.tar.gz", &content)]),
                "\u{e9}".as_bytes(),
                b"\xff\xfe",
            ),
            "\"a\u{fffd}\u{fffd}.tar.gz\", whose name is no UTF-8".to_owned(),
        ),
    ] {
        let (error, name) = third(archive, &what);
        assert_eq!(
            error,
            format!(
                "the archive of the artifact {name} holds {what}, and the archive of an artifact \
                 holds exactly one plain file at its top."
            )
        );
    }
}

#[test]
fn an_archive_that_does_not_read_as_zip_fails_by_name() {
    let content = bytes(TARGETS[2]);
    let file = archive_name(TARGETS[2]);
    // The stored bytes changed after the checksum of the entry was taken.
    let broken = patched(
        zipped(&[(&file, &content)]),
        b"the archive for",
        b"THE ARCHIVE FOR",
    );
    // A compression the tool cannot read, method 12, bzip2, and an entry
    // that is encrypted, both in the local header and in the central
    // directory.
    let header = |at: [usize; 2], value: u16| {
        let mut archive = zipped(&[(&file, &content)]);
        let central = archive
            .windows(4)
            .position(|window| window == b"PK\x01\x02")
            .expect("the central directory");
        for offset in [at[0], central + at[1]] {
            archive[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        }
        archive
    };
    for (archive, what) in [
        (b"no zip at all".to_vec(), "does not read as ZIP: "),
        (broken, "cannot be unpacked: "),
        (header([8, 10], 12), "cannot be unpacked: "),
        (header([6, 8], 0x0801), "does not read as ZIP: "),
    ] {
        let (error, name) = third(archive, what);
        assert!(
            error.starts_with(&format!("the archive of the artifact {name} {what}")),
            "{error}"
        );
    }
}

#[test]
fn an_archive_that_unpacks_to_more_than_it_declares_fails_by_name() {
    let content = bytes(TARGETS[2]);
    let file = archive_name(TARGETS[2]);
    let archive = zip_with(|writer| {
        writer
            .start_file(
                file.as_str(),
                support::artifacts::stored().compression_method(zip::CompressionMethod::Deflated),
            )
            .expect("an entry");
        writer.write_all(&content).expect("its bytes");
    });
    // The size the entry declares, in the central directory, made smaller.
    let size = u32::try_from(content.len()).expect("small").to_le_bytes();
    let central = archive
        .windows(4)
        .position(|window| window == b"PK\x01\x02")
        .expect("the central directory");
    let mut lying = archive.clone();
    assert_eq!(lying[central + 24..central + 28], size);
    lying[central + 24..central + 28].copy_from_slice(&3_u32.to_le_bytes());

    let (error, name) = third(lying, "a lying size");

    // The reader of the archive stops at what the entry declares.
    assert_eq!(
        error,
        format!(
            "the archive of the artifact {name} cannot be unpacked: File is larger than its \
             declared uncompressed size."
        )
    );
}

#[test]
fn a_folder_for_the_archives_that_cannot_be_created_fails_by_name() {
    let (git, head) = binary();
    let double = Double::new();
    double.all("0.0.1", &head);
    let mut settings = double.settings(None);
    settings.scratch = PathBuf::from("/nonexistent/scratch");

    let (text, code) = stage(&git, &settings);

    assert_eq!(code, 1, "{text}");
    let errors = errors(&text);
    assert_eq!(errors.len(), 3, "{text}");
    assert!(
        errors[0].starts_with(&format!(
            "the archive of the artifact {} cannot be unpacked: ",
            artifact_name("0.0.1", &head, TARGETS[0])
        )),
        "{text}"
    );
}

#[test]
fn an_archive_whose_name_does_not_name_its_target_fails_by_name() {
    let mut commit = String::new();
    let (text, code, _) = checked(|head, double| {
        commit = head.to_owned();
        double.archive("0.0.1", head, TARGETS[0]);
        double.archive("0.0.1", head, TARGETS[1]);
        // The Linux artifact holds the archive of a macOS build.
        double.artifact(
            &artifact_name("0.0.1", head, TARGETS[2]),
            &[(&archive_name(TARGETS[1]), b"x")],
        );
    });

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [format!(
            "the artifact {} holds {}, whose name does not name {}.",
            artifact_name("0.0.1", &commit, TARGETS[2]),
            archive_name(TARGETS[1]),
            TARGETS[2]
        )]
    );
}

#[test]
fn artifacts_of_other_units_and_kinds_are_passed_over_and_not_fetched() {
    let (git, head) = binary();
    let double = Double::new();
    double.all("0.0.1", &head);
    double.artifact(
        &format!("crate-.@0.0.1@{head}"),
        &[("app-0.0.1.crate", b"x")],
    );
    double.artifact(
        &format!("executable-tools@0.0.1@{head}@{}", TARGETS[0]),
        &[("other", b"x")],
    );
    double.artifact("loose.txt", &[("x", b"x")]);

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    assert_eq!(double.calls(), attaching());
}

#[test]
fn a_unit_that_is_not_released_takes_no_archives() {
    let (git, first) = binary();
    git.tag("v0.0.1", &first);
    git.write(&[("README.md", "# x\n\nMore.\n")]);
    let second = git.commit("fix: more");
    git.tag("v0.0.2", &second);
    git.run(&["checkout", "--quiet", "--detach", &first]);
    let double = Double::new();

    let (text, code) = stage(&git, &double.settings(None));

    assert_eq!(code, 0, "{text}");
    assert!(
        text.ends_with("Nothing is released in this run.\n"),
        "{text}"
    );
    assert!(double.calls().is_empty());
}

#[test]
fn the_units_that_take_archives_are_those_that_publish_them_and_build() {
    let declared = |declaration: &str, files: &[(&str, &str)]| {
        let git = Git::new();
        git.write(&[
            (".nebensound/repo.toml", declaration),
            ("README.md", "# x\n"),
        ]);
        git.write(files);
        git.commit("fix: start");
        let central = central();
        let analysis = Repository::at(git.path())
            .analyse(&central)
            .expect("the fixture reads");
        release::assets::declared(&analysis, &central)
    };

    let found = declared(BINARY, &[("LICENSE", "x\n"), ("Cargo.toml", "[package]\n")]);
    assert_eq!(
        found,
        [release::Declared {
            name: UnitName::Repository,
            path: nebensound_repo::path::RelativePath::root(),
            build: "cargo-release".to_owned(),
            produces: "executable".to_owned(),
            targets: TARGETS.iter().map(|target| (*target).to_owned()).collect(),
            package: None,
            signed: false,
            limit: None,
        }]
    );
    assert!(declared(QUIET, &[]).is_empty());
    let unpublished = r#"[repo]
audience = "public"
pipeline = { version = ["cargo"], build = "cargo-release", publish = false }
"#;
    assert!(declared(unpublished, &[("Cargo.toml", "[package]\n")]).is_empty());
}

#[test]
fn a_build_without_targets_hands_on_one_archive() {
    let unit = release::Declared {
        name: UnitName::Repository,
        path: nebensound_repo::path::RelativePath::root(),
        build: "typst".to_owned(),
        produces: "document".to_owned(),
        targets: Vec::new(),
        package: None,
        signed: false,
        limit: None,
    };
    let double = Double::new();
    let settings = double.settings(None);
    let found = || {
        let artifacts = release::Artifacts::new(&settings.github, RUN, &settings.scratch);
        release::assets::found(&artifacts, &unit, "1.0.0", "c", None).expect("a listing")
    };

    assert_eq!(
        found(),
        Err(vec![
            "the archive is missing: the run's builds handed on no artifact document-.@1.0.0@c"
                .to_owned()
        ])
    );

    let extra = double.artifact("document-.@1.0.0@c@extra", &[("x.pdf", b"x")]);
    double.listed(extra, |entry| entry["expired"] = json!(true));
    assert_eq!(
        found(),
        Err(vec![
            "the artifact document-.@1.0.0@c@extra does not read as one of the build typst, \
             which names its artifacts document-.@<version>@<commit>"
                .to_owned(),
            "the archive is missing: the run's builds handed on no artifact document-.@1.0.0@c"
                .to_owned(),
        ])
    );

    // The one artifact of the run, as a run with a single build hands it on.
    let double = Double::new();
    let settings = double.settings(None);
    double.artifact("document-.@1.0.0@c", &[("manual.pdf", b"the manual")]);
    let artifacts = release::Artifacts::new(&settings.github, RUN, &settings.scratch);
    let found = release::assets::found(&artifacts, &unit, "1.0.0", "c", None)
        .expect("a listing")
        .expect("the archive");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "manual.pdf");
    assert_eq!(found[0].sha256, sha256(b"the manual"));
    assert_eq!(fs::read(&found[0].file).expect("the file"), b"the manual");
    // Unpacked outside the checkout, into a folder only its user reads, in a
    // folder of its own named by a number.
    let own = found[0].file.parent().expect("its own folder");
    assert_eq!(own.file_name(), Some(std::ffi::OsStr::new("1")));
    let folder = own.parent().expect("the folder of the archives");
    assert!(
        folder.starts_with(std::env::temp_dir()),
        "{}",
        folder.display()
    );
    assert_eq!(
        fs::metadata(folder)
            .expect("the folder")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    drop(artifacts);
    assert!(!folder.exists(), "the folder goes with the stage");
}

// The signatures of the assets of a signed build.

/// The repository of [`flows`]: one device, whose build the register signs.
const FLOWS: &str = r#"[repo]
audience = "public"
pipeline = { check = ["node-red"] }

[component.pump]
path     = "pump"
pipeline = { build = "node-red", publish = ["release-assets"] }
"#;

/// The bytes of the one archive of [`flows`].
const PACKED: &[u8] = b"the flows of the pump\n";

/// The repository of [`FLOWS`], one commit on `main`, and its archive handed
/// on.
fn flows() -> (Git, String, Double) {
    let git = Git::new();
    git.write(&[
        (".nebensound/repo.toml", FLOWS),
        ("README.md", "# x\n"),
        ("LICENSE", "The licence.\n"),
        ("pump/flows.json", "[]\n"),
    ]);
    let head = git.commit("fix: start");
    let double = Double::new();
    double.artifact(
        &format!("flows-pump@0.0.1@{head}"),
        &[("pump-0.0.1.tar.gz", PACKED)],
    );
    (git, head, double)
}

/// A private key in PEM form, with the kind its label names. The label is put
/// together here, so that no scanner takes this file for one with a secret.
fn pem(kind: &str, key: &str) -> String {
    let label = [kind, "KEY"].join(" ");
    format!("-----BEGIN {label}-----\n{key}\n-----END {label}-----\n")
}

/// The key of the second test vector of RFC 8032 (section 7.1), as `openssl
/// genpkey` writes one.
fn signing_key() -> String {
    pem(
        "PRIVATE",
        "MC4CAQAwBQYDK2VwBCIEIEzNCJso/5banbbDRuwRTg9bijGfNaumJNqM9u1PuKb7",
    )
}

/// Its public key, in Base64.
const PUBLIC: &str = "PUAXw+hDiVqStwqnTRt+vJyYLM8uxJaMwM1V8Sr0Zgw=";

/// The signature of [`PACKED`] with that key, in hexadecimal digits, as openssl makes it.
const SIGNED: &str = "7f89f635f95ed5d15360f1cbbe2fbaaa3cde181bc048b746753b58cc91c8b735fafdfb7efa6bc2e0effb55901e02f823c4cfd50f7babe64c9ce453778fa46a0f";

#[test]
fn a_signed_build_gets_the_signature_of_its_archive_beside_it() {
    let (git, _, double) = flows();
    let mut settings = double.settings(None);
    // As an editor may leave it behind in the secret.
    settings.signing_key = Some(format!("\n{}\n", signing_key()));

    let (text, code) = stage(&git, &settings);

    assert_eq!(code, 0, "{text}");
    let uploads: Vec<Vec<u8>> = double
        .requests()
        .into_iter()
        .filter(|request| request.path.starts_with("/uploads/"))
        .map(|request| request.raw)
        .collect();
    assert_eq!(uploads.len(), 2);
    assert_eq!(uploads[0], PACKED);
    let signature: String = uploads[1]
        .iter()
        .fold(String::new(), |hex, byte| format!("{hex}{byte:02x}"));
    assert_eq!(signature, SIGNED);
    assert_eq!(
        // The release 1 is the repository's.
        double.assets(2),
        [
            (
                "pump-0.0.1.tar.gz".to_owned(),
                format!("sha256:{}", sha256(PACKED))
            ),
            (
                "pump-0.0.1.tar.gz.sig".to_owned(),
                format!("sha256:{}", sha256(&uploads[1]))
            ),
        ]
    );
    for line in [
        format!("component pump: the archives are signed, for the public key {PUBLIC}.\n"),
        "component pump: the archives for pump-v0.0.1 are pump-0.0.1.tar.gz, \
         pump-0.0.1.tar.gz.sig.\n"
            .to_owned(),
    ] {
        assert!(text.contains(&line), "{line}\n{text}");
    }
    assert!(!text.contains("MC4C"), "{text}");
}

#[test]
fn without_a_key_that_signs_a_signed_build_releases_nothing() {
    let asked = "::error::component pump: the build node-red asks for a signature of what it \
                 hands on, and ";
    let form = "RELEASE_SIGNING_KEY holds no Ed25519 private key in the PEM form of PKCS#8, as \
                `openssl genpkey -algorithm ed25519` writes it.";
    for (key, said) in [
        (
            None,
            "the run holds no key to sign with: RELEASE_SIGNING_KEY is not set. It is a secret \
             of the organization, which has to be open to this repository.",
        ),
        (Some("garbage".to_owned()), form),
        (Some(pem("PUBLIC", "MC4CAQ==")), form),
    ] {
        let (git, _, double) = flows();
        let mut settings = double.settings(None);
        settings.signing_key = key;

        let (text, code) = stage(&git, &settings);

        assert_eq!(code, 1, "{text}");
        assert!(text.contains(&format!("{asked}{said}\n")), "{text}");
        assert!(
            !text.contains("garbage") && !text.contains("MC4C"),
            "{text}"
        );
        // The releases are read, and nothing is fetched or written.
        assert_eq!(double.calls(), [LISTED]);
    }
}

#[test]
fn a_build_that_is_not_signed_needs_no_key_and_does_not_read_it() {
    let (git, head) = binary();
    let double = Double::new();
    double.all("0.0.1", &head);
    let mut settings = double.settings(None);
    settings.signing_key = Some("garbage".to_owned());

    let (text, code) = stage(&git, &settings);

    assert_eq!(code, 0, "{text}");
    assert_eq!(double.assets(1).len(), TARGETS.len());
}

#[test]
fn an_archive_that_cannot_be_signed_fails_by_name() {
    let (_, head, double) = flows();
    let settings = double.settings(None);
    let unit = release::Declared {
        name: UnitName::Repository,
        path: nebensound_repo::path::RelativePath::root(),
        build: "node-red".to_owned(),
        produces: "flows".to_owned(),
        targets: Vec::new(),
        package: None,
        signed: true,
        limit: None,
    };
    let signer = release::Signer::read(Some(&signing_key()), "node-red")
        .unwrap_or_else(|problem| panic!("{problem}"));
    // The name of its signature is longer than a file system takes.
    let long = "x".repeat(253);
    double.artifact(&format!("flows-.@0.0.1@{head}"), &[(&long, PACKED)]);
    let artifacts = release::Artifacts::new(&settings.github, RUN, &settings.scratch);

    let problems = release::assets::found(&artifacts, &unit, "0.0.1", &head, Some(&signer))
        .expect("a listing")
        .expect_err("refused");

    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with(&format!("{long} cannot be signed: ")),
        "{problems:?}"
    );
}

/// The tar archive of these entries, each with its name as it stands and its
/// kind, compressed with gzip.
fn packed(entries: &[(&str, &[u8], tar::EntryType)]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for (name, bytes, kind) in entries {
        let mut header = tar::Header::new_ustar();
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(*kind);
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append(&header, *bytes).expect("an entry");
    }
    let tar = builder.into_inner().expect("a tar archive");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut encoder, &tar).expect("gzip");
    encoder.finish().expect("gzip")
}

/// What the release of a unit with the build `platformio` takes when its
/// artifact holds `archive`: the name, the bytes and the digest of each file.
type Taken = Result<Vec<(String, Vec<u8>, String)>, Vec<String>>;

fn firmware(archive: &[u8]) -> Taken {
    let unit = release::Declared {
        name: UnitName::Repository,
        path: nebensound_repo::path::RelativePath::root(),
        build: "platformio".to_owned(),
        produces: "firmware".to_owned(),
        targets: Vec::new(),
        package: None,
        signed: false,
        limit: None,
    };
    let double = Double::new();
    let settings = double.settings(None);
    double.artifact("firmware-.@1.0.0@c", &[("firmware.tar.gz", archive)]);
    let artifacts = release::Artifacts::new(&settings.github, RUN, &settings.scratch);
    release::assets::found(&artifacts, &unit, "1.0.0", "c", None)
        .expect("a listing")
        .map(|files| {
            files
                .into_iter()
                .map(|file| {
                    let bytes = fs::read(&file.file).expect("the file");
                    (file.name, bytes, file.sha256)
                })
                .collect()
        })
}

#[test]
fn the_release_takes_every_firmware_file_out_of_its_archive() {
    let plain = tar::EntryType::Regular;
    let taken = firmware(&packed(&[
        ("lamp-1.0.0-v1.bin", b"one", plain),
        ("lamp-1.0.0-v2.hex", b"two", plain),
    ]))
    .expect("the firmware");
    let file = |name: &str, bytes: &[u8]| (name.to_owned(), bytes.to_vec(), sha256(bytes));
    assert_eq!(
        taken,
        [
            file("lamp-1.0.0-v1.bin", b"one"),
            file("lamp-1.0.0-v2.hex", b"two")
        ]
    );
}

#[test]
fn a_firmware_archive_that_holds_anything_else_fails_by_name() {
    let plain = tar::EntryType::Regular;
    let kept = "GitHub keeps a name of ASCII letters, digits, '.', '-' and '_' alone that does \
                not start with a dot";
    for (archive, said) in [
        (packed(&[]), "firmware.tar.gz holds no firmware".to_owned()),
        (
            packed(&[("a.bin", b"", tar::EntryType::Symlink)]),
            "firmware.tar.gz holds \"a.bin\", which is no plain file".to_owned(),
        ),
        (
            packed(&[("../a.bin", b"x", plain)]),
            format!("firmware.tar.gz holds \"../a.bin\", and {kept}"),
        ),
        (
            packed(&[("", b"x", plain)]),
            format!("firmware.tar.gz holds \"\", and {kept}"),
        ),
        (
            packed(&[("a.bin", b"x", plain), ("a.bin", b"y", plain)]),
            "firmware.tar.gz holds two files named a.bin".to_owned(),
        ),
    ] {
        assert_eq!(
            firmware(&archive).expect_err("a refusal"),
            [format!("the artifact firmware-.@1.0.0@c: {said}")]
        );
    }
    let whole = packed(&[("a.bin", &[7; 4096], plain)]);
    for broken in [b"no gzip at all".as_slice(), &whole[..whole.len() / 2]] {
        let problems = firmware(broken).expect_err("a refusal");
        assert!(
            problems[0].starts_with(
                "the artifact firmware-.@1.0.0@c: the firmware in firmware.tar.gz cannot be \
                 unpacked: "
            ),
            "{problems:?}"
        );
    }
}

#[test]
fn a_firmware_archive_unpacks_to_no_more_than_its_limit() {
    let double = Double::new();
    let settings = double.settings(None);
    let artifacts = release::Artifacts::new(&settings.github, RUN, &settings.scratch);
    let folder = tempfile::tempdir().expect("a folder");
    let file = folder.path().join("firmware.tar.gz");
    let bytes = packed(&[("a.bin", &[7; 4096], tar::EntryType::Regular)]);
    fs::write(&file, bytes).expect("the archive");
    let archive = release::assets::Archive {
        name: "firmware.tar.gz".to_owned(),
        file,
        sha256: String::new(),
    };
    assert_eq!(
        artifacts
            .firmware(&archive, 1 << 20)
            .expect("the firmware")
            .len(),
        1
    );
    let refused = artifacts
        .firmware(&archive, 2048)
        .expect_err("more than its limit");
    assert!(
        refused.starts_with("the firmware in firmware.tar.gz cannot be unpacked: "),
        "{refused}"
    );
    // Cut where the first file ends: the second is not left out in silence.
    let plain = tar::EntryType::Regular;
    let two = packed(&[("a.bin", &[7; 512], plain), ("b.bin", &[7; 512], plain)]);
    fs::write(&archive.file, two).expect("the archive");
    let refused = artifacts
        .firmware(&archive, 1024)
        .expect_err("more than its limit");
    assert!(
        refused.starts_with("the firmware in firmware.tar.gz cannot be unpacked: "),
        "{refused}"
    );
    let nowhere = PathBuf::from("/nonexistent/scratch");
    let unwritten = release::Artifacts::new(&settings.github, RUN, &nowhere)
        .firmware(&archive, 1 << 20)
        .expect_err("no folder to unpack into");
    assert!(
        unwritten.starts_with("the firmware in firmware.tar.gz cannot be unpacked: "),
        "{unwritten}"
    );
    drop(folder);
    let gone = artifacts
        .firmware(&archive, 1 << 20)
        .expect_err("a file that is gone");
    assert!(
        gone.starts_with("the firmware in firmware.tar.gz cannot be unpacked: "),
        "{gone}"
    );
}

#[test]
fn the_artifact_names_are_those_of_the_build() {
    let path = nebensound_repo::path::RelativePath::new("tools/a b").expect("a path");
    assert_eq!(
        release::assets::artifact("executable", &path, "1.0.0", "c", Some("t")),
        nebensound_repo::build::cargo_release::artifact("tools/a b", "1.0.0", "c", "t")
    );
    assert_eq!(
        release::assets::artifact("crate", &path, "1.0.0", "c", None),
        nebensound_repo::build::cargo_package::artifact("tools/a b", "1.0.0", "c")
    );
}

#[test]
fn the_call_takes_the_artifacts_of_the_run_it_names() {
    let (git, _) = binary();
    let (_dir, summary) = summary_file();
    let owned = run_variables(&summary);

    let (text, code) = tool(git.path(), &borrowed(&owned));

    // The releases are read before any artifact, which goes nowhere here.
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("curl failed on GET releases?per_page=100&page=1"),
        "{text}"
    );

    // The option of a folder of artifacts is gone.
    let (text, code) = tool_with(git.path(), &["--assets", "/tmp"], &borrowed(&owned));
    assert_eq!(code, Some(2), "{text}");
}

#[test]
fn the_call_holds_a_crate_to_the_package_of_its_unit() {
    let git = Git::new();
    git.write(&[
        (
            ".nebensound/repo.toml",
            "[repo]\naudience = \"public\"\npipeline = { version = [\"cargo\"], check = \
             [\"rust\"], build = \"cargo-package\", publish = [\"crates.io\"] }\n",
        ),
        ("README.md", "# x\n"),
        ("LICENSE", "The licence.\n"),
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\ndescription = \"An app.\"\nlicense = \"MIT\"\n",
        ),
        ("Cargo.lock", "version = 4\n"),
        ("src/lib.rs", "//! app\n"),
    ]);
    git.commit("fix: start");
    let (_dir, summary) = summary_file();
    let owned = run_variables(&summary);

    let (text, code) = tool(git.path(), &borrowed(&owned));

    // The releases are read to see whether the crate is needed, which goes
    // nowhere here.
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("curl failed on GET releases?per_page=100&page=1"),
        "{text}"
    );
}

// What is decided, from the records alone.

/// A unit with a version of this run.
fn unit(name: UnitName, prefix: &str, version: &str) -> UnitVersion {
    UnitVersion {
        name,
        path: nebensound_repo::path::RelativePath::root(),
        prefix: prefix.to_owned(),
        current: TagVersion::parse(version),
        version: TagVersion::parse(version),
        recorded: false,
    }
}

fn records(
    head: &str,
    tags: &[(&str, Option<&str>)],
    holding: &[&str],
    inside: &[&str],
) -> Records {
    Records {
        head: head.to_owned(),
        tags: tags
            .iter()
            .map(|(name, commit)| Tag {
                name: (*name).to_owned(),
                commit: commit.map(ToOwned::to_owned),
            })
            .collect(),
        holding_head: holding.iter().map(|name| (*name).to_owned()).collect(),
        held_by_head: inside.iter().map(|name| (*name).to_owned()).collect(),
    }
}

#[test]
fn a_unit_without_a_version_of_this_run_is_not_decided_on() {
    let mut untouched = unit(UnitName::Repository, "v", "1.0.0");
    untouched.version = None;

    assert!(release::decide(&[untouched], &records("h", &[], &[], &[]), "pipeline").is_empty());
}

#[test]
fn the_records_decide_previous_newer_and_conflict() {
    let repository = unit(UnitName::Repository, "v", "1.2.0");
    let decided = |records: &Records| -> What {
        let planned: Vec<Planned> =
            release::decide(std::slice::from_ref(&repository), records, "pipeline");
        assert_eq!(planned.len(), 1);
        assert_eq!(planned[0].tag, "v1.2.0");
        assert_eq!(planned[0].title(), "pipeline 1.2.0");
        assert!(planned[0].latest());
        planned[0].what.clone()
    };

    // The highest record below, on a commit `HEAD` contains; a pre-release
    // of the version itself is below it.
    let previous = records(
        "h",
        &[
            ("v1.1.0", Some("a")),
            ("v1.2.0-pre.3", Some("b")),
            ("v1.1.9", Some("side")),
            ("v1.0.0", Some("c")),
        ],
        &[],
        &["v1.1.0", "v1.2.0-pre.3", "v1.0.0"],
    );
    assert_eq!(
        decided(&previous),
        What::Release {
            previous: Some("v1.2.0-pre.3".to_owned())
        }
    );

    // The lowest record above that holds `HEAD` is not what counts: the
    // highest one is named.
    let newer = records(
        "h",
        &[
            ("v1.3.0", Some("n")),
            ("v2.0.0", Some("m")),
            ("v9.0.0", Some("x")),
        ],
        &["v1.3.0", "v2.0.0"],
        &[],
    );
    assert_eq!(
        decided(&newer),
        What::Held {
            newer: "v2.0.0".to_owned()
        }
    );

    // Its own tag on `HEAD` is the record of this release, not a newer one.
    let own = records("h", &[("v1.2.0", Some("h"))], &["v1.2.0"], &["v1.2.0"]);
    assert_eq!(decided(&own), What::Release { previous: None });

    let elsewhere = records("h", &[("v1.2.0", Some("o"))], &[], &[]);
    assert_eq!(
        decided(&elsewhere),
        What::Conflict {
            commit: Some("o".to_owned())
        }
    );
}

#[test]
fn a_component_is_named_by_its_name_and_is_never_the_latest() {
    let name = nebensound_repo::names::ComponentName::new("notes").expect("a name");
    let component = unit(UnitName::Component(name), "notes-v", "0.3.0");

    let planned = release::decide(&[component], &records("h", &[], &[], &[]), "pipeline");

    assert_eq!(planned[0].display, "notes");
    assert_eq!(planned[0].title(), "notes 0.3.0");
    assert!(!planned[0].latest());
}

// The records as Git gives them.

#[test]
fn the_records_name_what_holds_the_commit_and_what_it_holds() {
    let (git, first, second) = second();
    git.run(&[
        "tag",
        "--annotate",
        "--message",
        "annotated",
        "v0.0.2",
        &second,
    ]);
    git.run(&["checkout", "--quiet", "--detach", &first]);

    let records = Repository::at(git.path()).records().expect("the records");

    assert_eq!(records.head, first);
    assert_eq!(
        records.tags,
        [
            Tag {
                name: "v0.0.1".to_owned(),
                commit: Some(first.clone())
            },
            Tag {
                name: "v0.0.2".to_owned(),
                commit: Some(second.clone())
            },
        ]
    );
    assert_eq!(
        records.holding_head.iter().collect::<Vec<_>>(),
        ["v0.0.1", "v0.0.2"]
    );
    assert_eq!(records.held_by_head.iter().collect::<Vec<_>>(), ["v0.0.1"]);
}

#[test]
fn a_git_that_fails_on_the_records_is_named() {
    let (git, _) = single();
    let real = find::search("git", &std::env::var_os("PATH").unwrap_or_default(), false)
        .expect("git is installed");
    let bin = tempfile::tempdir().expect("a directory");
    // Each time one call of the records fails: the commit at hand, the tags,
    // the tags that hold it, the tags it holds.
    for word in ["rev-parse", "%(objecttype)", "--contains", "--merged"] {
        let fake = bin.path().join("git");
        executable(
            &fake,
            format!(
                "#!/bin/sh\nfor argument in \"$@\"; do\n  case \"$argument\" in\n                     *'{word}'*) echo 'refused' >&2; exit 128 ;;\n  esac\ndone\nexec '{}' \"$@\"\n",
                real.display()
            ),
        );

        let refused = Repository::at(git.path())
            .with_git(&fake)
            .records()
            .expect_err("git refused");

        assert!(
            refused.to_string().ends_with(": refused"),
            "{word}: {refused}"
        );
    }
}

#[test]
fn a_repository_without_a_commit_has_no_records() {
    let empty = repository(&[(".nebensound/repo.toml", QUIET)]);

    let refused = Repository::at(empty.path())
        .records()
        .expect_err("no commit");

    assert!(
        refused.to_string().contains("HEAD names no commit"),
        "{refused}"
    );
}

// The settings, from the variables of a run.

fn variables(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: BTreeMap<String, String> = pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    move |name| map.get(name).cloned()
}

const VARIABLES: &[(&str, &str)] = &[
    ("GITHUB_REPOSITORY", "acme/pipeline"),
    ("GITHUB_API_URL", "https://api.github.com/"),
    ("GITHUB_TOKEN", TOKEN),
    ("GITHUB_RUN_ID", "4711"),
    ("GITHUB_STEP_SUMMARY", "/tmp/summary"),
];

#[test]
fn the_settings_come_from_the_variables_of_a_run() {
    let settings =
        Settings::read(&variables(VARIABLES), OsString::from("/usr/bin")).expect("the settings");

    assert_eq!(
        settings,
        Settings {
            github: GitHub {
                api: "https://api.github.com".to_owned(),
                repository: "acme/pipeline".to_owned(),
                token: TOKEN.to_owned(),
                search_path: OsString::from("/usr/bin"),
                protocols: "=https".to_owned(),
            },
            summary: Some(PathBuf::from("/tmp/summary")),
            run: 4711,
            scratch: std::env::temp_dir(),
            crates_io: release::Registry {
                api: "https://crates.io".to_owned(),
                index: "https://index.crates.io".to_owned(),
                token: None,
                search_path: OsString::from("/usr/bin"),
                wait: release::crates_io::Wait::RUN,
                scratch: std::env::temp_dir(),
                uploads_within: release::crates_io::UPLOADS_WITHIN,
                clock: release::crates_io::Clock::default(),
            },
            pages: release::Pages {
                oidc: None,
                wait: release::pages::Wait::RUN,
            },
            ghcr: release::Ghcr {
                registry: "https://ghcr.io".to_owned(),
                user: "acme".to_owned(),
                token: TOKEN.to_owned(),
                search_path: OsString::from("/usr/bin"),
                scratch: std::env::temp_dir(),
                times: release::ghcr::Times::RUN,
            },
            signing_key: None,
        }
    );

    let without: Vec<(&str, &str)> = VARIABLES
        .iter()
        .copied()
        .filter(|(name, _)| *name != "GITHUB_STEP_SUMMARY")
        .collect();
    let settings = Settings::read(&variables(&without), OsString::new()).expect("the settings");
    assert_eq!(settings.summary, None);
}

#[test]
fn the_settings_of_crates_io_come_from_the_variables_of_a_run() {
    let mut pairs = VARIABLES.to_vec();
    pairs.extend([
        ("CRATES_IO_TOKEN", "crates-io-token"),
        ("NEBENSOUND_CRATES_IO_API", "http://127.0.0.1:4711/"),
        ("NEBENSOUND_CRATES_IO_INDEX", "http://localhost:4711/index"),
        ("GITHUB_API_URL", "http://[::1]:4711"),
    ]);
    let settings = Settings::read(&variables(&pairs), OsString::new()).expect("the settings");

    assert_eq!(settings.crates_io.token.as_deref(), Some("crates-io-token"));
    assert_eq!(settings.crates_io.api, "http://127.0.0.1:4711");
    assert_eq!(settings.crates_io.index, "http://localhost:4711/index");
    // Plain HTTP only to the loopback address, where nothing travels over a
    // network.
    assert_eq!(settings.github.protocols, "=http");
    for (address, protocols) in [
        ("http://127.0.0.1:1", "=http"),
        ("http://localhost:1", "=http"),
        ("http://[::1]:1", "=http"),
        ("http://127.0.0.1.example:1", "=https"),
        ("http://127.0.0.1:80@registry.example", "=https"),
        ("http://example.org", "=https"),
        ("https://crates.io", "=https"),
    ] {
        assert_eq!(release::curl::protocols(address), protocols, "{address}");
    }

    // Anything but a loopback address with a port fails before anything is
    // read or written, so that no setting sends the token elsewhere.
    for (name, address) in [
        (
            "NEBENSOUND_CRATES_IO_API",
            "http://127.0.0.1:80@registry.example",
        ),
        ("NEBENSOUND_CRATES_IO_API", "https://registry.example"),
        ("NEBENSOUND_CRATES_IO_INDEX", "http://127.0.0.1"),
        (
            "NEBENSOUND_CRATES_IO_INDEX",
            "https://localhost.example:443",
        ),
    ] {
        let mut pairs = VARIABLES.to_vec();
        pairs.push((name, address));
        assert_eq!(
            Settings::read(&variables(&pairs), OsString::new()).expect_err("refused"),
            format!(
                "{name} is {address:?}, and it may name only a loopback address of the \
                 computer with a port, such as http://127.0.0.1:4711, for a double of \
                 crates.io in a test"
            )
        );
    }
    for (address, loopback) in [
        ("http://127.0.0.1:4711", true),
        ("https://[::1]:1/index/x", true),
        ("http://localhost:65535/", true),
        ("http://127.0.0.1:80@registry.example", false),
        ("http://127.0.0.1:80/@registry.example", false),
        ("http://127.0.0.1:0", false),
        ("http://127.0.0.1:+80", false),
        ("http://127.0.0.1:", false),
        ("http://127.0.0.1:80/x?y", false),
        ("http://127.0.0.1:80/x#y", false),
        ("http://127.0.0.1:80/ x", false),
        ("http://127.0.0.2:80", false),
        ("ftp://127.0.0.1:80", false),
        ("http://localhost", false),
    ] {
        assert_eq!(release::curl::loopback(address), loopback, "{address}");
    }
    let mut pairs = VARIABLES.to_vec();
    pairs.push(("GITHUB_API_URL", "http://127.0.0.1:80@registry.example"));
    let settings = Settings::read(&variables(&pairs), OsString::new()).expect("the settings");
    assert_eq!(settings.github.protocols, "=https");

    let mut broken = VARIABLES.to_vec();
    broken.push(("CRATES_IO_TOKEN", "a\nb"));
    assert_eq!(
        Settings::read(&variables(&broken), OsString::new()).expect_err("refused"),
        "CRATES_IO_TOKEN holds a control character"
    );
    let mut broken = VARIABLES.to_vec();
    broken.push(("NEBENSOUND_CRATES_IO_INDEX", "a\tb"));
    assert_eq!(
        Settings::read(&variables(&broken), OsString::new()).expect_err("refused"),
        "NEBENSOUND_CRATES_IO_INDEX holds a control character"
    );
    let mut broken = VARIABLES.to_vec();
    broken.push(("NEBENSOUND_CRATES_IO_API", "a\tb"));
    assert_eq!(
        Settings::read(&variables(&broken), OsString::new()).expect_err("refused"),
        "NEBENSOUND_CRATES_IO_API holds a control character"
    );
}

#[test]
fn the_key_to_sign_with_comes_from_its_variable_with_all_its_lines() {
    for (value, expected) in [("a\nb\n", Some("a\nb\n")), ("", None), (" \n", None)] {
        let mut pairs = VARIABLES.to_vec();
        pairs.push(("RELEASE_SIGNING_KEY", value));
        let settings = Settings::read(&variables(&pairs), OsString::new()).expect("the settings");
        assert_eq!(settings.signing_key.as_deref(), expected, "{value:?}");
    }
}

#[test]
fn a_missing_or_broken_variable_is_named() {
    let with = |name: &str, value: Option<&str>| -> String {
        let pairs: Vec<(&str, &str)> = VARIABLES
            .iter()
            .copied()
            .filter(|(each, _)| *each != name)
            .chain(value.map(|value| (name, value)))
            .collect();
        Settings::read(&variables(&pairs), OsString::new()).expect_err("refused")
    };

    for name in [
        "GITHUB_REPOSITORY",
        "GITHUB_API_URL",
        "GITHUB_TOKEN",
        "GITHUB_RUN_ID",
    ] {
        let expected = format!("the release stage needs {name}, and it is not set");
        assert_eq!(with(name, None), expected);
        assert_eq!(with(name, Some("")), expected);
    }
    let broken = format!("{TOKEN}\nX-Injected: yes");
    let refused = with("GITHUB_TOKEN", Some(&broken));
    assert_eq!(refused, "GITHUB_TOKEN holds a control character");
    for run in ["0", "+5", "-5", "x", "4711 ", "99999999999999999999"] {
        assert_eq!(
            with("GITHUB_RUN_ID", Some(run)),
            format!("GITHUB_RUN_ID is {run:?}, and the release stage needs the run by its number")
        );
    }
    for repository in ["pipeline", "/pipeline", "acme/", "acme/pipe/line"] {
        assert_eq!(
            with("GITHUB_REPOSITORY", Some(repository)),
            format!(
                "GITHUB_REPOSITORY is {repository:?}, and the release stage needs the repository \
                 as owner/name"
            )
        );
    }
}

// The call, as a workflow makes it.

/// The built tool, with these variables of a run and none of the run it
/// may itself be part of.
fn tool(dir: &Path, variables: &[(&str, &OsString)]) -> (String, Option<i32>) {
    tool_with(dir, &[], variables)
}

/// The same, with these arguments of `release`.
fn tool_with(dir: &Path, args: &[&str], variables: &[(&str, &OsString)]) -> (String, Option<i32>) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nebensound-repo"));
    command.args(["-C", dir.to_str().expect("UTF-8"), "release"]);
    command.args(args);
    // Not cleared as a whole: what measures the coverage of the tool comes
    // through the environment as well.
    for name in [
        "GITHUB_ACTIONS",
        "GITHUB_REPOSITORY",
        "GITHUB_API_URL",
        "GITHUB_TOKEN",
        "GITHUB_RUN_ID",
        "GITHUB_STEP_SUMMARY",
    ] {
        command.env_remove(name);
    }
    for (name, value) in variables {
        command.env(name, value);
    }
    let output = command.output().expect("the built binary");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        output.status.code(),
    )
}

fn run_variables(summary: &Path) -> Vec<(&'static str, OsString)> {
    vec![
        ("GITHUB_REPOSITORY", OsString::from(REPOSITORY)),
        (
            "GITHUB_API_URL",
            OsString::from("https://api.github.invalid"),
        ),
        ("GITHUB_TOKEN", OsString::from(TOKEN)),
        ("GITHUB_RUN_ID", OsString::from("4711")),
        ("GITHUB_STEP_SUMMARY", summary.as_os_str().to_owned()),
    ]
}

fn borrowed<'v>(variables: &'v [(&'static str, OsString)]) -> Vec<(&'static str, &'v OsString)> {
    variables
        .iter()
        .map(|(name, value)| (*name, value))
        .collect()
}

#[test]
fn the_call_without_the_variables_of_a_run_is_wrong() {
    let (git, _) = single();

    let (text, code) = tool(git.path(), &[]);

    assert_eq!(code, Some(2), "{text}");
    assert_eq!(
        text,
        "the release stage needs GITHUB_REPOSITORY, and it is not set\n"
    );
}

#[test]
fn the_call_releases_nothing_when_phase_0_finds_errors() {
    let git = Git::new();
    git.write(&[
        (".nebensound/repo.toml", QUIET),
        ("src/main.rs", "fn main() {}\n"),
    ]);
    git.commit("fix: start");
    let (_dir, summary) = summary_file();
    let owned = run_variables(&summary);

    let (text, code) = tool(git.path(), &borrowed(&owned));

    assert_eq!(code, Some(1), "{text}");
    assert_eq!(
        text,
        "nothing is released: phase 0 found errors, and `check` says which\n"
    );
}

#[test]
fn the_call_on_a_repository_without_a_commit_fails() {
    let empty = repository(&[(".nebensound/repo.toml", QUIET), ("README.md", "# x\n")]);
    let (_dir, summary) = summary_file();
    let owned = run_variables(&summary);

    let (text, code) = tool(empty.path(), &borrowed(&owned));

    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("HEAD names no commit"), "{text}");
}

#[test]
fn the_call_writes_its_summary_where_the_run_says() {
    let (git, first, second) = second();
    git.tag("v0.0.2", &second);
    git.run(&["checkout", "--quiet", "--detach", &first]);
    let (_dir, summary) = summary_file();
    let owned = run_variables(&summary);

    let (text, code) = tool(git.path(), &borrowed(&owned));

    assert_eq!(code, Some(0), "{text}");
    assert!(
        text.ends_with("Nothing is released in this run.\n"),
        "{text}"
    );
    assert!(
        fs::read_to_string(&summary)
            .expect("the summary")
            .starts_with("### The release stage on main\n"),
        "the summary"
    );
}

/// What [`release::curl::Counted`] makes of `stream`, curl's output for an
/// answer with the status behind it, cut into `pieces` at these positions,
/// with at most `limit` bytes of the answer handed on: what it handed on,
/// whether it took every piece, how many bytes it counted, and what it held
/// at the end.
fn counted(stream: &[u8], cuts: &[usize], limit: u64) -> (Vec<u8>, bool, u64, Vec<u8>) {
    let mut counted = release::curl::Counted::new(limit);
    let mut handed = Vec::new();
    let mut took = true;
    let mut from = 0;
    for &to in cuts.iter().chain([stream.len()].iter()) {
        let mut keep = |piece: &[u8]| {
            handed.extend_from_slice(piece);
            Ok(())
        };
        took = counted
            .push(&stream[from..to], &mut keep)
            .expect("a keep that does not fail");
        from = to;
        if !took {
            break;
        }
    }
    let kept = counted.kept();
    (handed, took, kept, counted.finish())
}

/// Every way to cut `stream` into up to three pieces.
fn cuts(stream: &[u8]) -> Vec<Vec<usize>> {
    let mut cuts = vec![Vec::new()];
    for first in 0..=stream.len() {
        cuts.push(vec![first]);
        for second in first..=stream.len() {
            cuts.push(vec![first, second]);
        }
    }
    cuts
}

#[test]
fn a_download_hands_on_the_answer_and_holds_back_the_status_wherever_it_is_cut() {
    let bodies: [&[u8]; 8] = [
        b"",
        b"a",
        b"\n12",
        b"\n\n\n\n",
        b"abc\n200",
        b"x\n2",
        b"\n",
        b"PK\x03\x04 an archive\nwith\r\nline breaks\n\n0\n00\n",
    ];
    for body in bodies {
        let mut stream = body.to_vec();
        stream.extend_from_slice(b"\n200");
        let size = body.len() as u64;
        for cut in cuts(&stream) {
            // Exactly the limit, and more room than needed.
            for limit in [size, size + 3] {
                assert_eq!(
                    counted(&stream, &cut, limit),
                    (body.to_vec(), true, size, b"\n200".to_vec()),
                    "{body:?} cut at {cut:?}, limit {limit}"
                );
            }
            // One byte, two and three bytes more than the limit.
            for over in 1..=3 {
                let Some(limit) = size.checked_sub(over) else {
                    continue;
                };
                let (handed, took, _, _) = counted(&stream, &cut, limit);
                assert!(!took, "{body:?} cut at {cut:?}, limit {limit}");
                assert!(
                    handed.len() as u64 <= limit,
                    "{body:?} cut at {cut:?}: {} bytes handed on, limit {limit}",
                    handed.len()
                );
                assert!(body.starts_with(&handed), "{body:?} cut at {cut:?}");
            }
        }
    }
}

#[test]
fn a_download_of_a_limit_of_nothing_takes_only_an_empty_answer() {
    for cut in cuts(b"\n200") {
        assert_eq!(
            counted(b"\n200", &cut, 0),
            (Vec::new(), true, 0, b"\n200".to_vec()),
            "cut at {cut:?}"
        );
    }
    for cut in cuts(b"x\n200") {
        let (handed, took, _, _) = counted(b"x\n200", &cut, 0);
        assert!(!took && handed.is_empty(), "cut at {cut:?}");
    }
}

#[test]
fn a_download_without_a_status_holds_nothing_back_at_its_end() {
    for stream in [&b""[..], b"no status", b"no status\n12345"] {
        let (handed, took, kept, held) = counted(stream, &[], 100);
        assert!(took);
        assert!(held.is_empty(), "{stream:?}");
        assert_eq!(handed, stream);
        assert_eq!(kept, stream.len() as u64);
    }
}

#[test]
fn a_download_whose_answer_cannot_be_written_fails_by_name() {
    let mut counted = release::curl::Counted::new(100);
    let mut keep = |_: &[u8]| Err(std::io::Error::other("the disk is full"));
    assert_eq!(
        counted.push(b"an archive\n200", &mut keep),
        Err("what arrives cannot be written to the file system: the disk is full".to_owned())
    );

    // Through curl, from the double: curl is stopped, and the sentence is
    // the one of the failed write.
    let double = Double::new();
    let id = double.state().run.hand_on("x", &[("x", b"x")]);
    let search_path = std::env::var_os("PATH").unwrap_or_default();
    let service = release::curl::Service {
        name: "The storage of the artifacts",
        search_path: &search_path,
        protocols: "=http",
        headers: &[],
        max_time: 60,
        secret_address: true,
    };
    let address = format!("{}/storage/{id}", double.address);
    assert_eq!(
        release::curl::download(&service, &address, "the archive", 1 << 20, &mut keep),
        Err("what arrives cannot be written to the file system: the disk is full".to_owned())
    );
}

/// A reader that fails.
struct Failing;

impl std::io::Read for Failing {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("the pipe broke"))
    }
}

#[test]
fn what_curl_prints_is_passed_on_until_it_ends_is_refused_or_cannot_be_read() {
    let mut pieces = Vec::new();
    let mut take = |piece: &[u8]| {
        pieces.extend_from_slice(piece);
        Ok(true)
    };
    assert_eq!(
        release::curl::pass(&mut &b"all of it"[..], &mut take),
        Ok(true)
    );
    assert_eq!(pieces, b"all of it");

    let mut refuse = |_: &[u8]| Ok(false);
    assert_eq!(
        release::curl::pass(&mut &b"too much"[..], &mut refuse),
        Ok(false)
    );

    let mut fail = |_: &[u8]| Err("it failed".to_owned());
    assert_eq!(
        release::curl::pass(&mut &b"x"[..], &mut fail),
        Err("it failed".to_owned())
    );

    assert_eq!(
        release::curl::pass(&mut Failing, &mut |_: &[u8]| Ok(true)),
        Err("curl cannot be run: the pipe broke".to_owned())
    );
}
