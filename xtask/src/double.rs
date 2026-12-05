//! A double of crates.io, of its sparse index and of the part of the GitHub
//! API the release stage calls, for the test cases of a publish target.
//!
//! It answers plain HTTP on the loopback address, in a thread of the xtask,
//! so that no request of a case reaches the network, and nothing is ever
//! published. It starts from what the case's [`DOUBLE`] file says crates.io
//! and the repository hold, and it keeps what the stage writes:
//!
//! - under `/github/repos/case/case/`: the releases (listed, created as a
//!   draft, published, shown), the tags, the notes, the environment `stable`
//!   with its deployment branch policy, and the artifacts of the run [`RUN`]
//!   alone: listed page by page (`page`, `per_page`), each with the size and
//!   the SHA-256 of its archive, and each archive's address, a redirect to
//!   `/storage/<number>`;
//! - under `/storage/`: the archive of each artifact, a ZIP archive that holds
//!   the file the build handed on, stored as it is;
//! - under `/api/v1/crates/new`: the publish call. It refuses a token other
//!   than the case's, a crate crates.io does not know (as Trusted Publishing
//!   does), and a version it holds; it reads the two lengths and takes the
//!   crate into its index with the SHA-256 of the file as `cksum`;
//! - under `/index/`: the sparse index, one line per version.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::Error;

/// The file in a case of a publish target that says what the doubles hold
/// when the release stage starts. It is not copied into the case's
/// repository.
pub const DOUBLE: &str = "double.toml";

/// The token the case hands the stage for crates.io.
pub const TOKEN: &str = "token-of-the-case";

/// The repository the GitHub double serves.
pub const REPOSITORY: &str = "case/case";

/// The number of the run whose artifacts the double serves.
pub const RUN: &str = "1";

/// What the case's [`DOUBLE`] says, and what the double keeps.
#[derive(Debug, Default)]
struct State {
    /// The deployment branch policy of the environment `stable`, as GitHub
    /// answers it; [`None`] when there is no such environment.
    environment: Option<Value>,
    /// The branch policies of the environment, by name.
    branches: Vec<String>,
    /// The lines of the index, by the name of the crate in small letters.
    crates: BTreeMap<String, Vec<Value>>,
    /// The releases, as GitHub lists them.
    releases: Vec<Value>,
    /// The artifacts of the run, each with the ZIP archive of its file, the
    /// first numbered 1.
    artifacts: Vec<(String, Vec<u8>)>,
    /// Where the double answers, for the address of an archive.
    address: String,
    /// Every call, as `METHOD path`.
    calls: Vec<String>,
}

/// A double, answering until it is dropped with the process.
pub struct Double {
    /// Where it answers, such as `http://127.0.0.1:4711`.
    pub address: String,
    state: Arc<Mutex<State>>,
}

impl Double {
    /// Starts a double from the text of a [`DOUBLE`] file. `artifacts` gives
    /// the SHA-256 of each crate the case's builds made, by its file name, for
    /// a version whose `cksum` is `"artifact"`.
    ///
    /// # Errors
    ///
    /// When the text is no TOML of the form [`DOUBLE`] takes, or no port is
    /// free on the loopback address.
    pub fn start(text: &str, artifacts: &BTreeMap<String, String>) -> Result<Self, Error> {
        Self::start_on("127.0.0.1:0", text, artifacts)
    }

    /// [`Double::start`] on the address `on`.
    ///
    /// # Errors
    ///
    /// As [`Double::start`], and when nothing can listen on `on`.
    pub fn start_on(
        on: &str,
        text: &str,
        artifacts: &BTreeMap<String, String>,
    ) -> Result<Self, Error> {
        let state = read(text, artifacts)?;
        let (listener, address) = TcpListener::bind(on)
            .and_then(|listener| {
                listener
                    .local_addr()
                    .map(|address| (listener, format!("http://{address}")))
            })
            .map_err(|error| Error::new(format!("the double cannot listen on {on}: {error}")))?;
        let state = Arc::new(Mutex::new(State {
            address: address.clone(),
            ..state
        }));
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &shared);
            }
        });
        Ok(Self { address, state })
    }

    /// Every call it answered, as `METHOD path`.
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .calls
            .clone()
    }

    /// Hands on an artifact of the run named `name` that holds the file
    /// `file` with these bytes, as a build hands it on.
    pub fn hand_on(&self, name: &str, file: &str, bytes: &[u8]) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .artifacts
            .push((name.to_owned(), zipped(file, bytes)));
    }
}

