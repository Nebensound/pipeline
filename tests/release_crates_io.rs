//! The publish target `crates.io` of the release stage on `main`.
//!
//! Nothing here reaches the network, and nothing is published: crates.io, its
//! sparse index and the GitHub API are one double, a small HTTP server on the
//! loopback address in a thread of the test. The stage talks to it through
//! the real curl, over plain HTTP, which a run allows only to the loopback
//! address. The crates are built here as Cargo packages them, gzip and tar,
//! and handed on as artifacts of the run, which the double lists and serves
//! as the API of GitHub and the storage of its artifacts do. Unix only: the
//! gate runs on Linux.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use flate2::Compression;
use flate2::write::GzEncoder;
use nebensound_repo::build::cargo_package::sha256;
use nebensound_repo::console::Console;
use nebensound_repo::history::Tag;
use nebensound_repo::names::ComponentName;
use nebensound_repo::path::RelativePath;
use nebensound_repo::release::crate_file;
use nebensound_repo::release::crates_io::{self, Registry, Wait};
use nebensound_repo::release::{self, Declared, GitHub, Settings};
use nebensound_repo::repository::Records;
use nebensound_repo::{TagVersion, UnitName, UnitVersion};
use serde_json::{Value, json};
use support::artifacts::{LISTING, RUN, Run};
use tempfile::TempDir;

/// The token of crates.io the tests hand the stage.
const TOKEN: &str = "crates-io-token-that-must-stay-secret";

/// The repository the double serves.
const REPOSITORY: &str = "acme/crates";

/// The commit pushed.
const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

/// One call the double received.
#[derive(Debug, Clone)]
struct Request {
    method: String,
    path: String,
    authorization: Option<String>,
    body: Vec<u8>,
}

/// What the double holds and has seen.
#[derive(Debug, Default)]
struct State {
    /// Where it answers, for the address of the archives.
    address: String,
    /// The artifacts of the run.
    run: Run,
    releases: Vec<Value>,
    /// The releases the double holds from the second read of the list on,
    /// if they change after the first.
    then: Option<Vec<Value>>,
    /// The lines of the index, by crate.
    index: BTreeMap<String, Vec<Value>>,
    /// The answer to the environment `stable`; [`None`] answers 404.
    environment: Option<Value>,
    /// The branch policies, as listed.
    policies: Vec<Value>,
    /// Whether the index lists an upload.
    lists_uploads: bool,
    /// The checksum the index lists for an upload instead of its own.
    listed_cksum: Option<String>,
    /// The warnings an upload is answered with.
    warnings: Option<Value>,
    /// How many uploads go through before every further one is refused.
    refuse_after: Option<usize>,
    /// How many uploads went through.
    taken: usize,
    /// The status the index answers with once a crate went up, and how many
    /// times it does so.
    after_upload: Option<(u16, usize)>,
    uploaded: bool,
    requests: Vec<Request>,
    /// Answers given instead of the double's own, by method and path.
    canned: BTreeMap<(String, String), (u16, String)>,
}

/// GitHub, crates.io and its index, as far as the stage calls them.
struct Double {
    address: String,
    state: Arc<Mutex<State>>,
}

