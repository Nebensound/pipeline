//! The publish target `ghcr` of the release stage on `main`.
//!
//! Nothing here reaches the network, and nothing is pushed anywhere: the
//! GitHub API, the storage of the artifacts and the container registry are
//! one double, a small HTTP server on the loopback address in a thread of the
//! test. The stage talks to it through the real curl, over plain HTTP, which
//! a run allows only to the loopback address. The image is an OCI layout the
//! test packs itself, handed on as an artifact of the run as the build
//! `docker` hands it on. Unix only: the gate runs on Linux.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use nebensound_repo::build::cargo_package::sha256;
use nebensound_repo::console::Console;
use nebensound_repo::names::ComponentName;
use nebensound_repo::path::RelativePath;
use nebensound_repo::release::ghcr::{self, Ghcr, Times};
use nebensound_repo::release::oci;
use nebensound_repo::release::{self, Declared, GitHub, Settings};
use nebensound_repo::repository::Records;
use nebensound_repo::{TagVersion, UnitName, UnitVersion};
use serde_json::{Value, json};
use support::artifacts::{LISTING, RUN, Run};

/// The token of the run.
const TOKEN: &str = "github-token-that-must-stay-secret";

/// The user the token of the run belongs to.
const USER: &str = "acme-bot";

/// The repository the double serves.
const REPOSITORY: &str = "acme/app";

/// The commit pushed.
const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

/// The name of the artifact of the repository at 1.0.0.
const ARTIFACT: &str = "container-.@1.0.0@0123456789abcdef0123456789abcdef01234567";

/// The media type of an image manifest.
const MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";

/// A digest of nothing the layouts here hold.
const OTHER: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";

/// The challenge of the registry, below its address.
const CHALLENGE: &str =
    r#"Bearer realm="{address}/token",service="registry.test",scope="repository:user/image:pull""#;

/// One call the double received.
#[derive(Debug, Clone)]
struct Request {
    method: String,
    path: String,
    host: String,
    authorization: Option<String>,
    content_type: Option<String>,
    /// The headers that say how the body comes: `Content-Length`, `Expect`
    /// and `Transfer-Encoding`, each where the request names it.
    length: Option<String>,
    expect: Option<String>,
    encoding: Option<String>,
    body: Vec<u8>,
}

/// An answer: its status, its headers and its body, and whether its head
/// announces the length of its body.
#[derive(Debug, Clone)]
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Answer {
    fn json(status: u16, body: &Value) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.to_string().into_bytes(),
        }
    }

    fn with(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    /// The answer as HTTP, with the connection closed after it. A head alone
    /// announces the length of the body it does not send.
    fn http(&self, head_only: bool) -> Vec<u8> {
        let mut head = format!(
            "HTTP/1.1 {} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
            self.status,
            self.body.len()
        );
        for (name, value) in &self.headers {
            let _ = write!(head, "{name}: {value}\r\n");
        }
        head.push_str("Connection: close\r\n\r\n");
        let mut bytes = head.into_bytes();
        if !head_only {
            bytes.extend_from_slice(&self.body);
        }
        bytes
    }
}

/// What the double does instead of its own answer.
#[derive(Debug, Clone)]
enum Canned {
    /// This answer.
    Answer(Answer),
    /// No answer at all: the connection is closed.
    Close,
    /// No answer for these seconds, the connection held open.
    Hang(u64),
}

/// What the double holds and has seen.
#[derive(Debug, Default)]
struct State {
    run: Run,
    address: String,
    releases: Vec<Value>,
    requests: Vec<Request>,
    /// Answers given instead of the double's own, by method and path without
    /// the query, one after the other; the last is given again.
    canned: BTreeMap<(String, String), VecDeque<Canned>>,
    /// The challenge `/v2/` answers with; none for a registry that asks for
    /// no token.
    challenge: Option<String>,
    /// The `expires_in` of a token; none to leave it out.
    expires_in: Option<u64>,
    /// The field of the answer the token stands in.
    token_field: String,
    /// How many tokens it handed out.
    tokens: usize,
    /// The blobs it holds, by digest.
    blobs: BTreeMap<String, Vec<u8>>,
    /// The manifests it holds, by digest.
    manifests: BTreeMap<String, Vec<u8>>,
    /// The tags, by image and tag.
    tags: BTreeMap<(String, String), String>,
    /// How many uploads it started.
    uploads: usize,
    /// The address of an upload, with `{address}` and `{id}` in it.
    location: String,
    /// The digest a push of a manifest is answered with instead of its own;
    /// empty to answer none.
    answered: Option<String>,
}

/// The API of GitHub, the storage of the artifacts and the registry.
struct Double {
    address: String,
    state: Arc<Mutex<State>>,
}

impl Double {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = format!("http://{}", listener.local_addr().expect("its address"));
        let state = Arc::new(Mutex::new(State {
            address: address.clone(),
            challenge: Some(CHALLENGE.replace("{address}", &address)),
            expires_in: Some(300),
            token_field: "token".to_owned(),
            location: "/v2/{name}/blobs/uploads/{id}?_state=s{id}".to_owned(),
            ..State::default()
        }));
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let shared = Arc::clone(&shared);
                thread::spawn(move || serve(stream.expect("a connection"), &shared));
            }
        });
        Self { address, state }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers a call with these, one after the other, the last again and
    /// again. `path` is the path without its query.
    fn answer(&self, method: &str, path: &str, answers: &[Canned]) {
        self.state().canned.insert(
            (method.to_owned(), path.to_owned()),
            answers.iter().cloned().collect(),
        );
    }

    /// Hands on an artifact of this name that holds these files.
    fn hand_on(&self, name: &str, files: &[(&str, &[u8])]) -> u64 {
        self.state().run.hand_on(name, files)
    }

    /// Hands on the image as the build `docker` hands it on.
    fn hand_on_image(&self, image: &Image) -> u64 {
        self.hand_on(ARTIFACT, &[("image.tar", &image.tar)])
    }

    /// Puts the image in the registry under these tags, as an earlier push
    /// did.
    fn holds(&self, image: &Image, tags: &[&str]) {
        let mut state = self.state();
        for (digest, bytes) in &image.blobs {
            state.blobs.insert(digest.clone(), bytes.clone());
        }
        state
            .manifests
            .insert(image.digest.clone(), image.manifest.clone());
        for tag in tags {
            state.tags.insert(
                (REPOSITORY.to_owned(), (*tag).to_owned()),
                image.digest.clone(),
            );
        }
    }

    /// Puts `tag` of the image `name` on `digest`.
    fn tag(&self, name: &str, tag: &str, digest: &str) {
        self.state()
            .tags
            .insert((name.to_owned(), tag.to_owned()), digest.to_owned());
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

    /// The calls of the registry, in order.
    fn registry(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|call| !call.contains("/github/") && !call.contains("/storage/"))
            .collect()
    }

    fn tags(&self) -> BTreeMap<(String, String), String> {
        self.state().tags.clone()
    }

    /// The settings of a run whose registry is the double.
    fn settings(&self) -> Settings {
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
                search_path: path.clone(),
                wait: release::crates_io::Wait::RUN,
                scratch: std::env::temp_dir(),
                uploads_within: release::crates_io::UPLOADS_WITHIN,
                clock: release::crates_io::Clock::default(),
            },
            pages: release::Pages {
                oidc: None,
                wait: release::pages::Wait::RUN,
            },
            ghcr: Ghcr {
                registry: self.address.clone(),
                user: USER.to_owned(),
                token: TOKEN.to_owned(),
                search_path: path,
                scratch: std::env::temp_dir(),
                times: Times::RUN,
            },
        }
    }
}

/// Answers one connection.
fn serve(mut stream: TcpStream, state: &Mutex<State>) {
    let mut reader = BufReader::new(stream.try_clone().expect("the stream twice"));
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut words = line.split_whitespace();
    let method = words.next().unwrap_or_default().to_owned();
    let path = words.next().unwrap_or_default().to_owned();
    let mut length = 0;
    let mut authorization = None;
    let mut content_type = None;
    let mut announced = None;
    let mut expect = None;
    let mut encoding = None;
    let mut host = String::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).is_err() {
            return;
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(": ").unwrap_or((header, ""));
        match name.to_ascii_lowercase().as_str() {
            "content-length" => {
                length = value.parse().expect("a length");
                announced = Some(value.to_owned());
            }
            "authorization" => authorization = Some(value.to_owned()),
            "content-type" => content_type = Some(value.to_owned()),
            "expect" => expect = Some(value.to_owned()),
            "transfer-encoding" => encoding = Some(value.to_owned()),
            "host" => value.clone_into(&mut host),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).expect("the body");
    let request = Request {
        method: method.clone(),
        path: path.clone(),
        host,
        authorization,
        content_type,
        length: announced,
        expect,
        encoding,
        body,
    };
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    state.requests.push(request.clone());
    let bare = path.split_once('?').map_or(path.as_str(), |(bare, _)| bare);
    let canned = state
        .canned
        .get_mut(&(method.clone(), bare.to_owned()))
        .map(|answers| {
            if answers.len() > 1 {
                answers.pop_front().expect("an answer")
            } else {
                answers.front().cloned().expect("an answer")
            }
        });
    let answer = match canned {
        Some(Canned::Close) => return,
        Some(Canned::Hang(seconds)) => {
            drop(state);
            thread::sleep(Duration::from_secs(seconds));
            return;
        }
        Some(Canned::Answer(answer)) => answer,
        None => route(&mut state, &request),
    };
    drop(state);
    let _ = stream.write_all(&answer.http(method == "HEAD"));
}

/// The double's own answer.
fn route(state: &mut State, request: &Request) -> Answer {
    let path = request.path.as_str();
    // Whatever repository a test names.
    if let Some(below) = path
        .strip_prefix("/github/repos/")
        .and_then(|rest| rest.splitn(3, '/').nth(2))
    {
        if let Some(answer) = state.run.answer(&state.address, &request.method, below) {
            return Answer {
                status: answer.status,
                headers: answer
                    .location
                    .map(|location| vec![("Location".to_owned(), location)])
                    .unwrap_or_default(),
                body: answer.body,
            };
        }
        return github(state, &request.method, below, &request.body);
    }
    if path.starts_with("/storage/") {
        let answer = state
            .run
            .answer(&state.address, &request.method, path)
            .expect("an archive");
        return Answer {
            status: answer.status,
            headers: Vec::new(),
            body: answer.body,
        };
    }
    if path.starts_with("/token") {
        return token(state, request);
    }
    registry(state, request)
}