/// A ZIP archive that holds one file at its top, stored as it is, a plain
/// file readable by everyone: an artifact of one file, as
/// `actions/upload-artifact` packs it without compression.
#[must_use]
pub fn zipped(file: &str, bytes: &[u8]) -> Vec<u8> {
    let crc = crc32(bytes).to_le_bytes();
    let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_le_bytes();
    let name = file.as_bytes();
    let length = u16::try_from(name.len()).unwrap_or(u16::MAX).to_le_bytes();
    // Version 2.0, names in UTF-8, stored, 1980-01-01 00:00.
    let common = [
        &20_u16.to_le_bytes()[..],
        &0x0800_u16.to_le_bytes(),
        &0_u16.to_le_bytes(),
        &0_u16.to_le_bytes(),
        &0x0021_u16.to_le_bytes(),
        &crc,
        &size,
        &size,
        &length,
        &0_u16.to_le_bytes(),
    ]
    .concat();
    let mut archive = [&b"PK\x03\x04"[..], &common, name, bytes].concat();
    let directory = [
        &b"PK\x01\x02"[..],
        // Made on Unix, so that the mode below counts.
        &0x0314_u16.to_le_bytes(),
        &common,
        &0_u16.to_le_bytes(),
        &0_u16.to_le_bytes(),
        &0_u16.to_le_bytes(),
        &(0o100_644_u32 << 16).to_le_bytes(),
        &0_u32.to_le_bytes(),
        name,
    ]
    .concat();
    let offset = u32::try_from(archive.len())
        .unwrap_or(u32::MAX)
        .to_le_bytes();
    let length = u32::try_from(directory.len())
        .unwrap_or(u32::MAX)
        .to_le_bytes();
    archive.extend_from_slice(&directory);
    archive.extend_from_slice(
        &[
            &b"PK\x05\x06"[..],
            &0_u16.to_le_bytes(),
            &0_u16.to_le_bytes(),
            &1_u16.to_le_bytes(),
            &1_u16.to_le_bytes(),
            &length,
            &offset,
            &0_u16.to_le_bytes(),
        ]
        .concat(),
    );
    archive
}

/// The CRC-32 of ZIP.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// The state a [`DOUBLE`] file describes:
///
/// ```toml
/// token = false              # the run holds no token (read by the case)
///
/// [environment]              # the environment `stable`; none without it
/// branches = ["main"]        # custom branch policies, each a branch
/// # or: every-branch = true, or protected-branches = true
///
/// [[crate]]                  # a crate crates.io knows
/// name = "case-lib"
///
/// [[crate.versions]]         # each version it holds
/// vers   = "0.9.0"
/// cksum  = "<sha256>"        # or "artifact": that of the case's crate
/// yanked = false
/// ```
fn read(text: &str, artifacts: &BTreeMap<String, String>) -> Result<State, Error> {
    let table: toml::Table = text
        .parse()
        .map_err(|error| Error::new(format!("{DOUBLE} is no TOML: {error}")))?;
    let mut state = State::default();
    if let Some(environment) = table.get("environment").and_then(toml::Value::as_table) {
        let flag = |key: &str| environment.get(key).and_then(toml::Value::as_bool) == Some(true);
        state.branches = environment
            .get("branches")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(toml::Value::as_str)
            .map(ToOwned::to_owned)
            .collect();
        state.environment = Some(if flag("every-branch") {
            Value::Null
        } else {
            json!({
                "protected_branches": flag("protected-branches"),
                "custom_branch_policies": !flag("protected-branches"),
            })
        });
    }
    for krate in table
        .get("crate")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = krate
            .get("name")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| Error::new(format!("a [[crate]] of {DOUBLE} names no crate")))?;
        let mut lines = Vec::new();
        for version in krate
            .get("versions")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
        {
            let vers = version
                .get("vers")
                .and_then(toml::Value::as_str)
                .unwrap_or("");
            let given = version
                .get("cksum")
                .and_then(toml::Value::as_str)
                .unwrap_or("");
            let cksum = if given == "artifact" {
                artifacts
                    .get(&format!("{name}-{vers}.crate"))
                    .cloned()
                    .ok_or_else(|| {
                        Error::new(format!(
                            "{DOUBLE} takes the checksum of {name}-{vers}.crate, and no build of \
                             the case made it"
                        ))
                    })?
            } else {
                given.to_owned()
            };
            let yanked = version.get("yanked").and_then(toml::Value::as_bool) == Some(true);
            lines.push(json!({ "name": name, "vers": vers, "cksum": cksum, "yanked": yanked }));
        }
        state.crates.insert(name.to_lowercase(), lines);
    }
    Ok(state)
}