impl Double {
    /// A double with the environment `stable` limited to `main`, and
    /// crates.io knowing `lib` and `app` at 0.9.0.
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = format!("http://{}", listener.local_addr().expect("its address"));
        let state = Arc::new(Mutex::new(State {
            address: address.clone(),
            environment: Some(
                json!({ "protected_branches": false, "custom_branch_policies": true }),
            ),
            policies: vec![json!({ "name": "main", "type": "branch" })],
            lists_uploads: true,
            ..State::default()
        }));
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            for stream in listener.incoming() {
                serve(stream.expect("a connection"), &shared);
            }
        });
        let double = Self { address, state };
        double.holds("lib", "0.9.0", &"0".repeat(64), false);
        double.holds("app", "0.9.0", &"1".repeat(64), false);
        double
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A version crates.io holds.
    fn holds(&self, name: &str, vers: &str, cksum: &str, yanked: bool) {
        self.state()
            .index
            .entry(name.to_owned())
            .or_default()
            .push(json!({ "name": name, "vers": vers, "cksum": cksum, "yanked": yanked }));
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

    fn calls(&self) -> Vec<String> {
        self.requests()
            .iter()
            .map(|request| format!("{} {}", request.method, request.path))
            .collect()
    }

    /// The settings of a run whose builds handed on these artifacts, which
    /// the double serves from now on.
    fn settings(&self, artifacts: &Handed) -> Settings {
        self.state().run = artifacts.run.borrow().clone();
        let path = std::env::var_os("PATH").unwrap_or_default();
        Settings {
            signing_key: None,
            github: GitHub {
                api: format!("{}/github", self.address),
                repository: REPOSITORY.to_owned(),
                token: "github-token".to_owned(),
                search_path: path.clone(),
                protocols: "=http".to_owned(),
            },
            summary: None,
            run: RUN,
            scratch: std::env::temp_dir(),
            crates_io: Registry {
                api: format!("{}/api", self.address),
                index: format!("{}/index", self.address),
                token: Some(TOKEN.to_owned()),
                search_path: path,
                wait: Wait {
                    within: Duration::ZERO,
                    interval: Duration::ZERO,
                },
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
        }
    }
}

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
        authorization,
        body: body.clone(),
    });
    let below = path
        .strip_prefix(&format!("/github/repos/{REPOSITORY}/"))
        .unwrap_or(&path)
        .to_owned();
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
            .answer(&state.address, &method, &below)
            .unwrap_or_else(|| {
                let (status, answer) = route(&mut state, &method, &path, &body);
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

/// The list of the releases, which change after it when the test says so.
fn listed(state: &mut State) -> (u16, String) {
    let listed = Value::Array(state.releases.clone()).to_string();
    if let Some(then) = state.then.take() {
        state.releases = then;
    }
    (200, listed)
}

/// The double's own answer.
fn route(state: &mut State, method: &str, path: &str, body: &[u8]) -> (u16, String) {
    if let Some(file) = path.strip_prefix("/index/") {
        if state.uploaded
            && let Some((status, times)) = state.after_upload
            && times > 0
        {
            state.after_upload = Some((status, times - 1));
            return (status, "down".to_owned());
        }
        let name = file.rsplit('/').next().unwrap_or_default();
        return match state.index.get(name) {
            Some(lines) => (
                200,
                lines
                    .iter()
                    .map(Value::to_string)
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            None => (404, String::new()),
        };
    }
    if method == "PUT" && path == "/api/api/v1/crates/new" {
        let length = |at: usize| u32::from_le_bytes(body[at..at + 4].try_into().unwrap()) as usize;
        let json = length(0);
        let header: Value = serde_json::from_slice(&body[4..4 + json]).unwrap();
        let file = &body[8 + json..];
        assert_eq!(length(4 + json), file.len());
        if state.refuse_after.is_some_and(|after| state.taken >= after) {
            return (
                400,
                json!({ "errors": [{ "detail": "refused by the test" }] }).to_string(),
            );
        }
        state.taken += 1;
        state.uploaded = true;
        if state.lists_uploads {
            let cksum = state.listed_cksum.clone().unwrap_or_else(|| sha256(file));
            let name = header["name"].as_str().unwrap().to_owned();
            state.index.entry(name.clone()).or_default().push(
                json!({ "name": name, "vers": header["vers"], "cksum": cksum, "yanked": false }),
            );
        }
        let warnings = state
            .warnings
            .clone()
            .unwrap_or_else(|| json!({ "other": [] }));
        return (200, json!({ "warnings": warnings }).to_string());
    }
    let prefix = format!("/github/repos/{REPOSITORY}/");
    let rest = path.strip_prefix(&prefix).unwrap_or(path);
    let (rest, _) = rest.split_once('?').unwrap_or((rest, ""));
    let request: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    match (method, rest) {
        ("GET", "releases") => listed(state),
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
        ("GET", "environments/stable") => state.environment.as_ref().map_or_else(
            || (404, json!({ "message": "Not Found" }).to_string()),
            |policy| {
                (
                    200,
                    json!({ "deployment_branch_policy": policy }).to_string(),
                )
            },
        ),
        ("GET", "environments/stable/deployment-branch-policies") => {
            let page: usize = path
                .rsplit_once("page=")
                .and_then(|(_, page)| page.parse().ok())
                .unwrap();
            let listed: Vec<Value> = state
                .policies
                .iter()
                .skip((page - 1) * 100)
                .take(100)
                .cloned()
                .collect();
            (200, json!({ "branch_policies": listed }).to_string())
        }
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

/// The manifest of a crate as Cargo packages it.
fn manifest(name: &str, version: &str, dependencies: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\nversion = \"{version}\"\ndescription = \"A crate.\"\n\
         license = \"MIT\"\n{dependencies}"
    )
}

/// The `.crate` file of a manifest.
fn packed(name: &str, version: &str, manifest: &str) -> Vec<u8> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    let mut header = tar::Header::new_gnu();
    header.set_size(manifest.len() as u64);
    header.set_mode(0o644);
    builder
        .append_data(
            &mut header,
            format!("{name}-{version}/Cargo.toml"),
            manifest.as_bytes(),
        )
        .unwrap();
    builder.into_inner().unwrap().finish().unwrap()
}

/// The artifacts of a run's builds, and a folder of the test's own.
struct Handed {
    dir: TempDir,
    run: RefCell<Run>,
}

impl Handed {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            run: RefCell::new(Run::default()),
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    /// The crate of the unit at `path`, as cargo-package hands it on, and its
    /// bytes.
    fn krate(&self, path: &str, name: &str, version: &str, dependencies: &str) -> Vec<u8> {
        let bytes = packed(name, version, &manifest(name, version, dependencies));
        self.file(path, version, &format!("{name}-{version}.crate"), &bytes);
        bytes
    }

    /// The artifact of the unit at `path`, which holds this file, and its
    /// number.
    fn file(&self, path: &str, version: &str, file: &str, bytes: &[u8]) -> u64 {
        self.run
            .borrow_mut()
            .hand_on(&format!("crate-{path}@{version}@{HEAD}"), &[(file, bytes)])
    }
}

/// A component with a version of this run.
fn unit(name: &str, version: &str) -> UnitVersion {
    UnitVersion {
        name: component(name),
        path: RelativePath::new(name).unwrap(),
        prefix: format!("{name}-v"),
        current: TagVersion::parse(version),
        version: TagVersion::parse(version),
        recorded: false,
    }
}

fn component(name: &str) -> UnitName {
    UnitName::Component(ComponentName::new(name).unwrap())
}

/// The component publishing to crates.io from its build cargo-package.
fn declared(name: &str) -> Declared {
    Declared {
        name: component(name),
        path: RelativePath::new(name).unwrap(),
        build: "cargo-package".to_owned(),
        produces: "crate".to_owned(),
        targets: Vec::new(),
        package: Some(name.to_owned()),
        signed: false,
        limit: Some(crate_file::Limits::RUN.file),
    }
}

fn records(tags: &[&str]) -> Records {
    Records {
        head: HEAD.to_owned(),
        tags: tags
            .iter()
            .map(|name| Tag {
                name: (*name).to_owned(),
                commit: Some(HEAD.to_owned()),
            })
            .collect(),
        holding_head: tags.iter().map(|name| (*name).to_owned()).collect(),
        held_by_head: tags.iter().map(|name| (*name).to_owned()).collect(),
    }
}

/// The stage on these units, all publishing to crates.io: its log and its
/// exit code.
fn stage(units: &[UnitVersion], settings: &Settings) -> (String, u8) {
    stage_with(units, &records(&[]), settings)
}

fn stage_with(units: &[UnitVersion], records: &Records, settings: &Settings) -> (String, u8) {
    let crates: Vec<Declared> = units
        .iter()
        .map(|unit| declared(&unit.path.to_string()))
        .collect();
    let mut out = Vec::new();
    let mut console = Console::new(&mut out, true);
    let declared = release::Declarations {
        crates: &crates,
        ..release::Declarations::default()
    };
    let code = release::run(units, &declared, records, settings, &mut console);
    let code = console.end(code);
    (String::from_utf8(out).unwrap(), code)
}

/// The errors of a log.
fn errors(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|line| line.strip_prefix("::error::"))
        .collect()
}

/// Whether the stage wrote anything to GitHub or crates.io.
fn wrote(calls: &[String]) -> bool {
    calls.iter().any(|call| !call.starts_with("GET "))
}

/// The two units `lib` and `app`, app requiring lib at the version of the
/// run, both handed on.
fn two(handed: &Handed) -> (Vec<UnitVersion>, Vec<u8>, Vec<u8>) {
    let lib = handed.krate("lib", "lib", "1.0.0", "");
    let app = handed.krate(
        "app",
        "app",
        "1.0.0",
        "[dependencies.lib]\nversion = \"1.0.0\"\n",
    );
    (vec![unit("app", "1.0.0"), unit("lib", "1.0.0")], lib, app)
}

#[test]
fn the_crates_go_up_in_the_order_they_require_each_other_between_the_drafts_and_the_publishing() {
    let double = Double::new();
    let handed = Handed::new();
    let (units, lib, app) = two(&handed);

    let (text, code) = stage(&units, &double.settings(&handed));

    assert_eq!(code, 0, "{text}");
    let calls = double.calls();
    let environment = "GET /github/repos/acme/crates/environments/stable";
    assert_eq!(
        calls,
        [
            "GET /github/repos/acme/crates/releases?per_page=100&page=1".to_owned(),
            // The listing is read once for both units.
            format!("GET /github/repos/acme/crates/{LISTING}"),
            "GET /github/repos/acme/crates/actions/artifacts/502/zip".to_owned(),
            "GET /storage/502".to_owned(),
            "GET /github/repos/acme/crates/actions/artifacts/501/zip".to_owned(),
            "GET /storage/501".to_owned(),
            environment.to_owned(),
            format!("{environment}/deployment-branch-policies?per_page=100&page=1"),
            "GET /index/3/a/app".to_owned(),
            "GET /index/3/l/lib".to_owned(),
            "GET /github/repos/acme/crates/releases?per_page=100&page=1".to_owned(),
            "POST /github/repos/acme/crates/git/refs".to_owned(),
            "POST /github/repos/acme/crates/releases".to_owned(),
            "POST /github/repos/acme/crates/git/refs".to_owned(),
            "POST /github/repos/acme/crates/releases".to_owned(),
            "PUT /api/api/v1/crates/new".to_owned(),
            "PUT /api/api/v1/crates/new".to_owned(),
            "GET /index/3/l/lib".to_owned(),
            "GET /index/3/a/app".to_owned(),
            "PATCH /github/repos/acme/crates/releases/1".to_owned(),
            "GET /github/repos/acme/crates/releases/1".to_owned(),
            "PATCH /github/repos/acme/crates/releases/2".to_owned(),
            "GET /github/repos/acme/crates/releases/2".to_owned(),
        ]
    );
    let uploads: Vec<Request> = double
        .requests()
        .into_iter()
        .filter(|request| request.method == "PUT")
        .collect();
    for (request, (name, bytes)) in uploads.iter().zip([("lib", &lib), ("app", &app)]) {
        // The token as crates.io takes it, on standard input only.
        assert_eq!(request.authorization.as_deref(), Some(TOKEN));
        let json = u32::from_le_bytes(request.body[..4].try_into().unwrap()) as usize;
        let header: Value = serde_json::from_slice(&request.body[4..4 + json]).unwrap();
        assert_eq!(header["name"], name);
        assert_eq!(header["vers"], "1.0.0");
        assert_eq!(&request.body[8 + json..], bytes.as_slice());
    }
    assert!(!text.contains(TOKEN), "{text}");
    // Each token goes to its own host alone.
    for request in double.requests() {
        let authorization = request.authorization.as_deref();
        if request.path.starts_with("/index/") || request.path.starts_with("/storage/") {
            assert_eq!(authorization, None, "{request:?}");
        } else if request.method == "PUT" {
            assert_eq!(authorization, Some(TOKEN), "{request:?}");
        } else {
            assert_eq!(authorization, Some("Bearer github-token"), "{request:?}");
        }
    }
    assert!(
        text.contains("component lib: the crate lib 1.0.0 goes up to crates.io."),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "component app: uploaded app 1.0.0 to crates.io, sha256:{}.",
            sha256(&app)
        )),
        "{text}"
    );
    assert!(
        text.contains(
            "component app: published app 1.0.0 on crates.io, and its index lists the checksum \
             of the file."
        ),
        "{text}"
    );
}