/// The API of GitHub, below the repository.
fn github(state: &mut State, method: &str, path: &str, body: &[u8]) -> Answer {
    let request: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    match (method, path) {
        ("GET", "releases?per_page=100&page=1") => {
            Answer::json(200, &Value::Array(state.releases.clone()))
        }
        ("POST", "git/refs") => Answer::json(201, &json!({})),
        ("POST", "releases") => {
            let id = state.releases.len() + 1;
            let mut release = request;
            release["id"] = json!(id);
            release["upload_url"] = json!("http://127.0.0.1:9/uploads{?name}");
            release["html_url"] = json!(format!("https://github.example/{id}"));
            release["immutable"] = json!(true);
            state.releases.push(release.clone());
            Answer::json(201, &release)
        }
        (_, release) => {
            let id: usize = release.strip_prefix("releases/").unwrap().parse().unwrap();
            let found = &mut state.releases[id - 1];
            if let Some(fields) = request.as_object() {
                for (key, value) in fields {
                    found[key] = value.clone();
                }
            }
            Answer::json(200, found)
        }
    }
}

/// An error of the registry, in its form.
fn error(status: u16, code: &str, message: &str) -> Answer {
    Answer::json(
        status,
        &json!({ "errors": [{ "code": code, "message": message, "detail": {} }] }),
    )
}

/// The address the registry hands out its tokens at.
fn token(state: &mut State, request: &Request) -> Answer {
    let basic = format!(
        "Basic {}",
        ghcr::base64(format!("{USER}:{TOKEN}").as_bytes())
    );
    if request.authorization.as_deref() != Some(basic.as_str()) {
        return error(401, "UNAUTHORIZED", "authentication required");
    }
    if !request.path.contains("scope=repository%3Aacme%2Fapp") {
        return error(400, "DENIED", "no scope");
    }
    state.tokens += 1;
    let mut answer = json!({});
    answer[state.token_field.as_str()] = json!(format!("registry-token-{}", state.tokens));
    if let Some(expires_in) = state.expires_in {
        answer["expires_in"] = json!(expires_in);
    }
    Answer::json(200, &answer)
}

/// Percent-decodes a value of a query.
fn decoded(text: &str) -> String {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            out.push(u8::from_str_radix(&text[at + 1..at + 3], 16).unwrap());
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

/// The registry's own answer.
fn registry(state: &mut State, request: &Request) -> Answer {
    let (path, query) = request
        .path
        .split_once('?')
        .unwrap_or((request.path.as_str(), ""));
    if let Some(challenge) = &state.challenge {
        let issued = request
            .authorization
            .as_deref()
            .and_then(|value| value.strip_prefix("Bearer registry-token-"))
            .is_some();
        let upload = path.starts_with("/upload/");
        if !issued && !upload {
            return error(401, "UNAUTHORIZED", "authentication required")
                .with("WWW-Authenticate", challenge);
        }
    }
    if path == "/v2/" {
        return Answer::json(200, &json!({}));
    }
    if let Some(id) = path.strip_prefix("/upload/") {
        return put_blob(state, request, id, query);
    }
    let rest = path.strip_prefix("/v2/").expect("a path of the registry");
    if let Some((name, reference)) = rest.split_once("/manifests/") {
        let key = (name.to_owned(), reference.to_owned());
        return match request.method.as_str() {
            "HEAD" => match state.tags.get(&key) {
                Some(digest) => {
                    let length = state.manifests.get(digest).map_or(0, Vec::len);
                    Answer {
                        status: 200,
                        headers: vec![("Docker-Content-Digest".to_owned(), digest.clone())],
                        body: vec![b' '; length],
                    }
                }
                None => error(404, "MANIFEST_UNKNOWN", "manifest unknown"),
            },
            "PUT" => put_manifest(state, request, key),
            _ => error(405, "UNSUPPORTED", "unsupported"),
        };
    }
    if let Some((name, digest)) = rest.split_once("/blobs/") {
        if digest == "uploads/" && request.method == "POST" {
            state.uploads += 1;
            let location = state
                .location
                .replace("{address}", &state.address)
                .replace("{name}", name)
                .replace("{id}", &state.uploads.to_string());
            return Answer::json(202, &json!({})).with("Location", &location);
        }
        if let Some(id) = digest.strip_prefix("uploads/") {
            return put_blob(state, request, id, query);
        }
        return match state.blobs.get(digest) {
            Some(bytes) => Answer {
                status: 200,
                headers: vec![("Docker-Content-Digest".to_owned(), digest.to_owned())],
                body: bytes.clone(),
            },
            None => error(404, "BLOB_UNKNOWN", "blob unknown"),
        };
    }
    error(404, "NAME_UNKNOWN", "unknown")
}

/// The end of an upload: the blob put whole, with its digest in the query.
fn put_blob(state: &mut State, request: &Request, _id: &str, query: &str) -> Answer {
    let digest = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("digest="))
        .map(decoded)
        .unwrap_or_default();
    let own = format!("sha256:{}", sha256(&request.body));
    if digest != own {
        return error(400, "DIGEST_INVALID", "digest invalid");
    }
    state.blobs.insert(own.clone(), request.body.clone());
    Answer::json(201, &json!({})).with("Docker-Content-Digest", &own)
}

/// A manifest put under a tag: taken only when every blob it names is there.
fn put_manifest(state: &mut State, request: &Request, key: (String, String)) -> Answer {
    if request.content_type.as_deref() != Some(MANIFEST) {
        return error(400, "MANIFEST_INVALID", "wrong media type");
    }
    let manifest: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
    let named = std::iter::once(&manifest["config"])
        .chain(manifest["layers"].as_array().into_iter().flatten());
    for descriptor in named {
        let digest = descriptor["digest"].as_str().unwrap_or_default();
        if !state.blobs.contains_key(digest) {
            return error(400, "MANIFEST_BLOB_UNKNOWN", "blob unknown to registry");
        }
    }
    let digest = format!("sha256:{}", sha256(&request.body));
    state.manifests.insert(digest.clone(), request.body.clone());
    state.tags.insert(key, digest.clone());
    let answered = state.answered.clone().unwrap_or(digest);
    let answer = Answer::json(201, &json!({}));
    if answered.is_empty() {
        answer
    } else {
        answer.with("Docker-Content-Digest", &answered)
    }
}

// The layout of an image, as the build docker writes it.

/// An image: its layout as a tar, the digest and the bytes of its manifest,
/// and its blobs by digest.
#[derive(Debug, Clone)]
struct Image {
    tar: Vec<u8>,
    digest: String,
    manifest: Vec<u8>,
    blobs: Vec<(String, Vec<u8>)>,
}

/// One entry of a tar to pack.
enum Entry<'a> {
    File(&'a str, Vec<u8>),
    Folder(&'a str),
    Link(&'a str, &'a str),
    HardLink(&'a str, &'a str),
}

/// A tar of these entries.
fn tar(entries: &[Entry<'_>]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for entry in entries {
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o644);
        match entry {
            Entry::File(name, bytes) => {
                header.set_size(bytes.len() as u64);
                header.set_entry_type(tar::EntryType::Regular);
                builder
                    .append_data(&mut header, name, bytes.as_slice())
                    .unwrap();
            }
            Entry::Folder(name) => {
                header.set_size(0);
                header.set_entry_type(tar::EntryType::Directory);
                builder.append_data(&mut header, name, &[][..]).unwrap();
            }
            Entry::Link(name, target) | Entry::HardLink(name, target) => {
                header.set_size(0);
                header.set_entry_type(if matches!(entry, Entry::Link(..)) {
                    tar::EntryType::Symlink
                } else {
                    tar::EntryType::Link
                });
                builder.append_link(&mut header, name, target).unwrap();
            }
        }
    }
    builder.into_inner().unwrap()
}

fn digest_of(bytes: &[u8]) -> String {
    format!("sha256:{}", sha256(bytes))
}

fn blob_name(digest: &str) -> String {
    format!("blobs/sha256/{}", digest.strip_prefix("sha256:").unwrap())
}

/// The descriptor of a blob.
fn descriptor(media: &str, bytes: &[u8]) -> Value {
    json!({ "mediaType": media, "digest": digest_of(bytes), "size": bytes.len() })
}

/// The manifest of a configuration and these layers.
fn manifest_of(config: &[u8], layers: &[&[u8]]) -> Vec<u8> {
    let layers: Vec<Value> = layers
        .iter()
        .map(|layer| descriptor("application/vnd.oci.image.layer.v1.tar+gzip", layer))
        .collect();
    serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "mediaType": MANIFEST,
        "config": descriptor("application/vnd.oci.image.config.v1+json", config),
        "layers": layers,
    }))
    .unwrap()
}

/// The index of a layout that names this manifest.
fn index_of(manifest: &[u8]) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.index.v1+json",
        "manifests": [descriptor(MANIFEST, manifest)],
    }))
    .unwrap()
}