/// The SHA-256 of some bytes, in small hexadecimal digits.
#[must_use]
pub fn sha256(bytes: &[u8]) -> String {
    let mut text = String::new();
    for byte in Sha256::digest(bytes) {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// One request: its method, its path and its body.
struct Request {
    method: String,
    path: String,
    authorization: String,
    body: Vec<u8>,
}

/// Reads one request off a connection.
fn request(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut words = line.split_whitespace();
    let method = words.next()?.to_owned();
    let path = words.next()?.to_owned();
    let mut length = 0;
    let mut authorization = String::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(": ").unwrap_or((header, ""));
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.parse().ok()?,
            "authorization" => value.clone_into(&mut authorization),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        method,
        path,
        authorization,
        body,
    })
}

/// Answers one connection.
fn serve(mut stream: TcpStream, state: &Mutex<State>) {
    let Some(request) = request(&stream) else {
        return;
    };
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    state
        .calls
        .push(format!("{} {}", request.method, request.path));
    let (status, answer, location) = archive(&state, &request).unwrap_or_else(|| {
        let (status, answer) = route(&mut state, &request);
        (status, answer.into_bytes(), String::new())
    });
    drop(state);
    let location = if location.is_empty() {
        location
    } else {
        format!("Location: {location}\r\n")
    };
    let mut response = format!(
        "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         {location}Connection: close\r\n\r\n",
        answer.len()
    )
    .into_bytes();
    response.extend_from_slice(&answer);
    let _ = stream.write_all(&response);
}

/// The double's answer to a request for an artifact's archive: the redirect
/// of the API to its address, or the archive at that address. The status,
/// the body and the address of a redirect, empty for none.
fn archive(state: &State, request: &Request) -> Option<(u16, Vec<u8>, String)> {
    let path = request.path.as_str();
    let api = format!("/github/repos/{REPOSITORY}/actions/artifacts/");
    let (number, redirect) = match path.strip_prefix(&api) {
        Some(rest) => (rest.strip_suffix("/zip")?, true),
        None => (path.strip_prefix("/storage/")?, false),
    };
    let found = number
        .parse::<usize>()
        .ok()
        .and_then(|number| state.artifacts.get(number.checked_sub(1)?));
    Some(match (found, redirect) {
        (None, _) => (404, b"{\"message\":\"Not Found\"}".to_vec(), String::new()),
        (Some(_), true) => (
            302,
            Vec::new(),
            format!("{}/storage/{number}", state.address),
        ),
        (Some((_, archive)), false) => (200, archive.clone(), String::new()),
    })
}

/// An answer of crates.io that refuses, in its form.
fn refusal(status: u16, detail: &str) -> (u16, String) {
    (
        status,
        json!({ "errors": [{ "detail": detail }] }).to_string(),
    )
}