#[test]
fn a_re_run_publishes_nothing_twice() {
    let double = Double::new();
    let handed = Handed::new();
    let (units, lib, app) = two(&handed);
    double.holds("lib", "1.0.0", &sha256(&lib), false);
    double.holds("app", "1.0.0", &sha256(&app), true);

    let (text, code) = stage(&units, &double.settings(&handed));

    assert_eq!(code, 0, "{text}");
    assert!(!double.calls().iter().any(|call| call.starts_with("PUT")));
    assert!(
        text.contains("component lib: crates.io holds lib 1.0.0 with the same checksum already."),
        "{text}"
    );
    assert!(
        text.contains("component app: the crate app 1.0.0 is on crates.io already."),
        "{text}"
    );
    assert!(
        text.contains(
            "::warning::crates.io holds app 1.0.0 with the same checksum, and it is yanked: \
             nobody gets it as a new dependency."
        ),
        "{text}"
    );
}

#[test]
fn a_version_crates_io_holds_with_another_checksum_or_below_its_highest_stops_everything() {
    let double = Double::new();
    let handed = Handed::new();
    let (units, lib, _) = two(&handed);
    double.holds("lib", "1.0.0+build", &"2".repeat(64), false);
    double.holds("app", "1.5.0", &"4".repeat(64), true);

    let (text, code) = stage(&units, &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert!(!wrote(&double.calls()), "{:?}", double.calls());
    assert_eq!(
        errors(&text),
        [
            "component app: crates.io holds app 1.5.0, and this run would upload 1.0.0, which is \
             lower. Raise minimum-version of component app above 1.5.0, so that its versions \
             count on from there.",
            format!(
                "component lib: crates.io holds lib 1.0.0 already, with the checksum {}, and the \
                 crate of this run has {}. A version on crates.io cannot be replaced.",
                "2".repeat(64),
                sha256(&lib)
            )
            .as_str(),
        ]
    );
}

#[test]
fn a_crate_crates_io_does_not_know_stops_everything() {
    let double = Double::new();
    double.state().index.clear();
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert!(!wrote(&double.calls()));
    assert_eq!(
        errors(&text),
        [
            "component lib: crates.io does not know the crate lib, and Trusted Publishing cannot \
             create a crate. Publish its first version by hand, then set up Trusted Publishing \
             for it, as the reference describes."
        ]
    );
    assert!(
        text.contains("Nothing is released in this run: what goes to crates.io is not ready"),
        "{text}"
    );
}

#[test]
fn a_run_without_the_token_stops_everything() {
    let double = Double::new();
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let mut settings = double.settings(&handed);
    settings.crates_io.token = None;

    let (text, code) = stage(&[unit("lib", "1.0.0")], &settings);

    assert_eq!(code, 1, "{text}");
    assert!(!wrote(&double.calls()));
    assert_eq!(
        errors(&text),
        [
            "The run holds no token for crates.io: CRATES_IO_TOKEN is empty. The job Publish gets \
             one through Trusted Publishing when Declare says that the run publishes to \
             crates.io, and nothing is uploaded without it."
        ]
    );

    // The call itself refuses as well.
    let refused = settings.crates_io.upload(&handed.path()).unwrap_err();
    assert_eq!(
        refused,
        "the run holds no token for crates.io in CRATES_IO_TOKEN"
    );
}

#[test]
fn an_environment_not_limited_to_main_alone_stops_everything() {
    let tail = "A publication on crates.io cannot be taken back, so the job that holds its token \
                runs only in an environment limited to the branch main and nothing else: set its \
                deployment branches to selected branches, with main alone.";
    let cases: Vec<(Option<Value>, Vec<Value>, &str)> = vec![
        (None, vec![], "does not exist"),
        (Some(Value::Null), vec![], "is open to every branch"),
        (
            Some(json!({ "protected_branches": true, "custom_branch_policies": false })),
            vec![],
            "is limited to the protected branches, and which branches those are the job cannot see",
        ),
        (
            Some(json!({ "protected_branches": false, "custom_branch_policies": false })),
            vec![],
            "is open to every branch",
        ),
        (
            Some(json!({ "protected_branches": false, "custom_branch_policies": true })),
            vec![],
            "admits nothing",
        ),
        (
            Some(json!({ "protected_branches": false, "custom_branch_policies": true })),
            vec![
                json!({ "name": "main", "type": "branch" }),
                json!({ "name": "pre-*", "type": "branch" }),
            ],
            "admits the branch main, the branch pre-*",
        ),
        (
            Some(json!({ "protected_branches": false, "custom_branch_policies": true })),
            vec![json!({ "name": "main", "type": "tag" })],
            "admits the tag main",
        ),
        (
            Some(json!({ "protected_branches": false, "custom_branch_policies": true })),
            vec![json!({ "name": "release" })],
            "admits the branch release",
        ),
    ];
    for (environment, policies, why) in cases {
        let double = Double::new();
        double.state().environment = environment;
        double.state().policies = policies;
        let handed = Handed::new();
        handed.krate("lib", "lib", "1.0.0", "");

        let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

        assert_eq!(code, 1, "{text}");
        assert!(!wrote(&double.calls()));
        assert_eq!(
            errors(&text),
            [format!("The environment stable of {REPOSITORY} {why}. {tail}").as_str()]
        );
    }
}

#[test]
fn the_branch_policies_are_read_page_by_page() {
    let double = Double::new();
    let mut policies: Vec<Value> = (0..100)
        .map(|n| json!({ "name": format!("b{n}"), "type": "branch" }))
        .collect();
    policies.push(json!({ "name": "last", "type": "branch" }));
    double.state().policies = policies;
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert!(text.contains("the branch b99, the branch last."), "{text}");
}

#[test]
fn an_environment_github_answers_without_what_it_needs_fails_the_stage() {
    for (environment, policies, answer) in [
        (
            json!({ "protected_branches": false }),
            None,
            "GitHub answered GET environments/stable without `custom_branch_policies`",
        ),
        (
            json!({ "custom_branch_policies": false }),
            None,
            "GitHub answered GET environments/stable without `protected_branches`",
        ),
        (
            json!({ "custom_branch_policies": true }),
            Some("{}"),
            "GitHub answered GET environments/stable/deployment-branch-policies?per_page=100&\
             page=1 without `branch_policies`",
        ),
        (
            json!({ "custom_branch_policies": true }),
            Some("{\"branch_policies\": [{}]}"),
            "GitHub answered GET environments/stable/deployment-branch-policies?per_page=100&\
             page=1 without `name`",
        ),
    ] {
        let double = Double::new();
        double.state().environment = Some(environment);
        if let Some(policies) = policies {
            double.answer(
                "GET",
                "/github/repos/acme/crates/environments/stable/deployment-branch-policies?\
                 per_page=100&page=1",
                200,
                policies,
            );
        }
        let handed = Handed::new();
        handed.krate("lib", "lib", "1.0.0", "");

        let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

        assert_eq!(code, 1, "{text}");
        assert_eq!(errors(&text), [answer]);
    }

    let double = Double::new();
    double.answer(
        "GET",
        "/github/repos/acme/crates/environments/stable",
        500,
        "{\"message\": \"broken\"}",
    );
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        ["GitHub refused GET environments/stable with 500: broken"]
    );
}