/// An image of a configuration and these layers, its layout as the build
/// writes it: folders, `oci-layout`, `index.json` and the blobs.
fn image(config: &[u8], layers: &[&[u8]]) -> Image {
    let manifest = manifest_of(config, layers);
    let digest = digest_of(&manifest);
    let mut blobs = vec![(digest_of(config), config.to_vec())];
    for layer in layers {
        if !blobs.iter().any(|(digest, _)| *digest == digest_of(layer)) {
            blobs.push((digest_of(layer), layer.to_vec()));
        }
    }
    let mut entries = vec![
        Entry::Folder("blobs/"),
        Entry::Folder("blobs/sha256/"),
        Entry::File("oci-layout", br#"{"imageLayoutVersion":"1.0.0"}"#.to_vec()),
        Entry::File("index.json", index_of(&manifest)),
    ];
    let names: Vec<String> = blobs
        .iter()
        .map(|(digest, _)| blob_name(digest))
        .chain([blob_name(&digest)])
        .collect();
    for (name, bytes) in names.iter().zip(
        blobs
            .iter()
            .map(|(_, bytes)| bytes.clone())
            .chain([manifest.clone()]),
    ) {
        entries.push(Entry::File(name, bytes));
    }
    Image {
        tar: tar(&entries),
        digest,
        manifest,
        blobs,
    }
}

/// The image the tests push: a configuration and two layers.
fn standard() -> Image {
    image(
        br#"{"architecture":"amd64","os":"linux"}"#,
        &[b"the first layer", b"the second layer"],
    )
}

// The stage.

/// The repository at 1.0.0, or at `version`.
fn unit_at(version: &str) -> UnitVersion {
    UnitVersion {
        name: UnitName::Repository,
        path: RelativePath::new(".").unwrap(),
        prefix: "v".to_owned(),
        current: TagVersion::parse(version),
        version: TagVersion::parse(version),
        recorded: false,
    }
}

/// The repository, publishing to ghcr from its build docker.
fn declared() -> Declared {
    ghcr::with_limit(vec![Declared {
        name: UnitName::Repository,
        path: RelativePath::new(".").unwrap(),
        build: "docker".to_owned(),
        produces: "container".to_owned(),
        targets: Vec::new(),
        package: None,
        signed: false,
        limit: None,
    }])
    .remove(0)
}

fn records() -> Records {
    Records {
        head: HEAD.to_owned(),
        tags: Vec::new(),
        holding_head: BTreeSet::default(),
        held_by_head: BTreeSet::default(),
    }
}

/// The stage on `units`, each publishing to ghcr: its log and its exit code.
fn stage_of(units: &[UnitVersion], declared: &[Declared], settings: &Settings) -> (String, u8) {
    let mut out = Vec::new();
    let mut console = Console::new(&mut out, true);
    let code = release::run(
        units,
        &release::Declarations {
            images: declared,
            ..release::Declarations::default()
        },
        &records(),
        settings,
        &mut console,
    );
    let code = console.end(code);
    (String::from_utf8(out).unwrap(), code)
}

/// The stage on the repository at 1.0.0.
fn stage(settings: &Settings) -> (String, u8) {
    stage_of(&[unit_at("1.0.0")], &[declared()], settings)
}

/// The errors of a log.
fn errors(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|line| line.strip_prefix("::error::"))
        .collect()
}

/// Whether the stage wrote anything, to GitHub or to the registry.
fn wrote(calls: &[String]) -> bool {
    calls
        .iter()
        .any(|call| !call.starts_with("GET ") && !call.starts_with("HEAD "))
}

/// The one error of a log.
fn the_error(text: &str) -> String {
    let found = errors(text);
    assert_eq!(found.len(), 1, "{text}");
    found[0].to_owned()
}

fn manifests(tag: &str) -> String {
    format!("/v2/{REPOSITORY}/manifests/{tag}")
}

fn blobs(digest: &str) -> String {
    format!("/v2/{REPOSITORY}/blobs/{digest}")
}

/// Every call of the registry carries the credential it may, and the
/// manifest goes as the layout holds it.
fn held_to_its_credentials_and_bytes(double: &Double, image: &Image) {
    // The token of the run goes to the address of the registry's tokens
    // alone, and every call of the registry carries the registry's token.
    for request in double.requests() {
        let basic = format!(
            "Basic {}",
            ghcr::base64(format!("{USER}:{TOKEN}").as_bytes())
        );
        if request.path.starts_with("/token") {
            assert_eq!(request.authorization.as_deref(), Some(basic.as_str()));
        } else if request.path.starts_with("/v2/") && request.path != "/v2/" {
            let carried = request.authorization.clone().unwrap_or_default();
            assert!(carried.starts_with("Bearer registry-token-"), "{request:?}");
        } else if !request.path.starts_with("/github/") {
            assert_eq!(request.authorization, None, "{request:?}");
        }
    }
    // The manifest goes as the layout holds it, byte for byte, as its type.
    let pushed: Vec<Request> = double
        .requests()
        .into_iter()
        .filter(|request| request.method == "PUT" && request.path.contains("/manifests/"))
        .collect();
    for request in &pushed {
        assert_eq!(request.body, image.manifest);
        assert_eq!(request.content_type.as_deref(), Some(MANIFEST));
    }
}

#[test]
fn the_image_that_was_tested_is_pushed_between_the_draft_and_the_published_release() {
    let double = Double::new();
    let image = standard();
    double.hand_on_image(&image);
    let summary = tempfile::NamedTempFile::new().unwrap();
    let mut settings = double.settings();
    settings.summary = Some(summary.path().to_path_buf());

    let (text, code) = stage(&settings);

    assert_eq!(code, 0, "{text}");
    let (config, first, second) = (&image.blobs[0].0, &image.blobs[1].0, &image.blobs[2].0);
    let token = "/token?service=registry.test&scope=repository%3Aacme%2Fapp%3Apull%2Cpush";
    let calls = double.calls();
    let github = |call: &str| call.replace("{r}", REPOSITORY);
    assert_eq!(
        calls,
        [
            github("GET /github/repos/{r}/releases?per_page=100&page=1"),
            github(&format!("GET /github/repos/{{r}}/{LISTING}")),
            github("GET /github/repos/{r}/actions/artifacts/501/zip"),
            "GET /storage/501".to_owned(),
            // Before anything is written: the tags the registry holds.
            "GET /v2/".to_owned(),
            format!("GET {token}"),
            format!("HEAD {}", manifests("1.0.0")),
            format!("HEAD {}", manifests(&format!("sha-{HEAD}"))),
            github("GET /github/repos/{r}/releases?per_page=100&page=1"),
            github("POST /github/repos/{r}/git/refs"),
            github("POST /github/repos/{r}/releases"),
            // The push, with a token of its own.
            "GET /v2/".to_owned(),
            format!("GET {token}"),
            format!("HEAD {}", blobs(config)),
            format!("POST /v2/{REPOSITORY}/blobs/uploads/"),
            format!(
                "PUT /v2/{REPOSITORY}/blobs/uploads/1?_state=s1&digest={}",
                config.replace(':', "%3A")
            ),
            format!("HEAD {}", blobs(first)),
            format!("POST /v2/{REPOSITORY}/blobs/uploads/"),
            format!(
                "PUT /v2/{REPOSITORY}/blobs/uploads/2?_state=s2&digest={}",
                first.replace(':', "%3A")
            ),
            format!("HEAD {}", blobs(second)),
            format!("POST /v2/{REPOSITORY}/blobs/uploads/"),
            format!(
                "PUT /v2/{REPOSITORY}/blobs/uploads/3?_state=s3&digest={}",
                second.replace(':', "%3A")
            ),
            // Each fixed tag asked for once more right before it is put.
            format!("HEAD {}", manifests("1.0.0")),
            format!("PUT {}", manifests("1.0.0")),
            format!("HEAD {}", manifests(&format!("sha-{HEAD}"))),
            format!("PUT {}", manifests(&format!("sha-{HEAD}"))),
            format!("PUT {}", manifests("latest")),
            github("PATCH /github/repos/{r}/releases/1"),
            github("GET /github/repos/{r}/releases/1"),
        ]
    );
    // The digest pushed is the digest of the manifest in the layout, under
    // the version, the commit and latest.
    let tags = double.tags();
    for tag in ["1.0.0", &format!("sha-{HEAD}"), "latest"] {
        assert_eq!(
            tags.get(&(REPOSITORY.to_owned(), tag.to_owned())),
            Some(&image.digest),
            "{tag}"
        );
    }
    assert_eq!(
        double.state().manifests.get(&image.digest),
        Some(&image.manifest)
    );
    for (digest, bytes) in &image.blobs {
        assert_eq!(double.state().blobs.get(digest), Some(bytes));
    }
    held_to_its_credentials_and_bytes(&double, &image);
    // The registry's tokens are masked before they are used, and no token is
    // printed anywhere else.
    assert!(text.contains("::add-mask::registry-token-1"), "{text}");
    assert!(text.contains("::add-mask::registry-token-2"), "{text}");
    assert!(!text.contains(TOKEN), "{text}");
    let host = double.address.strip_prefix("http://").unwrap();
    assert!(
        text.contains(&format!(
            "the repository: the image {} goes to {host}/{REPOSITORY} as 1.0.0, sha-{HEAD}, \
             latest.",
            image.digest
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "the repository: uploaded the blob {config} to {host}/{REPOSITORY}, 37 bytes."
        )),
        "{text}"
    );
    let pushed = format!(
        "the repository: pushed {host}/{REPOSITORY}@{}, 1.0.0, sha-{HEAD}, latest.",
        image.digest
    );
    assert!(text.contains(&pushed), "{text}");
    assert!(
        std::fs::read_to_string(summary.path())
            .unwrap()
            .contains(&format!("- {pushed}"))
    );
}

#[test]
fn a_re_run_completes_what_is_missing_and_changes_nothing_else() {
    // The first attempt wrote the version tag and the blobs and stopped.
    let double = Double::new();
    let image = standard();
    double.hand_on_image(&image);
    double.holds(&image, &["1.0.0"]);

    let (text, code) = stage(&double.settings());

    assert_eq!(code, 0, "{text}");
    let host = double.address.strip_prefix("http://").unwrap();
    assert!(
        text.contains(&format!(
            "the repository: {host}/{REPOSITORY}:1.0.0 stands on {} already.",
            image.digest
        )),
        "{text}"
    );
    for (digest, _) in &image.blobs {
        assert!(
            text.contains(&format!(
                "the repository: {host}/{REPOSITORY} holds the blob {digest} already."
            )),
            "{text}"
        );
    }
    let written: Vec<String> = double
        .registry()
        .into_iter()
        .filter(|call| call.starts_with("PUT ") || call.starts_with("POST "))
        .collect();
    assert_eq!(
        written,
        [
            format!("PUT {}", manifests(&format!("sha-{HEAD}"))),
            format!("PUT {}", manifests("latest")),
        ]
    );
}

#[test]
fn a_re_run_after_both_fixed_tags_moves_only_latest() {
    let double = Double::new();
    let image = standard();
    double.hand_on_image(&image);
    double.holds(&image, &["1.0.0", &format!("sha-{HEAD}")]);

    let (text, code) = stage(&double.settings());

    assert_eq!(code, 0, "{text}");
    let pushes: Vec<String> = double
        .registry()
        .into_iter()
        .filter(|call| !call.starts_with("GET "))
        .collect();
    // No blob is asked for: the registry holds the image under its tags.
    assert_eq!(
        pushes,
        [
            format!("HEAD {}", manifests("1.0.0")),
            format!("HEAD {}", manifests(&format!("sha-{HEAD}"))),
            format!("PUT {}", manifests("latest")),
        ]
    );
}