/// The double's answer to a request.
fn route(state: &mut State, request: &Request) -> (u16, String) {
    let path = request.path.as_str();
    if let Some(rest) = path.strip_prefix(&format!("/github/repos/{REPOSITORY}/")) {
        return github(state, &request.method, rest, &request.body);
    }
    if let Some(file) = path.strip_prefix("/index/") {
        let name = file.rsplit('/').next().unwrap_or_default();
        return match state.crates.get(name) {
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
    if request.method == "PUT" && path == "/api/v1/crates/new" {
        return publish(state, request);
    }
    (404, json!({ "message": "Not Found" }).to_string())
}

/// The publish call of crates.io.
fn publish(state: &mut State, request: &Request) -> (u16, String) {
    if request.authorization != TOKEN {
        return refusal(
            403,
            "The given API token does not match the format used by crates.io.",
        );
    }
    let body = &request.body;
    let length = |at: usize| -> Option<usize> {
        let mut bytes = [0; 4];
        bytes.copy_from_slice(body.get(at..at + 4)?);
        usize::try_from(u32::from_le_bytes(bytes)).ok()
    };
    let parsed = length(0).and_then(|json| {
        let metadata: Value = serde_json::from_slice(body.get(4..4 + json)?).ok()?;
        let size = length(4 + json)?;
        let file = body.get(8 + json..8 + json + size)?;
        (8 + json + size == body.len()).then(|| (metadata, sha256(file)))
    });
    let Some((metadata, cksum)) = parsed else {
        return refusal(400, "invalid upload request");
    };
    let name = metadata["name"].as_str().unwrap_or_default().to_owned();
    let vers = metadata["vers"].as_str().unwrap_or_default().to_owned();
    let Some(lines) = state.crates.get_mut(&name.to_lowercase()) else {
        return refusal(
            403,
            "Trusted Publishing tokens do not support creating new crates. Publish the crate \
             manually, first",
        );
    };
    if lines.iter().any(|line| line["vers"] == vers) {
        return refusal(400, &format!("crate version `{vers}` is already uploaded"));
    }
    lines.push(json!({ "name": name, "vers": vers, "cksum": cksum, "yanked": false }));
    (
        200,
        json!({ "warnings": { "invalid_categories": [], "invalid_badges": [], "other": [] } })
            .to_string(),
    )
}

/// The page of the run's artifacts that `query` asks for, by `page` and
/// `per_page`, as GitHub pages them: the first page and 30 artifacts a page
/// when the query names neither.
fn listing(state: &State, query: &str) -> (u16, String) {
    let parameter = |name: &str, default: usize| {
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(default)
    };
    let page = parameter("page", 1).max(1);
    let per_page = parameter("per_page", 30);
    let listed: Vec<Value> = state
        .artifacts
        .iter()
        .zip(1..)
        .skip((page - 1).saturating_mul(per_page))
        .take(per_page)
        .map(|((name, archive), id)| {
            json!({
                "id": id,
                "name": name,
                "size_in_bytes": archive.len(),
                "expired": false,
                "digest": format!("sha256:{}", sha256(archive)),
            })
        })
        .collect();
    (
        200,
        json!({ "total_count": state.artifacts.len(), "artifacts": listed }).to_string(),
    )
}

/// The GitHub API of the repository, below `repos/case/case/`.
fn github(state: &mut State, method: &str, path: &str, body: &[u8]) -> (u16, String) {
    let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    match (method, path) {
        ("GET", "releases") => (200, Value::Array(state.releases.clone()).to_string()),
        ("POST", "git/refs") => (201, json!({ "ref": body["ref"] }).to_string()),
        ("GET", run) if run == format!("actions/runs/{RUN}/artifacts") => listing(state, query),
        ("POST", "releases/generate-notes") => (200, json!({ "body": "The notes." }).to_string()),
        ("POST", "releases") => {
            let id = state.releases.len() + 1;
            let mut release = body;
            release["id"] = json!(id);
            release["upload_url"] = json!(format!("http://127.0.0.1:9/uploads/{id}{{?name}}"));
            release["html_url"] = json!(format!("https://github.example/{REPOSITORY}/{id}"));
            release["immutable"] = json!(true);
            state.releases.push(release.clone());
            (201, release.to_string())
        }
        ("GET", "environments/stable") => match &state.environment {
            None => (404, json!({ "message": "Not Found" }).to_string()),
            Some(policy) => (
                200,
                json!({ "name": "stable", "deployment_branch_policy": policy }).to_string(),
            ),
        },
        ("GET", "environments/stable/deployment-branch-policies") => {
            let policies: Vec<Value> = state
                .branches
                .iter()
                .map(|name| json!({ "name": name, "type": "branch" }))
                .collect();
            (
                200,
                json!({ "total_count": policies.len(), "branch_policies": policies }).to_string(),
            )
        }
        (method, release) => {
            let id = release
                .strip_prefix("releases/")
                .and_then(|id| id.parse::<usize>().ok())
                .and_then(|id| id.checked_sub(1));
            let Some(found) = id.and_then(|id| state.releases.get_mut(id)) else {
                return (404, json!({ "message": "Not Found" }).to_string());
            };
            if method == "PATCH"
                && let Some(fields) = body.as_object()
            {
                for (key, value) in fields {
                    found[key] = value.clone();
                }
            }
            (200, found.to_string())
        }
    }
}