#[test]
fn a_pre_release_is_never_uploaded() {
    let double = Double::new();
    let handed = Handed::new();

    let (text, code) = stage(&[unit("lib", "1.0.0-pre.1")], &double.settings(&handed));

    assert_eq!(code, 0, "{text}");
    assert!(
        !double
            .calls()
            .iter()
            .any(|call| call.contains("index") || call.starts_with("PUT"))
    );
    assert!(
        text.contains(
            "component lib: 1.0.0-pre.1 is a pre-release, and crates.io receives full releases \
             from main only, so it is not uploaded."
        ),
        "{text}"
    );
}

#[test]
fn a_missing_or_foreign_artifact_stops_everything_unless_the_release_is_published() {
    let double = Double::new();
    let handed = Handed::new();
    handed.file("lib", "1.0.0", "lib-1.0.0.crate", b"no crate");

    let (text, code) = stage(
        &[unit("lib", "1.0.0"), unit("app", "1.0.0")],
        &double.settings(&handed),
    );

    assert_eq!(code, 1, "{text}");
    assert!(!wrote(&double.calls()));
    let errors = errors(&text);
    assert_eq!(errors.len(), 2, "{text}");
    assert!(
        errors[0].starts_with("component lib: the crate ")
            && errors[0].contains("cannot be read as a gzip-compressed tar"),
        "{text}"
    );
    assert_eq!(
        errors[1],
        format!(
            "component app: the archive is missing: the run's builds handed on no artifact \
             crate-app@1.0.0@{HEAD}"
        )
    );

    // The release of app is published already: it takes nothing.
    let double = Double::new();
    double.state().releases.push(json!({
        "id": 1, "tag_name": "app-v1.0.0", "draft": false, "upload_url": "x",
    }));
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let (text, code) = stage(
        &[unit("lib", "1.0.0"), unit("app", "1.0.0")],
        &double.settings(&handed),
    );
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains(
            "component app: the release app-v1.0.0 is published already, so nothing goes to \
             crates.io."
        ),
        "{text}"
    );

    // Nothing left to upload asks for neither the token nor the environment.
    let double = Double::new();
    double.state().releases.push(json!({
        "id": 1, "tag_name": "app-v1.0.0", "draft": false, "upload_url": "x",
    }));
    let mut settings = double.settings(&Handed::new());
    settings.crates_io.token = None;
    let (text, code) = stage(&[unit("app", "1.0.0")], &settings);
    assert_eq!(code, 0, "{text}");
    assert!(
        !double
            .calls()
            .iter()
            .any(|call| call.contains("environments"))
    );
}

#[test]
fn releases_that_cannot_be_read_after_a_refused_artifact_fail_the_stage() {
    let double = Double::new();
    double.answer(
        "GET",
        "/github/repos/acme/crates/releases?per_page=100&page=1",
        500,
        "{\"message\": \"down\"}",
    );
    let handed = Handed::new();

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        ["GitHub refused GET releases?per_page=100&page=1 with 500: down"]
    );
}

#[test]
fn a_requirement_neither_crates_io_nor_the_run_meets_stops_everything() {
    let double = Double::new();
    double.holds("serde", "1.0.0", &"5".repeat(64), true);
    double.holds("serde", "0.9.0", &"6".repeat(64), false);
    double.holds("good", "2.3.0", &"7".repeat(64), false);
    let handed = Handed::new();
    handed.krate(
        "lib",
        "lib",
        "1.0.0",
        "[dependencies]\nserde = \"1\"\nmissing = \"1\"\ngood = \"2\"\nbad = \"not a \
         requirement\"\n[dependencies.other]\nversion = \"1\"\nregistry-index = \
         \"https://other.example\"\n",
    );

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert!(!wrote(&double.calls()));
    assert_eq!(
        errors(&text),
        [
            "component lib: the crate lib requires bad at not a requirement, which is no version \
             requirement.",
            "component lib: the crate lib requires missing at 1, and neither crates.io holds \
             such a version nor does this run upload one before it.",
            "component lib: the crate lib requires other from the registry https://other.example, \
             and a crate on crates.io requires only crates on crates.io.",
            "component lib: the crate lib requires serde at 1, and neither crates.io holds such a \
             version nor does this run upload one before it.",
        ]
    );
}