#[test]
fn a_pre_release_never_moves_latest() {
    let double = Double::new();
    let image = standard();
    double.hand_on(
        &ARTIFACT.replace("@1.0.0@", "@1.0.0-pre.2@"),
        &[("image.tar", &image.tar)],
    );

    let (text, code) = stage_of(&[unit_at("1.0.0-pre.2")], &[declared()], &double.settings());

    assert_eq!(code, 0, "{text}");
    let tags: Vec<String> = double.tags().into_keys().map(|(_, tag)| tag).collect();
    assert_eq!(tags, ["1.0.0-pre.2".to_owned(), format!("sha-{HEAD}")]);
    assert!(!double.registry().iter().any(|call| call.contains("latest")));

    // Once both are there, nothing is left to write: as after an attempt
    // that pushed and did not publish its release.
    double.state().releases.clear();
    let (text, code) = stage_of(&[unit_at("1.0.0-pre.2")], &[declared()], &double.settings());
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("no tag left to write."), "{text}");
}

#[test]
fn a_version_tag_on_another_digest_fails_by_name_before_anything_is_written() {
    for tag in ["1.0.0".to_owned(), format!("sha-{HEAD}")] {
        let double = Double::new();
        let image = standard();
        double.hand_on_image(&image);
        double.tag(REPOSITORY, &tag, OTHER);

        let (text, code) = stage(&double.settings());

        assert_eq!(code, 1, "{text}");
        let host = double.address.strip_prefix("http://").unwrap();
        assert_eq!(
            the_error(&text),
            format!(
                "the repository: the registry holds {host}/{REPOSITORY}:{tag} as {OTHER}, and \
                 the image of this run is {}. A tag of an image is written once and never moved, \
                 so nothing is released in this run. When an earlier attempt of this run pushed \
                 that image and failed, its release can still be a draft: a re-run of the failed \
                 job Publish alone takes that attempt's image again, while a re-run of all jobs \
                 builds the image anew under another digest and ends here. Delete that version \
                 of the package if nobody pulled it, and a re-run pushes this image; or raise \
                 minimum-version past it.",
                image.digest
            )
        );
        assert!(!wrote(&double.calls()), "{:?}", double.calls());
    }
}

#[test]
fn a_digest_the_registry_answers_that_is_not_the_image_fails_by_name() {
    for (answered, shown) in [(OTHER, OTHER), ("", "none")] {
        let double = Double::new();
        let image = standard();
        double.hand_on_image(&image);
        double.state().answered = Some(answered.to_owned());

        let (text, code) = stage(&double.settings());

        assert_eq!(code, 1, "{text}");
        let host = double.address.strip_prefix("http://").unwrap();
        assert_eq!(
            the_error(&text),
            format!(
                "the repository: The registry {host} answered PUT {} with the digest {shown}, \
                 and the image is {}: the registry does not hold the image that was tested \
                 under that tag",
                manifests("1.0.0"),
                image.digest
            )
        );
        // No release is published.
        assert!(!double.calls().iter().any(|call| call.starts_with("PATCH ")));
    }
}

#[test]
fn a_missing_image_artifact_fails_by_name() {
    let double = Double::new();

    let (text, code) = stage(&double.settings());

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        the_error(&text),
        format!(
            "the repository: the archive is missing: the run's builds handed on no artifact \
             {ARTIFACT}."
        )
    );
    assert!(double.registry().is_empty(), "{:?}", double.calls());
    assert!(!wrote(&double.calls()));
}

#[test]
fn an_artifact_that_holds_another_file_fails_by_name() {
    let double = Double::new();
    double.hand_on(ARTIFACT, &[("other.tar", &standard().tar)]);

    let (text, code) = stage(&double.settings());

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        the_error(&text),
        "the repository: the artifact of its build holds other.tar, and the build docker hands \
         on image.tar."
    );
    assert!(double.registry().is_empty());
}

#[test]
fn a_layout_that_is_not_the_build_s_fails_by_name_before_the_registry_is_asked() {
    let double = Double::new();
    double.hand_on(
        ARTIFACT,
        &[("image.tar", b"no tar at all, and not 512 bytes long")],
    );

    let (text, code) = stage(&double.settings());

    assert_eq!(code, 1, "{text}");
    let error = the_error(&text);
    assert!(
        error.starts_with(
            "the repository: the layout in image.tar is not the one the build docker writes: "
        ),
        "{error}"
    );
    assert!(double.registry().is_empty());
}

#[test]
fn an_image_name_a_registry_does_not_take_fails_by_name() {
    let double = Double::new();
    double.hand_on_image(&standard());
    let mut settings = double.settings();
    settings.github.repository = "acme/.dotfiles".to_owned();

    let (text, code) = stage(&settings);

    assert_eq!(code, 1, "{text}");
    let host = double.address.strip_prefix("http://").unwrap();
    assert_eq!(
        the_error(&text),
        format!(
            "the repository: {host}/acme/.dotfiles is no name a registry takes for an image: its \
             parts are small letters and digits, separated by one '.', one or two '_' or any \
             number of '-'."
        )
    );
}

#[test]
fn a_published_release_pushes_nothing_and_asks_nothing() {
    let double = Double::new();
    double.state().releases.push(json!({
        "id": 1, "tag_name": "v1.0.0", "draft": false,
        "upload_url": "http://127.0.0.1:9/uploads{?name}",
        "html_url": "https://github.example/1", "immutable": true,
    }));

    let (text, code) = stage(&double.settings());

    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains(
            "the repository: the release v1.0.0 is published already, so its image is not \
             pushed again."
        ),
        "{text}"
    );
    assert!(double.registry().is_empty());
}

#[test]
fn every_component_has_an_image_of_its_own() {
    let double = Double::new();
    let image = standard();
    let api = UnitName::Component(ComponentName::new("api").unwrap());
    double.hand_on(
        "container-api@2.0.0@0123456789abcdef0123456789abcdef01234567",
        &[("image.tar", &image.tar)],
    );
    let unit = UnitVersion {
        name: api.clone(),
        path: RelativePath::new("api").unwrap(),
        prefix: "api-v".to_owned(),
        current: TagVersion::parse("2.0.0"),
        version: TagVersion::parse("2.0.0"),
        recorded: false,
    };
    let declared = Declared {
        name: api.clone(),
        path: RelativePath::new("api").unwrap(),
        ..declared()
    };
    let mut settings = double.settings();
    settings.github.repository = "Acme/App".to_owned();

    let (text, code) = stage_of(&[unit], &[declared], &settings);

    assert_eq!(code, 0, "{text}");
    // In small letters, below the repository's, and the version without the
    // unit's prefix.
    let tags: Vec<(String, String)> = double.tags().into_keys().collect();
    assert_eq!(
        tags,
        [
            ("acme/app/api".to_owned(), "2.0.0".to_owned()),
            ("acme/app/api".to_owned(), "latest".to_owned()),
            ("acme/app/api".to_owned(), format!("sha-{HEAD}")),
        ]
    );
    assert_eq!(ghcr::image("Acme/App", &UnitName::Repository), "acme/app");
    assert_eq!(ghcr::image("Acme/App", &api), "acme/app/api");
}

#[test]
fn a_registry_that_asks_for_no_token_gets_none() {
    let double = Double::new();
    double.state().challenge = None;
    double.hand_on_image(&standard());

    let (text, code) = stage(&double.settings());

    assert_eq!(code, 0, "{text}");
    for request in double.requests() {
        if !request.path.starts_with("/github/") {
            assert_eq!(request.authorization, None, "{request:?}");
        }
    }
    assert!(!double.registry().iter().any(|call| call.contains("/token")));
}

#[test]
fn a_token_that_runs_out_is_fetched_again() {
    let double = Double::new();
    double.state().expires_in = Some(0);
    double.state().token_field = "access_token".to_owned();
    double.hand_on_image(&standard());

    let (text, code) = stage(&double.settings());

    assert_eq!(code, 0, "{text}");
    // One token for every call of the registry that carries one, and one for
    // each session.
    let tokens = double
        .registry()
        .iter()
        .filter(|call| call.contains("/token"))
        .count();
    let carried = double
        .registry()
        .iter()
        .filter(|call| call.contains(&format!("/v2/{REPOSITORY}/")))
        .count();
    assert_eq!(tokens, carried + 2, "{:?}", double.registry());

    // Without `expires_in`, a token lives a minute: one for each session.
    let double = Double::new();
    double.state().expires_in = None;
    double.hand_on_image(&standard());
    let (text, code) = stage(&double.settings());
    assert_eq!(code, 0, "{text}");
    let tokens = double
        .registry()
        .iter()
        .filter(|call| call.contains("/token"))
        .count();
    assert_eq!(tokens, 2);
}

/// The stage against a registry whose challenge is `challenge`: its one
/// error and the calls of the registry.
fn challenged(challenge: &str) -> (String, Vec<String>, String) {
    let double = Double::new();
    double.state().challenge = Some(challenge.replace("{address}", &double.address));
    double.hand_on_image(&standard());
    let (text, code) = stage(&double.settings());
    assert_eq!(code, 1, "{text}");
    let host = double.address.strip_prefix("http://").unwrap().to_owned();
    (the_error(&text), double.registry(), host)
}

#[test]
fn the_token_of_the_run_goes_to_the_registry_s_host_alone() {
    for realm in [
        "http://localhost:1/token",
        "{address}.example/token",
        "{address}@registry.example/token",
        "https://registry.example/token",
        "{address}",
        "{address}/to ken",
    ] {
        let (error, calls, host) = challenged(&format!("Bearer realm=\"{realm}\""));
        let address = format!("http://{host}");
        let shown = realm.replace("{address}", &address);
        assert_eq!(
            error,
            format!(
                "the repository: The registry {host} names {shown:?} to fetch its token from, \
                 which is not on {address}, and the token of the run goes to the registry's host \
                 alone"
            )
        );
        assert_eq!(calls, ["GET /v2/"]);
    }
}