#[test]
fn a_dev_dependency_neither_orders_nor_needs_its_version() {
    // The layout of a proc-macro crate: app requires lib, and lib tests
    // itself with app, at the new version of the run.
    let double = Double::new();
    let handed = Handed::new();
    handed.krate(
        "lib",
        "lib",
        "2.0.0",
        "[dev-dependencies.app]\nversion = \"2.0.0\"\n",
    );
    handed.krate(
        "app",
        "app",
        "2.0.0",
        "[dependencies.lib]\nversion = \"2.0.0\"\n",
    );

    let (text, code) = stage(
        &[unit("app", "2.0.0"), unit("lib", "2.0.0")],
        &double.settings(&handed),
    );

    assert_eq!(code, 0, "{text}");
    let puts: Vec<String> = double
        .requests()
        .iter()
        .filter(|request| request.method == "PUT")
        .map(|request| {
            let json = u32::from_le_bytes(request.body[..4].try_into().unwrap()) as usize;
            let header: Value = serde_json::from_slice(&request.body[4..4 + json]).unwrap();
            header["name"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(puts, ["lib", "app"]);

    // An index that cannot be asked about it fails the stage.
    let double = Double::new();
    double.answer("GET", "/index/2/he", 500, "broken");
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "[dev-dependencies]\nhe = \"1\"\n");
    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        ["The index of crates.io refused GET 2/he with 500: broken"]
    );

    // Its crate must still be one crates.io knows.
    let double = Double::new();
    let handed = Handed::new();
    handed.krate(
        "lib",
        "lib",
        "1.0.0",
        "[dev-dependencies]\nhelper = \"1\"\n",
    );
    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [
            "component lib: the crate lib requires helper for its tests, a crate crates.io does \
             not know; crates.io refuses the upload."
        ]
    );
}

#[test]
fn crates_that_require_each_other_in_a_cycle_are_named() {
    let double = Double::new();
    let handed = Handed::new();
    handed.krate(
        "lib",
        "lib",
        "1.0.0",
        "[build-dependencies.app]\nversion = \"1.0.0\"\n",
    );
    handed.krate(
        "app",
        "app",
        "1.0.0",
        "[dependencies.lib]\nversion = \"1.0.0\"\n",
    );

    let (text, code) = stage(
        &[unit("lib", "1.0.0"), unit("app", "1.0.0")],
        &double.settings(&handed),
    );

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [
            "component lib: the crate lib requires app at 1.0.0, and neither crates.io holds \
             such a version nor does this run upload one before it."
        ]
    );
}

#[test]
fn a_yanked_version_meets_no_requirement_also_on_a_resumed_run() {
    let double = Double::new();
    let handed = Handed::new();
    let lib = handed.krate("lib", "lib", "1.0.0", "");
    handed.krate(
        "app",
        "app",
        "1.0.0",
        "[dependencies.lib]\nversion = \"1.0.0\"\n",
    );
    double.holds("lib", "1.0.0", &sha256(&lib), true);

    let (text, code) = stage(
        &[unit("lib", "1.0.0"), unit("app", "1.0.0")],
        &double.settings(&handed),
    );

    assert_eq!(code, 1, "{text}");
    assert!(!wrote(&double.calls()));
    assert_eq!(
        errors(&text),
        [
            "component app: the crate app requires lib at 1.0.0, and neither crates.io holds \
             such a version nor does this run upload one before it."
        ]
    );
}

#[test]
fn the_crate_is_the_one_of_its_unit() {
    let run = |declared: Declared, double: &Double, handed: &Handed| {
        let mut out = Vec::new();
        let mut console = Console::new(&mut out, true);
        let code = release::run(
            &[unit("lib", "1.0.0")],
            &release::Declarations {
                crates: &[declared],
                ..release::Declarations::default()
            },
            &records(&[]),
            &double.settings(handed),
            &mut console,
        );
        let code = console.end(code);
        (String::from_utf8(out).unwrap(), code)
    };
    // The artifact of lib carries the crate of another package.
    let double = Double::new();
    let handed = Handed::new();
    handed.file(
        "lib",
        "1.0.0",
        "app-1.0.0.crate",
        &packed("app", "1.0.0", &manifest("app", "1.0.0", "")),
    );
    let (text, code) = run(declared("lib"), &double, &handed);
    assert_eq!(code, 1, "{text}");
    assert!(!wrote(&double.calls()));
    assert_eq!(
        errors(&text),
        [
            "component lib: the artifact holds the crate app, and the package of the unit at lib is lib"
        ]
    );
    // The manifest of the unit names no package.
    let mut unnamed = declared("lib");
    unnamed.package = None;
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let (text, code) = run(unnamed, &double, &handed);
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [
            "component lib: the artifact holds the crate lib, and the Cargo.toml of the unit at \
             lib names no package at the commit of the run"
        ]
    );
    // crates.io holds the crate under another spelling.
    let double = Double::new();
    double.state().index.insert(
        "lib".to_owned(),
        vec![json!({ "name": "Lib", "vers": "0.1.0", "cksum": "0", "yanked": false })],
    );
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [
            "component lib: crates.io holds the crate as Lib, and the crate of this run is named \
             lib; crates.io takes a crate only under the name it holds, letter for letter."
        ]
    );
}

#[test]
fn the_packages_are_read_off_the_manifests_of_the_units() {
    let units = vec![
        declared("lib"),
        declared("app"),
        declared("bad"),
        declared("none"),
    ];
    let files: BTreeMap<&str, &str> = BTreeMap::from([
        ("lib/Cargo.toml", "[package]\nname = \"lib-crate\"\n"),
        ("app/Cargo.toml", "[workspace]\n"),
        ("bad/Cargo.toml", "[package"),
        ("none/Cargo.toml", "[package]\nversion = \"1.0.0\"\n"),
    ]);
    let read = |path: &str| files.get(path).map(|text| (*text).to_owned());
    let found: Vec<Option<String>> = crates_io::with_packages(units, &read)
        .into_iter()
        .map(|unit| unit.package)
        .collect();
    assert_eq!(found, [Some("lib-crate".to_owned()), None, None, None]);
}

#[test]
fn an_upload_answered_with_errors_is_no_upload() {
    let double = Double::new();
    double.answer(
        "PUT",
        "/api/api/v1/crates/new",
        200,
        "{\"errors\": [{\"detail\": \"the crate is refused\"}]}",
    );
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        ["crates.io refused PUT api/v1/crates/new with 200: the crate is refused"]
    );
    let empty = Double::new();
    empty.answer("PUT", "/api/api/v1/crates/new", 200, "{\"errors\": []}");
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let (text, _) = stage(&[unit("lib", "1.0.0")], &empty.settings(&handed));
    assert!(text.contains("uploaded lib 1.0.0 to crates.io"), "{text}");
}

#[test]
fn no_token_is_shown_by_debug() {
    let double = Double::new();
    let settings = double.settings(&Handed::new());
    let shown = format!("{settings:?}");
    assert!(!shown.contains(TOKEN), "{shown}");
    assert!(!shown.contains("github-token"), "{shown}");
    assert!(shown.contains("\"***\""), "{shown}");
    let mut without = settings.crates_io.clone();
    without.token = None;
    assert!(format!("{without:?}").contains("token: None"));
}

#[test]
fn a_crate_whose_header_cannot_be_written_stops_everything() {
    let double = Double::new();
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "[dependencies]\nloose = 1\n");

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [
            "component lib: the dependency loose names no version requirement, and a published \
             crate needs one."
        ]
    );
}

#[test]
fn an_upload_that_fails_ends_the_stage_and_publishes_no_release() {
    let double = Double::new();
    double.answer(
        "PUT",
        "/api/api/v1/crates/new",
        403,
        "{\"errors\": [{\"detail\": \"not allowed\"}]}",
    );
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert!(!double.calls().iter().any(|call| call.starts_with("PATCH")));
    assert_eq!(
        errors(&text),
        ["crates.io refused PUT api/v1/crates/new with 403: not allowed"]
    );
}

#[test]
fn the_warnings_of_crates_io_are_passed_on() {
    let double = Double::new();
    double.state().warnings = Some(json!({
        "invalid_categories": ["cats"], "invalid_badges": [], "other": ["careful", 1],
    }));
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 0, "{text}");
    for warning in ["cats", "careful"] {
        assert!(
            text.contains(&format!(
                "::warning::crates.io warns about lib 1.0.0: {warning}"
            )),
            "{text}"
        );
    }

    // An answer that is no JSON carries no warning.
    let double = Double::new();
    double.answer("PUT", "/api/api/v1/crates/new", 200, "fine");
    let file = handed.path().join("body");
    fs::write(&file, b"x").unwrap();
    assert!(
        double
            .settings(&handed)
            .crates_io
            .upload(&file)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn an_index_that_lists_another_checksum_or_nothing_fails_after_the_upload() {
    let double = Double::new();
    double.state().listed_cksum = Some("9".repeat(64));
    let handed = Handed::new();
    let bytes = handed.krate("lib", "lib", "1.0.0", "");

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [format!(
            "the index of crates.io lists lib 1.0.0 with the checksum {}, and the file uploaded \
             has {}",
            "9".repeat(64),
            sha256(&bytes)
        )
        .as_str()]
    );

    let double = Double::new();
    double.state().lists_uploads = false;
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [
            "the index of crates.io does not list lib 1.0.0 within 0 seconds. The uploads went \
             through; a re-run ends green once the index lists them."
        ]
    );
    let looks = double
        .calls()
        .iter()
        .filter(|call| *call == "GET /index/3/l/lib")
        .count();
    assert_eq!(looks, 2);
}

#[test]
fn an_index_that_refuses_or_answers_nonsense_is_named() {
    let double = Double::new();
    double.answer("GET", "/index/3/l/lib", 500, "broken");
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        ["The index of crates.io refused GET 3/l/lib with 500: broken"]
    );

    // A line that is no entry fails the stage: a version left out could be
    // the highest.
    for line in [
        "no json",
        "{}",
        "{\"name\": \"lib\", \"vers\": \"x\", \"cksum\": \"0\", \"yanked\": false}",
        "{\"name\": \"lib\", \"vers\": \"0.1.0\", \"yanked\": false}",
        "{\"name\": \"lib\", \"cksum\": \"0\", \"yanked\": false}",
        "{\"name\": \"lib\", \"vers\": \"0.1.0\", \"cksum\": \"0\"}",
    ] {
        let double = Double::new();
        double.answer(
            "GET",
            "/index/3/l/lib",
            200,
            &format!("{{\"name\": \"lib\", \"vers\": \"0.2.0\", \"cksum\": \"0\", \"yanked\": false}}\n\n{line}\n"),
        );
        let handed = Handed::new();
        handed.krate("lib", "lib", "1.0.0", "");
        let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));
        assert_eq!(code, 1, "{text}");
        assert_eq!(
            errors(&text),
            [format!(
                "the index of crates.io answered GET 3/l/lib with a line that is no entry of a \
                 version (`name`, `vers`, `cksum`, `yanked`): {line}"
            )
            .as_str()],
            "{line}"
        );
        assert!(!wrote(&double.calls()));
    }
}

#[test]
fn a_crates_io_nobody_answers_fails_the_stage() {
    let double = Double::new();
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let mut settings = double.settings(&handed);
    settings.crates_io.index = "http://127.0.0.1:9".to_owned();
    let (text, code) = stage(&[unit("lib", "1.0.0")], &settings);
    assert_eq!(code, 1, "{text}");
    assert!(
        errors(&text)[0].starts_with("curl failed on GET 3/l/lib"),
        "{text}"
    );

    let mut settings = double.settings(&handed);
    settings.crates_io.api = "http://127.0.0.1:9".to_owned();
    let (text, code) = stage(&[unit("lib", "1.0.0")], &settings);
    assert_eq!(code, 1, "{text}");
    assert!(
        errors(&text)[0].starts_with("curl failed on PUT api/v1/crates/new"),
        "{text}"
    );
}

#[test]
fn an_upload_that_cannot_be_written_fails_the_stage() {
    let double = Double::new();
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let mut settings = double.settings(&handed);
    settings.crates_io.scratch = handed.path().join("missing");

    let (text, code) = stage(&[unit("lib", "1.0.0")], &settings);

    assert_eq!(code, 1, "{text}");
    assert!(
        errors(&text)[0].starts_with("the upload of lib 1.0.0 cannot be written: "),
        "{text}"
    );
    assert!(!double.calls().iter().any(|call| call.starts_with("PUT")));
}

#[test]
fn the_paths_of_the_index_follow_the_length_of_the_name() {
    assert_eq!(crates_io::index_path("a"), "1/a");
    assert_eq!(crates_io::index_path("ab"), "2/ab");
    assert_eq!(crates_io::index_path("Abc"), "3/a/abc");
    assert_eq!(crates_io::index_path("Cargo"), "ca/rg/cargo");
    assert_eq!(crates_io::index_path("serde_json"), "se/rd/serde_json");
}