#[test]
fn a_registry_that_asks_for_no_bearer_token_fails_by_name() {
    for challenge in [
        "",
        "Basic realm=\"{address}/token\"",
        "Bearer",
        "Bearer service=\"registry.test\"",
        "Bearer realm",
        "Bearer realm={address}/token",
        "Bearer realm=\"{address}/token",
    ] {
        let (error, calls, host) = challenged(challenge);
        let given = challenge.replace("{address}", &format!("http://{host}"));
        assert_eq!(
            error,
            format!(
                "the repository: The registry {host} answered GET /v2/ with 401 and asks for no \
                 bearer token: {given:?}"
            )
        );
        assert_eq!(calls, ["GET /v2/"]);
    }
}

#[test]
fn a_realm_with_a_query_and_without_a_service_is_asked_as_it_is() {
    let double = Double::new();
    double.state().challenge = Some(format!(
        "bearer REALM=\"{}/token?kind=push\" , scope=\"x\"",
        double.address
    ));
    double.hand_on_image(&standard());

    let (text, code) = stage(&double.settings());

    assert_eq!(code, 0, "{text}");
    assert!(
        double.registry().contains(
            &"GET /token?kind=push&scope=repository%3Aacme%2Fapp%3Apull%2Cpush".to_owned()
        ),
        "{:?}",
        double.registry()
    );
}

#[test]
fn a_token_the_registry_refuses_or_does_not_hand_out_fails_by_name() {
    let double = Double::new();
    double.hand_on_image(&standard());
    double.answer(
        "GET",
        "/token",
        &[Canned::Answer(error(
            403,
            "DENIED",
            "permission_denied: write_package",
        ))],
    );
    let (text, code) = stage(&double.settings());
    assert_eq!(code, 1, "{text}");
    let host = double.address.strip_prefix("http://").unwrap();
    assert_eq!(
        the_error(&text),
        format!(
            "the repository: The registry {host} refused GET the address of its token with 403. \
             The job Publish pushes with the token of the run, which can write packages only \
             where the job asks for packages: write"
        )
    );

    for answer in [
        json!({}),
        json!({ "token": "" }),
        json!({ "token": "a b" }),
        json!([1]),
    ] {
        let double = Double::new();
        double.hand_on_image(&standard());
        double.answer(
            "GET",
            "/token",
            &[Canned::Answer(Answer::json(200, &answer))],
        );
        let (text, code) = stage(&double.settings());
        assert_eq!(code, 1, "{text}");
        let host = double.address.strip_prefix("http://").unwrap();
        assert_eq!(
            the_error(&text),
            format!(
                "the repository: The registry {host} answered the request for a token without \
                 one"
            )
        );
    }
}

/// The stage with these answers of the registry: its one error, the
/// double, and the host of the registry.
fn answered(method: &str, path: &str, answers: &[Canned]) -> (String, Double, String) {
    let double = Double::new();
    double.hand_on_image(&standard());
    double.answer(method, path, answers);
    let (text, code) = stage(&double.settings());
    assert_eq!(code, 1, "{text}");
    let host = double.address.strip_prefix("http://").unwrap().to_owned();
    (the_error(&text), double, host)
}

/// What a registry may answer that the stage refuses: the method and the
/// path it answers, the answer, and the error, `{host}` for the registry's.
fn nonsense(config: &str) -> Vec<(&'static str, String, Canned, String)> {
    let uploads = format!("/v2/{REPOSITORY}/blobs/uploads/");
    vec![
        (
            "GET",
            "/v2/".to_owned(),
            Canned::Answer(Answer::json(503, &json!({ "message": "down" }))),
            "The registry {host} refused GET /v2/ with 503: {\"message\":\"down\"}".to_owned(),
        ),
        (
            "HEAD",
            manifests("1.0.0"),
            Canned::Answer(Answer::json(500, &json!({}))),
            format!(
                "The registry {{host}} refused HEAD {} with 500",
                manifests("1.0.0")
            ),
        ),
        (
            "HEAD",
            blobs(config),
            Canned::Answer(Answer::json(307, &json!({}))),
            format!(
                "The registry {{host}} refused HEAD {} with 307",
                blobs(config)
            ),
        ),
        (
            "POST",
            uploads.clone(),
            Canned::Answer(error(403, "DENIED", "permission denied")),
            format!("The registry {{host}} refused POST {uploads} with 403: permission denied"),
        ),
        (
            "POST",
            uploads.clone(),
            Canned::Answer(Answer::json(202, &json!({}))),
            format!(
                "The registry {{host}} answered POST {uploads} without the address of the upload"
            ),
        ),
        (
            "PUT",
            manifests("1.0.0"),
            Canned::Answer(error(
                400,
                "MANIFEST_BLOB_UNKNOWN",
                "blob unknown to registry",
            )),
            format!(
                "The registry {{host}} refused PUT {} with 400: blob unknown to registry",
                manifests("1.0.0")
            ),
        ),
        (
            "PUT",
            manifests("1.0.0"),
            Canned::Answer(Answer {
                status: 500,
                headers: Vec::new(),
                body: "x".repeat(400).into_bytes(),
            }),
            format!(
                "The registry {{host}} refused PUT {} with 500: {}",
                manifests("1.0.0"),
                "x".repeat(300)
            ),
        ),
        (
            "PUT",
            format!("/v2/{REPOSITORY}/blobs/uploads/1"),
            Canned::Answer(error(400, "DIGEST_INVALID", "digest invalid")),
            format!(
                "The registry {{host}} refused PUT the upload of {config} with 400: digest invalid"
            ),
        ),
        (
            "PUT",
            format!("/v2/{REPOSITORY}/blobs/uploads/1"),
            Canned::Answer(Answer::json(201, &json!({})).with("Docker-Content-Digest", OTHER)),
            format!(
                "The registry {{host}} answered the upload of {config} with the digest {OTHER}, \
                 and the blob is {config}"
            ),
        ),
    ]
}

#[test]
fn a_registry_that_refuses_or_answers_nonsense_fails_by_name() {
    let image = standard();
    let cases = nonsense(&image.blobs[0].0);
    for (method, path, answer, expected) in cases {
        let (error, _, host) = answered(method, &path, &[answer]);
        assert_eq!(
            error,
            format!("the repository: {}", expected.replace("{host}", &host)),
            "{method} {path}"
        );
    }
}

#[test]
fn a_tag_answered_without_a_digest_fails_by_name() {
    for answer in [
        Answer::json(200, &json!({})),
        Answer::json(200, &json!({})).with("Docker-Content-Digest", "sha256:ABC"),
    ] {
        let path = manifests("1.0.0");
        let (error, _, host) = answered("HEAD", &path, &[Canned::Answer(answer)]);
        assert_eq!(
            error,
            format!(
                "the repository: The registry {host} answered HEAD {path} without the digest of \
                 what the tag stands on"
            )
        );
    }
}

#[test]
fn an_upload_address_on_another_host_gets_no_credential() {
    // localhost is another host than 127.0.0.1 for the stage, though the
    // same double answers there.
    let double = Double::new();
    double.hand_on_image(&standard());
    let port = double.address.rsplit(':').next().unwrap().to_owned();
    double.state().location = format!("http://localhost:{port}/upload/{{id}}");

    let (text, code) = stage(&double.settings());

    assert_eq!(code, 0, "{text}");
    let uploads: Vec<Request> = double
        .requests()
        .into_iter()
        .filter(|request| request.path.starts_with("/upload/"))
        .collect();
    assert_eq!(uploads.len(), 3);
    for upload in uploads {
        assert_eq!(upload.host, format!("localhost:{port}"));
        assert_eq!(upload.authorization, None);
        assert!(upload.path.contains("?digest=sha256%3A"), "{}", upload.path);
    }

    // The same host, named in full, gets it.
    let double = Double::new();
    double.hand_on_image(&standard());
    double.state().location = "{address}/v2/{name}/blobs/uploads/{id}".to_owned();
    let (text, code) = stage(&double.settings());
    assert_eq!(code, 0, "{text}");
    for request in double.requests() {
        if request.method == "PUT" && request.path.contains("/blobs/uploads/") {
            assert!(request.authorization.is_some(), "{request:?}");
            assert!(request.path.contains("/1?digest=") || request.path.contains("?digest="));
        }
    }
}

#[test]
fn an_upload_address_that_is_not_one_fails_by_name_without_a_request() {
    let uploads = format!("/v2/{REPOSITORY}/blobs/uploads/");
    for (location, why) in [
        (
            "//registry.example/upload",
            "which is neither a path nor an address",
        ),
        ("upload/1", "which is neither a path nor an address"),
        (
            "/upload/1 x",
            "which holds white space or a control character",
        ),
        ("http://user@127.0.0.1:1/upload", "which names a user"),
        (
            "http://registry.example/upload",
            "on another host, and an upload goes there over https only",
        ),
    ] {
        let (error, double, host) = answered(
            "POST",
            &uploads,
            &[Canned::Answer(
                Answer::json(202, &json!({})).with("Location", location),
            )],
        );
        assert_eq!(
            error,
            format!(
                "the repository: The registry {host} answered POST {uploads} with the address of \
                 the upload {location:?}, {why}"
            )
        );
        let after: Vec<String> = double
            .registry()
            .into_iter()
            .skip_while(|call| !call.starts_with("POST "))
            .skip(1)
            .collect();
        assert!(after.is_empty(), "{after:?}");
    }
}

#[test]
fn an_https_upload_address_on_another_host_is_taken_without_a_credential() {
    // The double speaks no TLS, so curl fails, and nothing reaches the
    // network: the address is on the loopback address.
    let double = Double::new();
    double.hand_on_image(&standard());
    let port = double.address.rsplit(':').next().unwrap().to_owned();
    double.state().location = format!("https://localhost:{port}/upload/{{id}}");
    let mut settings = double.settings();
    settings.ghcr.times = Times { call: 60, blob: 2 };

    let (text, code) = stage(&settings);

    assert_eq!(code, 1, "{text}");
    let error = the_error(&text);
    assert!(
        error.starts_with("the repository: curl failed on PUT the upload of sha256:"),
        "{error}"
    );
}

#[test]
fn a_registry_that_hangs_or_breaks_off_fails_by_name_within_its_time() {
    let double = Double::new();
    double.hand_on_image(&standard());
    double.answer("HEAD", &manifests("1.0.0"), &[Canned::Hang(5)]);
    let mut settings = double.settings();
    settings.ghcr.times = Times { call: 1, blob: 1 };
    let started = std::time::Instant::now();
    let (text, code) = stage(&settings);
    assert_eq!(code, 1, "{text}");
    assert!(started.elapsed() < Duration::from_secs(5));
    let error = the_error(&text);
    assert!(
        error.starts_with(&format!(
            "the repository: curl failed on HEAD {}",
            manifests("1.0.0")
        )),
        "{error}"
    );

    let (error, _, _) = answered("GET", "/v2/", &[Canned::Close]);
    assert!(
        error.starts_with("the repository: curl failed on GET /v2/"),
        "{error}"
    );
}

#[test]
fn an_answer_larger_than_it_may_be_fails_by_name() {
    let (error, _, host) = answered(
        "GET",
        "/v2/",
        &[Canned::Answer(Answer {
            status: 200,
            headers: Vec::new(),
            body: vec![b'x'; 2 << 20],
        })],
    );
    assert_eq!(
        error,
        format!(
            "the repository: The registry {host} answered GET /v2/ with more than the 1048576 \
             bytes it may answer"
        )
    );
}

#[test]
fn a_folder_for_the_blobs_that_cannot_be_made_fails_by_name() {
    for held in [false, true] {
        let double = Double::new();
        let image = standard();
        double.hand_on_image(&image);
        if held {
            double.holds(&image, &["1.0.0", &format!("sha-{HEAD}")]);
        }
        let mut settings = double.settings();
        settings.ghcr.scratch = PathBuf::from("/nonexistent/folder/of/the/test");
        let (text, code) = stage(&settings);
        assert_eq!(code, 1, "{text}");
        let error = the_error(&text);
        let expected = if held {
            "the repository: its manifest cannot be written out: "
        } else {
            "the repository: no folder can be made for its blobs: "
        };
        assert!(error.starts_with(expected), "{error}");
    }
}

// The settings.

fn variables(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: BTreeMap<String, String> = pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    move |name| map.get(name).cloned()
}

const VARIABLES: &[(&str, &str)] = &[
    ("GITHUB_REPOSITORY", "acme/app"),
    ("GITHUB_API_URL", "https://api.github.com"),
    ("GITHUB_TOKEN", TOKEN),
    ("GITHUB_RUN_ID", "4711"),
];

#[test]
fn the_registry_is_ghcr_io_unless_a_double_on_the_loopback_address_stands_in() {
    let settings = Settings::read(&variables(VARIABLES), OsString::from("/usr/bin")).unwrap();
    assert_eq!(
        settings.ghcr,
        Ghcr {
            registry: "https://ghcr.io".to_owned(),
            user: "acme".to_owned(),
            token: TOKEN.to_owned(),
            search_path: OsString::from("/usr/bin"),
            scratch: std::env::temp_dir(),
            times: Times::RUN,
        }
    );
    assert_eq!(settings.ghcr.host(), "ghcr.io");
    // No `{:?}` puts the token in a log.
    let shown = format!("{:?}", settings.ghcr);
    assert!(!shown.contains(TOKEN) && shown.contains("***"), "{shown}");

    let mut pairs = VARIABLES.to_vec();
    pairs.extend([
        ("NEBENSOUND_GHCR_REGISTRY", "http://127.0.0.1:4711/"),
        ("GITHUB_ACTOR", "someone"),
    ]);
    let settings = Settings::read(&variables(&pairs), OsString::new()).unwrap();
    assert_eq!(settings.ghcr.registry, "http://127.0.0.1:4711");
    assert_eq!(settings.ghcr.host(), "127.0.0.1:4711");
    assert_eq!(settings.ghcr.user, "someone");

    for address in [
        "https://registry.example",
        "http://127.0.0.1:80@registry.example",
        "http://127.0.0.1",
    ] {
        let mut pairs = VARIABLES.to_vec();
        pairs.push(("NEBENSOUND_GHCR_REGISTRY", address));
        assert_eq!(
            Settings::read(&variables(&pairs), OsString::new()).expect_err("refused"),
            format!(
                "NEBENSOUND_GHCR_REGISTRY is {address:?}, and it may name only a loopback \
                 address of the computer with a port, such as http://127.0.0.1:4711, for a \
                 double of the registry in a test"
            )
        );
    }
}

#[test]
fn a_name_is_one_a_registry_takes() {
    for (name, valid) in [
        ("acme/app", true),
        ("acme/my.app_x/api", true),
        ("acme/a__b/c--d---e", true),
        ("acme/.github", false),
        ("acme/a___b", false),
        ("acme/a..b", false),
        ("acme/a-", false),
        ("acme//a", false),
        ("acme/a.-b", false),
        ("Acme/app", false),
        ("", false),
    ] {
        assert_eq!(ghcr::valid(name), valid, "{name}");
    }
}

#[test]
fn base64_is_the_standard_alphabet_with_padding() {
    for (plain, encoded) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
        ("acme:t?k>", "YWNtZTp0P2s+"),
    ] {
        assert_eq!(ghcr::base64(plain.as_bytes()), encoded, "{plain}");
    }
}

// The layout, read as data.

/// The layout of these entries, written to a file of its own.
fn layout_file(entries: &[Entry<'_>]) -> (tempfile::TempDir, PathBuf) {
    written(&tar(entries))
}

fn written(bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("image.tar");
    std::fs::write(&file, bytes).unwrap();
    (folder, file)
}

/// What reading a layout of these entries says.
fn refused(entries: &[Entry<'_>]) -> String {
    let (_folder, file) = layout_file(entries);
    oci::read(&file).expect_err("refused")
}

/// The entries of a layout with this index and these blobs.
fn with_index<'a>(index: &Value, blobs: &'a [(String, Vec<u8>)]) -> Vec<Entry<'a>> {
    let mut entries = vec![Entry::File(
        "index.json",
        serde_json::to_vec(index).unwrap(),
    )];
    for (name, bytes) in blobs {
        entries.push(Entry::File(name, bytes.clone()));
    }
    entries
}