#[test]
fn a_unit_with_a_record_of_the_version_elsewhere_releases_nothing_and_uploads_nothing() {
    let double = Double::new();
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let mut records = records(&[]);
    records.tags.push(Tag {
        name: "lib-v1.0.0".to_owned(),
        commit: Some("f".repeat(40)),
    });

    let (text, code) = stage_with(&[unit("lib", "1.0.0")], &records, &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert!(double.calls().is_empty(), "{:?}", double.calls());
}

#[test]
fn an_index_that_fails_while_requirements_are_held_or_after_the_upload_fails_the_stage() {
    let double = Double::new();
    double.answer("GET", "/index/3/d/dep", 500, "broken");
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "[dependencies]\ndep = \"1\"\n");
    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        ["The index of crates.io refused GET 3/d/dep with 500: broken"]
    );
    assert!(!wrote(&double.calls()));

    // An answer that can pass is one more attempt of the wait.
    let double = Double::new();
    double.state().after_upload = Some((503, 1000));
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [
            "the index of crates.io does not list lib 1.0.0 within 0 seconds, and an answer \
             failed: The index of crates.io refused GET 3/l/lib with 503: down. The uploads went \
             through; a re-run ends green once the index lists them."
        ]
    );
    assert!(!double.calls().iter().any(|call| call.starts_with("PATCH")));

    // One that cannot fails at once.
    let double = Double::new();
    double.state().after_upload = Some((400, 1));
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        ["The index of crates.io refused GET 3/l/lib with 400: down"]
    );
}

#[test]
fn an_error_that_passes_during_the_wait_is_tried_again() {
    let double = Double::new();
    double.state().after_upload = Some((502, 2));
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let mut settings = double.settings(&handed);
    settings.crates_io.wait = Wait {
        within: Duration::from_secs(30),
        interval: Duration::ZERO,
    };
    let (text, code) = stage(&[unit("lib", "1.0.0")], &settings);
    assert_eq!(code, 0, "{text}");
    let looks = double
        .calls()
        .iter()
        .filter(|call| *call == "GET /index/3/l/lib")
        .count();
    assert_eq!(looks, 4, "{text}");
}

#[test]
fn branch_policies_that_cannot_be_read_fail_the_stage() {
    let double = Double::new();
    double.answer(
        "GET",
        "/github/repos/acme/crates/environments/stable/deployment-branch-policies?per_page=100&page=1",
        500,
        "{\"message\": \"broken\"}",
    );
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [
            "GitHub refused GET environments/stable/deployment-branch-policies?per_page=100&page=1 \
          with 500: broken"
        ]
    );
}

/// Whether the index of the double lists every crate of `crates` with the
/// checksum of its bytes.
fn lists(double: &Double, crates: &[(&str, &[u8])]) -> bool {
    crates.iter().all(|(name, bytes)| {
        double.state().index.get(*name).is_some_and(|lines| {
            lines
                .iter()
                .any(|line| line["vers"] == "1.0.0" && line["cksum"] == sha256(bytes))
        })
    })
}

/// How many times the double was asked to take a crate.
fn puts(double: &Double) -> usize {
    double
        .calls()
        .iter()
        .filter(|call| call.starts_with("PUT"))
        .count()
}

#[test]
fn all_crates_go_up_before_the_one_wait_for_the_index() {
    let double = Double::new();
    double.state().lists_uploads = false;
    let handed = Handed::new();
    let (units, _, _) = two(&handed);

    let (text, code) = stage(&units, &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    let calls = double.calls();
    let first_put = calls
        .iter()
        .position(|call| call.starts_with("PUT"))
        .unwrap();
    assert_eq!(calls[first_put + 1], "PUT /api/api/v1/crates/new");
    assert_eq!(
        errors(&text),
        [
            "the index of crates.io does not list lib 1.0.0, app 1.0.0 within 0 seconds. The \
             uploads went through; a re-run ends green once the index lists them."
        ]
    );
}

#[test]
fn no_upload_starts_once_the_time_for_uploads_has_passed() {
    let double = Double::new();
    let handed = Handed::new();
    let (units, lib, app) = two(&handed);
    let mut settings = double.settings(&handed);
    // The stage begins at nought, the first upload starts at 15 minutes, the
    // second would start at 30.
    settings.crates_io.clock = crates_io::Clock::stepping(Duration::from_mins(15));

    let (text, code) = stage(&units, &settings);

    assert_eq!(code, 1, "{text}");
    assert_eq!(puts(&double), 1);
    assert_eq!(
        errors(&text),
        [
            "app 1.0.0 is not uploaded: 30 minutes have passed since the stage began, and it \
             starts no upload after 25, since the token of Trusted Publishing lives 30 minutes. \
             What went up stands; a re-run takes up from there."
        ]
    );
    assert!(!double.calls().iter().any(|call| call.starts_with("PATCH")));

    // The re-run, with a new token and a new clock, uploads only what is
    // missing and ends green with both in the index.
    let (text, code) = stage(&units, &double.settings(&handed));
    assert_eq!(code, 0, "{text}");
    assert_eq!(puts(&double), 2);
    assert!(lists(&double, &[("lib", &lib), ("app", &app)]));
}

#[test]
fn a_re_run_after_a_refused_upload_takes_up_from_there() {
    let double = Double::new();
    let handed = Handed::new();
    let (units, lib, app) = two(&handed);
    // The first upload goes through, the second is refused.
    double.state().refuse_after = Some(1);

    let (text, code) = stage(&units, &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert_eq!(puts(&double), 2);
    assert!(!lists(&double, &[("app", &app)]));

    double.state().refuse_after = None;
    let (text, code) = stage(&units, &double.settings(&handed));
    assert_eq!(code, 0, "{text}");
    // lib is on crates.io already: only app goes up again.
    assert_eq!(puts(&double), 3);
    assert!(text.contains("component lib: crates.io holds lib 1.0.0 with the same checksum"));
    assert!(lists(&double, &[("lib", &lib), ("app", &app)]));
}

#[test]
fn a_re_run_after_the_wait_ran_out_uploads_nothing_twice() {
    let double = Double::new();
    double.state().lists_uploads = false;
    let handed = Handed::new();
    let (units, lib, app) = two(&handed);

    let (text, code) = stage(&units, &double.settings(&handed));
    assert_eq!(code, 1, "{text}");
    assert_eq!(puts(&double), 2);

    // The index catches up: the re-run finds both there and uploads nothing.
    double.holds("lib", "1.0.0", &sha256(&lib), false);
    double.holds("app", "1.0.0", &sha256(&app), false);
    let (text, code) = stage(&units, &double.settings(&handed));
    assert_eq!(code, 0, "{text}");
    assert_eq!(puts(&double), 2);

    // While it has not caught up, a re-run does not end green: crates.io
    // refuses the version it took already.
    let double = Double::new();
    double.state().lists_uploads = false;
    let (text, _) = stage(&units, &double.settings(&handed));
    assert!(!errors(&text).is_empty(), "{text}");
    double.state().refuse_after = Some(0);
    let (text, code) = stage(&units, &double.settings(&handed));
    assert_eq!(code, 1, "{text}");
}

#[test]
fn the_clock_of_the_computer_runs_from_its_first_reading() {
    let clock = crates_io::Clock::default();
    let first = clock.elapsed();
    assert!(first < Duration::from_secs(1));
    assert!(clock.elapsed() >= first);
    let stepping = crates_io::Clock::stepping(Duration::from_mins(1));
    assert_eq!(stepping.elapsed(), Duration::ZERO);
    assert_eq!(stepping.elapsed(), Duration::from_mins(1));
}

#[test]
fn a_unit_whose_release_is_published_asks_nothing_of_crates_io() {
    let double = Double::new();
    let handed = Handed::new();
    let (units, _, _) = two(&handed);
    for (id, tag) in [(1, "app-v1.0.0"), (2, "lib-v1.0.0")] {
        double.state().releases.push(json!({
            "id": id, "tag_name": tag, "draft": false, "upload_url": "x",
        }));
    }
    let mut settings = double.settings(&handed);
    settings.crates_io.token = None;

    // The re-run of a finished run: its artifacts are still there, it holds
    // no token, and it ends green without asking crates.io anything.
    let (text, code) = stage(&units, &settings);

    assert_eq!(code, 0, "{text}");
    assert!(
        double
            .calls()
            .iter()
            .all(|call| call == "GET /github/repos/acme/crates/releases?per_page=100&page=1"),
        "{:?}",
        double.calls()
    );
    assert!(text.contains(
        "component lib: the release lib-v1.0.0 is published already, so nothing goes to crates.io."
    ));
}

#[test]
fn a_release_that_is_not_published_any_more_when_the_stage_writes_uploads_nothing() {
    let double = Double::new();
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    double.state().releases.push(json!({
        "id": 1, "tag_name": "lib-v1.0.0", "draft": false, "upload_url": "x",
    }));
    // Between the decision and the write phase, the release is deleted.
    double.state().then = Some(Vec::new());

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(
            "component lib: the release lib-v1.0.0 is published already, so nothing goes to \
             crates.io."
        ),
        "{text}"
    );
    assert_eq!(
        errors(&text),
        [
            "component lib: the release lib-v1.0.0 was published when the stage decided what its \
             publish targets take, and is not published now, so it would be published without \
             them. Nothing is written; a re-run decides again."
        ]
    );
    let calls = double.calls();
    assert_eq!(puts(&double), 0, "{calls:?}");
    assert!(!wrote(&calls), "{calls:?}");
}

#[test]
fn a_unit_whose_release_is_a_draft_goes_the_whole_way() {
    let double = Double::new();
    let handed = Handed::new();
    let lib = handed.krate("lib", "lib", "1.0.0", "");
    double.state().releases.push(json!({
        "id": 1, "tag_name": "lib-v1.0.0", "draft": true, "upload_url": "x",
        "html_url": "https://github.example/1", "immutable": true,
    }));

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 0, "{text}");
    assert_eq!(puts(&double), 1);
    assert!(lists(&double, &[("lib", &lib)]));
    assert!(
        double
            .calls()
            .iter()
            .any(|call| call == "PATCH /github/repos/acme/crates/releases/1")
    );
}