#[test]
fn a_layout_is_read_where_it_lies() {
    let image = standard();
    let (folder, file) = written(&image.tar);
    let layout = oci::read(&file).unwrap();
    assert_eq!(layout.digest, image.digest);
    assert_eq!(layout.manifest, image.manifest);
    assert_eq!(layout.media_type, MANIFEST);
    let blobs: Vec<(String, u64)> = layout
        .blobs
        .iter()
        .map(|blob| (blob.digest.clone(), blob.size))
        .collect();
    let expected: Vec<(String, u64)> = image
        .blobs
        .iter()
        .map(|(digest, bytes)| (digest.clone(), bytes.len() as u64))
        .collect();
    assert_eq!(blobs, expected);
    // Nothing was unpacked beside it.
    let beside: Vec<_> = std::fs::read_dir(folder.path()).unwrap().collect();
    assert_eq!(beside.len(), 1);

    // A layer named twice is one blob; names may start with `./`.
    let twice = image_with_dot(br#"{"os":"linux"}"#, b"one layer");
    let (_folder, file) = written(&twice);
    assert_eq!(oci::read(&file).unwrap().blobs.len(), 2);
}

/// A layout whose names start with `./`, with one layer named twice.
fn image_with_dot(config: &[u8], layer: &[u8]) -> Vec<u8> {
    let manifest = manifest_of(config, &[layer, layer]);
    let names = [
        format!("./{}", blob_name(&digest_of(config))),
        format!("./{}", blob_name(&digest_of(layer))),
        format!("./{}", blob_name(&digest_of(&manifest))),
    ];
    tar(&[
        Entry::Folder("./"),
        Entry::File("./index.json", index_of(&manifest)),
        Entry::File(&names[0], config.to_vec()),
        Entry::File(&names[1], layer.to_vec()),
        Entry::File(&names[2], manifest.clone()),
    ])
}

#[test]
fn a_layout_cut_short_or_with_too_much_json_is_refused() {
    let image = standard();
    let at = image
        .tar
        .windows(16)
        .position(|window| window == b"the second layer")
        .unwrap();
    let (_folder, file) = written(&image.tar[..at + 4]);
    let name = blob_name(&image.blobs[2].0);
    assert_eq!(
        oci::read(&file).expect_err("refused"),
        format!("it ends inside {name:?}: 4 of its 16 bytes can be read")
    );

    // index.json as well.
    let index = tar(&[Entry::File("index.json", b"{\"manifests\": []}".to_vec())]);
    let (_folder, file) = written(&index[..520]);
    assert_eq!(
        oci::read(&file).expect_err("refused"),
        "it ends inside \"index.json\": 8 of its 17 bytes can be read"
    );

    // Blobs that read as JSON are kept in memory, 16 MiB of them at most.
    let blobs: Vec<(String, Vec<u8>)> = (0..5)
        .map(|at| {
            let mut bytes = vec![b' '; 4 << 20];
            bytes[0] = b'{';
            bytes[1] = b'0' + at;
            (blob_name(&digest_of(&bytes)), bytes)
        })
        .collect();
    assert_eq!(
        refused(&with_index(&json!({}), &blobs)),
        "its blobs that read as JSON are more than the 16777216 bytes it may hold"
    );
}

#[test]
fn a_layout_with_a_link_or_twice_the_same_name_is_refused() {
    assert_eq!(
        refused(&[Entry::Link("index.json", "/etc/passwd")]),
        "it holds \"index.json\", which is no plain file and no folder; a layout is read as \
         data, and no link in it is followed"
    );
    assert_eq!(
        refused(&[
            Entry::File("blobs/sha256/x", b"x".to_vec()),
            Entry::HardLink("index.json", "blobs/sha256/x"),
        ]),
        "it holds \"index.json\", which is no plain file and no folder; a layout is read as \
         data, and no link in it is followed"
    );
    assert_eq!(
        refused(&[
            Entry::File("index.json", b"{}".to_vec()),
            Entry::File("./index.json", b"{}".to_vec()),
        ]),
        "it holds two entries named \"index.json\""
    );
    let name = blob_name(&digest_of(b"x"));
    assert_eq!(
        refused(&[
            Entry::File(&name, b"x".to_vec()),
            Entry::File(&name, b"x".to_vec()),
        ]),
        format!("it holds two entries named {name:?}")
    );
}

#[test]
fn a_layout_of_too_many_entries_is_refused() {
    let names: Vec<String> = (0..=oci::ENTRIES).map(|at| format!("e{at}")).collect();
    let entries: Vec<Entry<'_>> = names.iter().map(|name| Entry::Folder(name)).collect();
    assert_eq!(
        refused(&entries),
        "it holds more than the 10000 entries it may"
    );
}

#[test]
fn a_file_that_is_no_tar_or_cannot_be_read_is_refused() {
    let (_folder, file) = written(&[7; 1024]);
    let error = oci::read(&file).expect_err("refused");
    assert!(error.starts_with("it does not read as a tar: "), "{error}");
    let error = oci::read(Path::new("/nonexistent/image.tar")).expect_err("refused");
    assert!(error.starts_with("it cannot be read: "), "{error}");
}

#[test]
fn an_index_that_is_not_the_build_s_is_refused() {
    assert_eq!(
        refused(&[Entry::File("oci-layout", b"{}".to_vec())]),
        "it holds no index.json"
    );
    assert_eq!(
        refused(&[Entry::File("index.json", vec![b' '; (1 << 20) + 1])]),
        "its index.json is 1048577 bytes, more than the 1048576 it may be"
    );
    let error = refused(&[Entry::File("index.json", b"{".to_vec())]);
    assert!(
        error.starts_with("its index.json does not read as JSON: "),
        "{error}"
    );
    let manifest = standard().manifest;
    for manifests in [
        json!([]),
        json!(null),
        json!([
            descriptor(MANIFEST, &manifest),
            descriptor(MANIFEST, &manifest)
        ]),
    ] {
        let count = manifests.as_array().map_or(0, Vec::len);
        assert_eq!(
            refused(&with_index(&json!({ "manifests": manifests }), &[])),
            format!("its index.json names {count} manifests, and the build writes exactly one")
        );
    }
    let index =
        json!({ "manifests": [descriptor("application/vnd.oci.image.index.v1+json", &manifest)] });
    assert_eq!(
        refused(&with_index(&index, &[])),
        "its index.json names a manifest of the type \"application/vnd.oci.image.index.v1+json\", \
         and the build writes one of the type application/vnd.oci.image.manifest.v1+json"
    );
}

#[test]
fn a_blob_that_is_not_the_one_its_digest_names_is_refused() {
    let config = br#"{"os":"linux"}"#.to_vec();
    let layer = b"the layer".to_vec();
    let manifest = manifest_of(&config, &[&layer]);
    let index = json!({ "manifests": [descriptor(MANIFEST, &manifest)] });
    let digest = digest_of(&manifest);
    let all = |manifest_bytes: Vec<u8>, config_bytes: Vec<u8>, layer_bytes: Vec<u8>| {
        vec![
            (blob_name(&digest), manifest_bytes),
            (blob_name(&digest_of(&config)), config_bytes),
            (blob_name(&digest_of(&layer)), layer_bytes),
        ]
    };

    // The manifest.
    let mut other = manifest.clone();
    other[0] = b' ';
    let blobs = all(other.clone(), config.clone(), layer.clone());
    assert_eq!(
        refused(&with_index(&index, &blobs)),
        format!("the manifest {digest} has the digest {}", digest_of(&other))
    );
    // A layer.
    let mut changed = layer.clone();
    changed[0] = b'T';
    let blobs = all(manifest.clone(), config.clone(), changed.clone());
    assert_eq!(
        refused(&with_index(&index, &blobs)),
        format!(
            "a layer {} has the digest {}",
            digest_of(&layer),
            digest_of(&changed)
        )
    );
    // A blob of another size than the manifest names.
    let blobs = all(
        manifest.clone(),
        config.clone(),
        b"the layer, longer".to_vec(),
    );
    assert_eq!(
        refused(&with_index(&index, &blobs)),
        format!(
            "it names a layer {} of 9 bytes, and the blob is 17 bytes",
            digest_of(&layer)
        )
    );
    // A blob that is not there.
    let blobs = vec![(blob_name(&digest), manifest.clone())];
    assert_eq!(
        refused(&with_index(&index, &blobs)),
        format!(
            "it names the configuration {}, and holds no blob of that digest",
            digest_of(&config)
        )
    );
}

#[test]
fn a_manifest_that_is_not_the_build_s_is_refused() {
    // Each manifest stands under its own digest, so that only what it says
    // is wrong.
    let manifest_says = |manifest: &Value| {
        let bytes = serde_json::to_vec(manifest).unwrap();
        let index = json!({ "manifests": [descriptor(MANIFEST, &bytes)] });
        let blobs = vec![(blob_name(&digest_of(&bytes)), bytes)];
        refused(&with_index(&index, &blobs))
    };
    let config = descriptor("application/vnd.oci.image.config.v1+json", b"{}");
    assert_eq!(
        manifest_says(
            &json!({ "mediaType": "application/vnd.docker.distribution.manifest.v2+json", "config": config, "layers": [] })
        ),
        "its manifest names itself of the type \"application/vnd.docker.distribution.manifest.v2+json\", and the index names it application/vnd.oci.image.manifest.v1+json"
    );
    assert_eq!(
        manifest_says(&json!({ "config": config })),
        "its manifest names no layers"
    );
    assert_eq!(
        manifest_says(&json!({ "config": { "digest": "sha256:ABC", "size": 2 }, "layers": [] })),
        "it names the configuration by \"sha256:ABC\", which is no SHA-256 digest"
    );
    assert_eq!(
        manifest_says(&json!({ "config": { "digest": "md5:abc", "size": 2 }, "layers": [] })),
        "it names the configuration by \"md5:abc\", which is no SHA-256 digest"
    );
    let digest = digest_of(b"{}");
    assert_eq!(
        manifest_says(&json!({ "config": { "digest": digest }, "layers": [] })),
        format!("it names the configuration {digest} without its size")
    );

    // Not JSON at all, or not to its end.
    for bytes in [b"not json".to_vec(), b"{ not json".to_vec(), Vec::new()] {
        let index = json!({ "manifests": [descriptor(MANIFEST, &bytes)] });
        let blobs = vec![(blob_name(&digest_of(&bytes)), bytes)];
        assert_eq!(
            refused(&with_index(&index, &blobs)),
            "its manifest does not read as JSON"
        );
    }

    // Larger than a registry takes.
    let bytes = vec![b' '; (4 << 20) + 1];
    let index = json!({ "manifests": [descriptor(MANIFEST, &bytes)] });
    let blobs = vec![(blob_name(&digest_of(&bytes)), bytes)];
    assert_eq!(
        refused(&with_index(&index, &blobs)),
        "its manifest is 4194305 bytes, more than the 4194304 it may be"
    );
}

#[test]
fn a_blob_is_copied_out_and_hashed_again() {
    let image = standard();
    let (folder, file) = written(&image.tar);
    let layout = oci::read(&file).unwrap();
    let to = folder.path().join("copied");
    oci::copy(&layout, &layout.blobs[1], &to).unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), image.blobs[1].1);

    // Not over a file that is there.
    let error = oci::copy(&layout, &layout.blobs[1], &to).expect_err("refused");
    assert!(
        error.starts_with(&format!("{} cannot be written: ", to.display())),
        "{error}"
    );

    // A layout changed since it was read.
    let mut changed = image.tar.clone();
    let at = changed
        .windows(15)
        .position(|window| window == b"the first layer")
        .unwrap();
    changed[at] = b'T';
    std::fs::write(&file, &changed).unwrap();
    let again = folder.path().join("again");
    let blob = &layout.blobs[1];
    assert_eq!(
        oci::copy(&layout, blob, &again).expect_err("refused"),
        format!(
            "a blob {} has the digest {}",
            blob.digest,
            digest_of(b"The first layer")
        )
    );

    // A layout cut short since it was read.
    std::fs::write(&file, &changed[..at + 3]).unwrap();
    assert_eq!(
        oci::copy(&layout, blob, &folder.path().join("short")).expect_err("refused"),
        format!(
            "a blob {} cannot be copied out whole: 3 of its 15 bytes",
            blob.digest
        )
    );

    // A layout that is gone.
    std::fs::remove_file(&file).unwrap();
    let error = oci::copy(&layout, blob, &folder.path().join("gone")).expect_err("refused");
    assert!(error.starts_with("it cannot be read: "), "{error}");
}

// Every call that fails, failing the stage by name.

#[test]
fn a_call_of_github_that_fails_before_the_registry_is_asked_fails_by_name() {
    for (path, said) in [
        (
            "/github/repos/acme/app/releases",
            "GitHub refused GET releases?per_page=100&page=1 with 500",
        ),
        (
            "/github/repos/acme/app/actions/runs/4711/artifacts",
            "the artifacts of the run 4711 cannot be listed: ",
        ),
    ] {
        let double = Double::new();
        double.hand_on_image(&standard());
        double.answer(
            "GET",
            path,
            &[Canned::Answer(Answer::json(
                500,
                &json!({ "message": "down" }),
            ))],
        );
        let (text, code) = stage(&double.settings());
        assert_eq!(code, 1, "{text}");
        assert!(the_error(&text).starts_with(said), "{text}");
        assert!(double.registry().is_empty());
    }
}

#[test]
fn a_registry_that_breaks_off_a_call_fails_by_name() {
    let image = standard();
    for (method, path) in [
        ("GET", "/token".to_owned()),
        ("HEAD", manifests("1.0.0")),
        ("HEAD", blobs(&image.blobs[0].0)),
        ("POST", format!("/v2/{REPOSITORY}/blobs/uploads/")),
        ("PUT", manifests("1.0.0")),
    ] {
        let (error, _, _) = answered(method, &path, &[Canned::Close]);
        let shown = if path == "/token" {
            "the address of its token".to_owned()
        } else {
            path.clone()
        };
        assert!(
            error.starts_with(&format!("the repository: curl failed on {method} {shown}")),
            "{error}"
        );
    }
}