#[test]
fn an_oversized_crate_is_refused_before_it_is_fetched_or_unpacked() {
    let limit = crate_file::Limits::RUN.file;
    let name = format!("crate-lib@1.0.0@{HEAD}");

    // The listing names an archive larger than a crate may be: it is not
    // fetched.
    let double = Double::new();
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    handed.run.borrow_mut().entry(501)["size_in_bytes"] = json!(limit + 1);

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [format!(
            "component lib: the artifact {name} is {} bytes, more than the {limit} its archive \
             may be",
            limit + 1
        )
        .as_str()]
    );
    assert!(
        !double.calls().iter().any(|call| call.contains("/zip")),
        "{:?}",
        double.calls()
    );

    // The entry of the archive declares more than a crate may be: it is not
    // unpacked.
    let double = Double::new();
    let handed = Handed::new();
    let archive = support::artifacts::zipped(&[("lib-1.0.0.crate", b"small")]);
    let central = archive
        .windows(4)
        .position(|window| window == b"PK\x01\x02")
        .unwrap();
    let mut lying = archive;
    lying[central + 24..central + 28]
        .copy_from_slice(&u32::try_from(limit + 1).unwrap().to_le_bytes());
    handed.run.borrow_mut().hand_on_archive(&name, lying);

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        errors(&text),
        [format!(
            "component lib: the archive of the artifact {name} holds lib-1.0.0.crate of {} \
             bytes, more than the {limit} it may be",
            limit + 1
        )
        .as_str()]
    );
}

#[test]
fn a_run_whose_one_artifact_is_the_crate_is_released() {
    // One unit builds, so the run hands on exactly one artifact, the crate.
    let double = Double::new();
    let handed = Handed::new();
    let lib = handed.krate("lib", "lib", "1.0.0", "");
    assert_eq!(handed.run.borrow().listing.len(), 1);

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 0, "{text}");
    assert_eq!(puts(&double), 1);
    assert!(lists(&double, &[("lib", &lib)]));
    assert!(
        text.contains("component lib: the crate lib 1.0.0 goes up to crates.io.\n"),
        "{text}"
    );
    assert!(
        double
            .calls()
            .iter()
            .any(|call| call == "PATCH /github/repos/acme/crates/releases/1")
    );
}

#[test]
fn a_listing_of_the_artifacts_that_cannot_be_read_stops_everything() {
    let double = Double::new();
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let listing = format!("/github/repos/{REPOSITORY}/{LISTING}");
    double.answer("GET", &listing, 500, r#"{"message": "down"}"#);

    let (text, code) = stage(&[unit("lib", "1.0.0")], &double.settings(&handed));

    assert_eq!(code, 1, "{text}");
    assert!(
        text.ends_with(&format!(
            "::error::the artifacts of the run {RUN} cannot be listed: GitHub refused GET \
             {LISTING} with 500: down\n"
        )),
        "{text}"
    );
    assert!(!wrote(&double.calls()), "{:?}", double.calls());
}

#[test]
fn a_unit_of_both_targets_has_the_releases_and_the_listing_read_once() {
    let double = Double::new();
    let handed = Handed::new();
    handed.krate("lib", "lib", "1.0.0", "");
    let mut settings = double.settings(&handed);
    // No token, so that the stage stops before anything is written.
    settings.crates_io.token = None;
    let units = [unit("lib", "1.0.0")];
    let both = [declared("lib")];
    let mut out = Vec::new();
    let mut console = Console::new(&mut out, true);
    let code = release::run(
        &units,
        &release::Declarations {
            assets: &both,
            crates: &both,
            ..release::Declarations::default()
        },
        &records(&[]),
        &settings,
        &mut console,
    );
    let code = console.end(code);
    let text = String::from_utf8(out).unwrap();

    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("component lib: the archives for lib-v1.0.0 are lib-1.0.0.crate.\n"),
        "{text}"
    );
    let calls = double.calls();
    let count = |wanted: &str| calls.iter().filter(|call| call.as_str() == wanted).count();
    assert_eq!(
        count("GET /github/repos/acme/crates/releases?per_page=100&page=1"),
        1,
        "{calls:?}"
    );
    assert_eq!(
        count(&format!("GET /github/repos/acme/crates/{LISTING}")),
        1,
        "{calls:?}"
    );
    assert!(!wrote(&calls), "{calls:?}");
}