#[test]
fn a_registry_that_fails_when_the_push_starts_or_a_token_is_fetched_again_fails_by_name() {
    // The registry answers in time to decide, and fails at the push.
    let double = Double::new();
    double.hand_on_image(&standard());
    let challenge = double.state().challenge.clone().unwrap();
    double.answer(
        "GET",
        "/v2/",
        &[
            Canned::Answer(error(401, "UNAUTHORIZED", "x").with("WWW-Authenticate", &challenge)),
            Canned::Answer(Answer::json(503, &json!({ "message": "down" }))),
        ],
    );
    let (text, code) = stage(&double.settings());
    assert_eq!(code, 1, "{text}");
    let host = double.address.strip_prefix("http://").unwrap();
    assert_eq!(
        the_error(&text),
        format!(
            "the repository: The registry {host} refused GET /v2/ with 503: {{\"message\":\"down\"}}"
        )
    );
    // The tags and the draft were written; no release is published.
    assert!(!double.calls().iter().any(|call| call.starts_with("PATCH ")));

    // A token that runs out, and the registry refuses the next.
    let double = Double::new();
    double.hand_on_image(&standard());
    double.answer(
        "GET",
        "/token",
        &[
            Canned::Answer(Answer::json(
                200,
                &json!({ "token": "registry-token-1", "expires_in": 0 }),
            )),
            Canned::Answer(error(500, "UNAVAILABLE", "token service down")),
        ],
    );
    let (text, code) = stage(&double.settings());
    assert_eq!(code, 1, "{text}");
    let host = double.address.strip_prefix("http://").unwrap();
    assert!(
        the_error(&text).starts_with(&format!(
            "the repository: The registry {host} refused GET the address of its token with 500."
        )),
        "{text}"
    );
}

#[test]
fn an_answer_without_a_status_fails_by_name() {
    let double = Double::new();
    double.hand_on_image(&standard());
    let folder = tempfile::tempdir().unwrap();
    support::program::executable(
        &folder.path().join("curl"),
        "#!/bin/sh\ncat > /dev/null\nprintf 'no status'\n",
    );
    let mut settings = double.settings();
    settings.ghcr.search_path = folder.path().as_os_str().to_owned();
    let (text, code) = stage(&settings);
    assert_eq!(code, 1, "{text}");
    let host = double.address.strip_prefix("http://").unwrap();
    assert_eq!(
        the_error(&text),
        format!("the repository: The registry {host} answered GET /v2/ without a status")
    );
}

#[test]
fn a_variable_of_the_registry_with_a_control_character_is_refused() {
    for name in ["NEBENSOUND_GHCR_REGISTRY", "GITHUB_ACTOR"] {
        let mut pairs = VARIABLES.to_vec();
        pairs.push((name, "a\u{1}b"));
        assert_eq!(
            Settings::read(&variables(&pairs), OsString::new()).expect_err("refused"),
            format!("{name} holds a control character")
        );
    }
}

#[test]
fn a_refusal_of_the_token_address_names_nothing_of_its_answer() {
    // A token in an answer that is no success is never masked, so nothing of
    // the answer reaches the log.
    let double = Double::new();
    double.hand_on_image(&standard());
    double.answer(
        "GET",
        "/token",
        &[Canned::Answer(Answer::json(
            201,
            &json!({ "token": "a-token-that-must-not-be-shown" }),
        ))],
    );
    let (text, code) = stage(&double.settings());
    assert_eq!(code, 1, "{text}");
    assert!(!text.contains("a-token-that-must-not-be-shown"), "{text}");
    let host = double.address.strip_prefix("http://").unwrap();
    assert!(
        the_error(&text).starts_with(&format!(
            "the repository: The registry {host} refused GET the address of its token with 201. "
        )),
        "{text}"
    );
}

#[test]
fn a_fixed_tag_is_asked_for_again_right_before_it_is_put() {
    let image = standard();
    let path = manifests("1.0.0");
    let absent = Canned::Answer(error(404, "MANIFEST_UNKNOWN", "manifest unknown"));

    // Pushed meanwhile as this very image: left as it stands.
    let double = Double::new();
    double.hand_on_image(&image);
    double.answer(
        "HEAD",
        &path,
        &[
            absent.clone(),
            Canned::Answer(
                Answer::json(200, &json!({})).with("Docker-Content-Digest", &image.digest),
            ),
        ],
    );
    let (text, code) = stage(&double.settings());
    assert_eq!(code, 0, "{text}");
    let host = double.address.strip_prefix("http://").unwrap();
    assert!(
        text.contains(&format!(
            "the repository: {host}/{REPOSITORY}:1.0.0 stands on {} already.",
            image.digest
        )),
        "{text}"
    );
    let puts: Vec<String> = double
        .registry()
        .into_iter()
        .filter(|call| call.starts_with("PUT ") && call.contains("/manifests/"))
        .collect();
    assert_eq!(
        puts,
        [
            format!("PUT {}", manifests(&format!("sha-{HEAD}"))),
            format!("PUT {}", manifests("latest")),
        ]
    );

    // The second question fails: nothing is put.
    let double = Double::new();
    double.hand_on_image(&image);
    double.answer("HEAD", &path, &[absent.clone(), Canned::Close]);
    let (text, code) = stage(&double.settings());
    assert_eq!(code, 1, "{text}");
    assert!(
        the_error(&text).starts_with(&format!("the repository: curl failed on HEAD {path}")),
        "{text}"
    );
    assert!(
        !double
            .calls()
            .iter()
            .any(|call| call.starts_with("PUT ") && call.contains("/manifests/")),
        "{:?}",
        double.calls()
    );

    // Pushed meanwhile as another image: nothing more is written.
    let double = Double::new();
    double.hand_on_image(&image);
    double.answer(
        "HEAD",
        &path,
        &[
            absent,
            Canned::Answer(Answer::json(200, &json!({})).with("Docker-Content-Digest", OTHER)),
        ],
    );
    let (text, code) = stage(&double.settings());
    assert_eq!(code, 1, "{text}");
    let host = double.address.strip_prefix("http://").unwrap();
    assert_eq!(
        the_error(&text),
        format!(
            "the repository: the registry holds {host}/{REPOSITORY}:1.0.0 as {OTHER} since the \
             stage decided, and the image of this run is {}. Something else pushed it \
             meanwhile; a tag of an image is written once and never moved, so nothing more is \
             written",
            image.digest
        )
    );
    assert!(
        !double.calls().iter().any(|call| (call.starts_with("PUT ")
            && call.contains("/manifests/"))
            || call.starts_with("PATCH ")),
        "{:?}",
        double.calls()
    );
}

#[test]
fn a_blob_and_a_manifest_go_as_the_file_holds_them_with_their_length() {
    // A layer larger than curl's threshold for `Expect: 100-continue`.
    let layer = vec![7_u8; 3 << 20];
    let image = image(br#"{"os":"linux"}"#, &[&layer]);
    let double = Double::new();
    double.hand_on_image(&image);

    let (text, code) = stage(&double.settings());

    assert_eq!(code, 0, "{text}");
    let puts: Vec<Request> = double
        .requests()
        .into_iter()
        .filter(|request| request.method == "PUT" && request.path.starts_with("/v2/"))
        .collect();
    let digest = digest_of(&layer);
    let blob = puts
        .iter()
        .find(|request| request.path.contains(&digest.replace(':', "%3A")))
        .expect("the upload of the layer");
    assert_eq!(blob.body, layer);
    assert_eq!(blob.length, Some(layer.len().to_string()));
    assert_eq!(
        blob.content_type.as_deref(),
        Some("application/octet-stream")
    );
    for request in &puts {
        assert_eq!(request.expect, None, "{request:?}");
        assert_eq!(request.encoding, None, "{request:?}");
        assert_eq!(request.length, Some(request.body.len().to_string()));
    }
    let manifest = puts
        .iter()
        .find(|request| request.path == manifests("1.0.0"))
        .unwrap();
    assert_eq!(manifest.body, image.manifest);
}

/// A tar of one header of `kind` that names `size` bytes, without them.
fn extension_header(kind: tar::EntryType, size: u64) -> Vec<u8> {
    let mut header = tar::Header::new_gnu();
    header.set_path("././@LongLink").unwrap();
    header.set_entry_type(kind);
    header.set_size(size);
    header.set_mode(0o644);
    header.set_cksum();
    header.as_bytes().to_vec()
}

#[test]
fn an_extension_header_is_refused_before_a_byte_of_it_is_read() {
    // Through a pipe that delivers the header and then nothing: a reading
    // that took in what the header names would wait for a gigabyte that
    // never comes.
    for (kind, what) in [
        (tar::EntryType::GNULongName, "a GNU long name"),
        (tar::EntryType::GNULongLink, "a GNU long link"),
        (tar::EntryType::XHeader, "a pax header"),
        (tar::EntryType::XGlobalHeader, "a global pax header"),
    ] {
        let folder = tempfile::tempdir().unwrap();
        let pipe = folder.path().join("image.tar");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap();
        assert!(made.success());
        let (done, finished) = std::sync::mpsc::channel::<()>();
        let writing = pipe.clone();
        let writer = thread::spawn(move || {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .open(&writing)
                .unwrap();
            file.write_all(&extension_header(kind, 1 << 30)).unwrap();
            // Held open, and nothing more, until the reading ended.
            let _ = finished.recv_timeout(Duration::from_secs(30));
        });
        let (sent, result) = std::sync::mpsc::channel();
        let reading = pipe.clone();
        thread::spawn(move || {
            let _ = sent.send(oci::read(&reading));
        });
        let said = result
            .recv_timeout(Duration::from_secs(10))
            .expect("the reading ends without the bytes the header names");
        let _ = done.send(());
        writer.join().unwrap();
        assert_eq!(
            said.expect_err("refused"),
            format!(
                "it holds {what} of 1073741824 bytes, which the build docker does not write; a \
                 layout is read with the names and sizes its headers of 512 bytes hold, and \
                 nothing extends them"
            )
        );
    }
}

#[test]
fn a_name_is_shown_by_its_first_hundred_bytes() {
    let long = format!("{}/{}", "p".repeat(150), "n".repeat(99));
    let error = refused(&[Entry::Link(&long, "x")]);
    let shown = format!("{:?}", &long[..100]);
    assert_eq!(
        error,
        format!(
            "it holds {shown}, which is no plain file and no folder; a layout is read as data, \
             and no link in it is followed"
        )
    );
}
