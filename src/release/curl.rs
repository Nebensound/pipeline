//! One request through curl, for every service the release stage calls:
//! GitHub, the storage GitHub keeps the artifacts of a run in, the registry
//! and the index of crates.io, and the container registry.
//!
//! The tool links no HTTP or TLS library: like the downloads of `setup`, every
//! request goes through curl, which the runners of GitHub bring. A token never
//! stands on curl's command line, which a process list shows, and never in
//! what the tool prints: curl reads the whole request, a token's header among
//! it, as its configuration from standard input. Its command line is
//! `curl --disable --config -` and nothing else, so no `.curlrc` of the
//! computer changes the request either.

use std::ffi::OsStr;
use std::io::{self, Read, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::setup::find;

/// What a request sends.
pub enum Body<'a> {
    /// Nothing.
    None,
    /// JSON.
    Json(&'a Value),
    /// The bytes of a file, which curl reads itself.
    File(&'a Path),
    /// The bytes of a file, which curl reads itself, sent as the media type
    /// given.
    Media(&'a Path, &'a str),
}

/// Where a request goes and how: what every request of one service shares.
pub struct Service<'a> {
    /// How the service is named in what the stage says, such as `GitHub`.
    pub name: &'a str,
    /// Where curl is looked for: the `PATH`.
    pub search_path: &'a OsStr,
    /// The protocols a request may use, in the form curl's `--proto` takes.
    pub protocols: &'a str,
    /// The headers of every request, each as `Name: value`.
    pub headers: &'a [String],
    /// How long a request may take at most, in seconds, the transfer
    /// included.
    pub max_time: u64,
    /// Whether the address carries a secret, as a signed address does. Then
    /// a failure names curl's exit status alone and leaves out curl's own
    /// message, which can name the address.
    pub secret_address: bool,
}

/// How long curl may take to connect, in seconds.
pub const CONNECT_TIMEOUT: u64 = 15;

/// The names of the loopback address of the computer that an address may
/// carry as its host.
const LOOPBACK: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];

/// Whether `address` is a loopback address of the computer with a port, read
/// as a whole: `http://` or `https://`, a host among `127.0.0.1`,
/// `localhost` and `[::1]` with nothing before it, a port of digits, and at
/// most a path after it, with no query, no fragment and no white space. So
/// nothing before or after the host can name another one, as
/// `http://127.0.0.1:80@registry.example` names `registry.example`.
#[must_use]
pub fn loopback(address: &str) -> bool {
    let Some(rest) = address
        .strip_prefix("http://")
        .or_else(|| address.strip_prefix("https://"))
    else {
        return false;
    };
    let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
    let clean = !path.contains(['?', '#', '\\', '@']) && !address.chars().any(char::is_whitespace);
    let Some((host, port)) = authority.rsplit_once(':') else {
        return false;
    };
    clean
        && LOOPBACK.contains(&host)
        && !port.is_empty()
        && port.parse::<u16>().is_ok_and(|port| port > 0)
        && port.bytes().all(|byte| byte.is_ascii_digit())
}

/// The protocols a request to `address` may use, in the form curl's
/// `--proto` takes: HTTPS, and plain HTTP only to a loopback address of the
/// computer ([`loopback`]), where nothing travels over a network. A run
/// reaches every service over HTTPS; a double of one in a test answers on the
/// loopback address.
#[must_use]
pub fn protocols(address: &str) -> &'static str {
    if address.starts_with("http://") && loopback(address) {
        "=http"
    } else {
        "=https"
    }
}

/// One request to `url`, named `path` in what it says: the status and the
/// text of the answer.
///
/// # Errors
///
/// Returns a sentence when there is no curl, it cannot be run, it fails, or
/// its answer carries no status.
pub fn request(
    service: &Service<'_>,
    method: &str,
    url: &str,
    path: &str,
    body: &Body<'_>,
) -> Result<(u16, String), String> {
    let config = config(service, method, url, body, Taken::Answer);
    let printed = printed(service, &config, method, path)?;
    let (status, answer) = status_behind(service, method, path, printed)?;
    Ok((status, String::from_utf8_lossy(&answer).into_owned()))
}

/// One `GET` of `url` that may answer with a redirect, named `path` in what
/// it says: the status, the text of the answer, and the address the redirect
/// names, empty when it names none. curl does not follow it, so nothing of
/// the request, a token among it, goes to that address.
///
/// # Errors
///
/// Returns a sentence when there is no curl, it cannot be run, it fails, or
/// its answer carries no status.
pub fn redirect(
    service: &Service<'_>,
    url: &str,
    path: &str,
) -> Result<(u16, String, String), String> {
    let config = config(service, "GET", url, &Body::None, Taken::Redirect);
    let printed = printed(service, &config, "GET", path)?;
    let (status, rest) = status_behind(service, "GET", path, printed)?;
    // curl writes the address on a line of its own before the status.
    let rest = String::from_utf8_lossy(&rest);
    let (answer, address) = rest.rsplit_once('\n').unwrap_or(("", &rest));
    Ok((status, answer.to_owned(), address.to_owned()))
}

/// What an exchange with a registry got: the status, the text of the
/// answer, and the value of each header asked for, in the order asked for,
/// empty where the answer has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchanged {
    /// The status.
    pub status: u16,
    /// The text of the answer; for `HEAD`, the head of the answer as curl
    /// prints it.
    pub answer: String,
    /// The values of the headers asked for.
    pub headers: Vec<String>,
}

/// One request to `url`, named `path` in what it says, whose answer, head
/// and body together, may be `limit` bytes at most: the status, the answer
/// and the values of the headers `wanted`, which curl writes behind the
/// answer, each on a line of its own, before the status. `HEAD` asks for the
/// head alone, as curl's `head` does, so that curl does not wait for a body
/// the head announces. curl follows no redirect, so nothing of the request, a
/// token among it, goes to the address a redirect names.
///
/// # Errors
///
/// Returns a sentence when there is no curl, it cannot be run, it fails, its
/// answer grows past `limit`, or it carries no status.
pub fn exchange(
    service: &Service<'_>,
    method: &str,
    url: &str,
    path: &str,
    body: &Body<'_>,
    wanted: &[&str],
    limit: u64,
) -> Result<Exchanged, String> {
    let config = config(service, method, url, body, Taken::Headers(wanted));
    let mut printed = Vec::new();
    let whole = run(service, &config, method, path, &mut |piece| {
        printed.extend_from_slice(piece);
        Ok(printed.len() as u64 <= limit)
    })?;
    if !whole {
        return Err(format!(
            "{} answered {method} {path} with more than the {limit} bytes it may answer",
            service.name
        ));
    }
    let (status, mut rest) = status_behind(service, method, path, printed)?;
    let mut headers = Vec::with_capacity(wanted.len());
    for _ in wanted {
        let at = rest.iter().rposition(|byte| *byte == b'\n').unwrap_or(0);
        let value = rest.split_off(at);
        let value = value.strip_prefix(b"\n").unwrap_or(&value);
        headers.push(String::from_utf8_lossy(value).trim().to_owned());
    }
    headers.reverse();
    Ok(Exchanged {
        status,
        answer: String::from_utf8_lossy(&rest).into_owned(),
        headers,
    })
}

/// What a download got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Downloaded {
    /// The answer: its status and how many bytes of it were kept.
    Answer(u16, u64),
    /// The answer grew past the bytes the download may have, and curl was
    /// stopped.
    TooLarge,
}

/// One `GET` of `url`, named `path` in what it says, of at most `limit`
/// bytes: `keep` is handed the answer piece by piece as curl delivers it,
/// and none of it is held here beyond the piece at hand. The tool counts the
/// bytes itself and stops curl before it hands on more than `limit`, whether
/// the answer announced its size or not, and whatever curl's version.
///
/// # Errors
///
/// Returns a sentence when there is no curl, it cannot be run, it fails,
/// `keep` fails, or its answer carries no status.
pub fn download(
    service: &Service<'_>,
    url: &str,
    path: &str,
    limit: u64,
    keep: &mut dyn FnMut(&[u8]) -> io::Result<()>,
) -> Result<Downloaded, String> {
    let config = config(service, "GET", url, &Body::None, Taken::Answer);
    let mut counted = Counted::new(limit);
    let whole = run(service, &config, "GET", path, &mut |piece| {
        counted.push(piece, keep)
    })?;
    if !whole {
        return Ok(Downloaded::TooLarge);
    }
    let kept = counted.kept();
    let (status, _) = status_behind(service, "GET", path, counted.finish())?;
    Ok(Downloaded::Answer(status, kept))
}

/// The answer of a download as curl prints it, with the status behind it on
/// a line of its own: the answer is handed on as it arrives, at most `limit`
/// bytes of it, and the status is held back.
#[derive(Debug)]
pub struct Counted {
    /// How many bytes of the answer may be handed on.
    limit: u64,
    /// The last bytes that arrived and may be the status: a line break among
    /// the last [`STATUS`] bytes and what follows it.
    held: Vec<u8>,
    /// How many bytes of the answer were handed on.
    kept: u64,
}

impl Counted {
    /// Nothing arrived yet, and at most `limit` bytes of the answer are
    /// handed on.
    #[must_use]
    pub fn new(limit: u64) -> Self {
        Self {
            limit,
            held: Vec::new(),
            kept: 0,
        }
    }

    /// Takes the next `piece` of what curl prints and hands what is sure to
    /// be answer to `keep`: whether it takes more. Once the answer grew past
    /// the limit it hands on nothing of the piece and takes no more.
    ///
    /// # Errors
    ///
    /// Returns a sentence when `keep` fails.
    pub fn push(
        &mut self,
        piece: &[u8],
        keep: &mut dyn FnMut(&[u8]) -> io::Result<()>,
    ) -> Result<bool, String> {
        self.held.extend_from_slice(piece);
        let tail = self.held.len().saturating_sub(STATUS);
        let answer = self.held[tail..]
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(self.held.len(), |at| tail + at);
        let kept = self.kept + answer as u64;
        if kept > self.limit {
            return Ok(false);
        }
        self.kept = kept;
        let handed = keep(&self.held[..answer])
            .map_err(|error| format!("what arrives cannot be written to the file system: {error}"));
        self.held.drain(..answer);
        handed.map(|()| true)
    }

    /// How many bytes of the answer were handed on.
    #[must_use]
    pub fn kept(&self) -> u64 {
        self.kept
    }

    /// What is held at the end: the status line, a line break and what
    /// follows it, or nothing when what curl printed ends without one.
    #[must_use]
    pub fn finish(self) -> Vec<u8> {
        self.held
    }
}

/// The most bytes the status takes behind an answer: a line break and the
/// three digits of an HTTP status.
const STATUS: usize = 4;

/// Runs curl with `config` and returns all it printed.
fn printed(
    service: &Service<'_>,
    config: &str,
    method: &str,
    path: &str,
) -> Result<Vec<u8>, String> {
    let mut printed = Vec::new();
    run(service, config, method, path, &mut |piece| {
        printed.extend_from_slice(piece);
        Ok::<_, String>(true)
    })?;
    Ok(printed)
}

/// Runs curl with `config` on its standard input and hands what it prints to
/// `take` piece by piece, as it arrives. `take` says whether it takes more:
/// when it does not, or fails, curl is stopped. Returns whether curl ran to
/// its end; the error is a curl that is missing, cannot be run, or fails, or
/// a `take` that fails.
fn run(
    service: &Service<'_>,
    config: &str,
    method: &str,
    path: &str,
    take: &mut dyn FnMut(&[u8]) -> Result<bool, String>,
) -> Result<bool, String> {
    let name = service.name;
    let curl = find::search("curl", service.search_path, cfg!(windows))
        .ok_or_else(|| format!("there is no curl on the PATH to call {name} with"))?;
    let mut child = Command::new(curl)
        .args(["--disable", "--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| unstartable(&error))?;
    let stdout = child.stdout.take();
    // Dropping the pipe closes it, so that curl reads to its end. Its
    // message is short and read after the end: with `silent`, curl writes
    // nothing else there.
    let written = child
        .stdin
        .take()
        .map_or(Ok(()), |mut stdin| stdin.write_all(config.as_bytes()));
    let taken = if written.is_ok() {
        stdout.map_or(Ok(true), |mut stdout| pass(&mut stdout, take))
    } else {
        Ok(true)
    };
    // A kill that fails ends up as an error of running curl, as one of the
    // configuration or of the wait does.
    let stopped = if matches!(taken, Ok(true)) {
        Ok(())
    } else {
        child.kill()
    };
    let output = written
        .and(stopped)
        .and(child.wait_with_output())
        .map_err(|error| unstartable(&error))?;
    let whole = taken?;
    if whole && !output.status.success() {
        let said = if service.secret_address {
            "its own message is left out, since it can name the address, which is secret".to_owned()
        } else {
            String::from_utf8_lossy(&output.stderr).trim().to_owned()
        };
        return Err(format!(
            "curl failed on {method} {path} ({}): {said}",
            output.status
        ));
    }
    Ok(whole)
}

/// Hands what `from` delivers to `take` piece by piece until it ends or
/// `take` takes no more: whether it ended.
///
/// # Errors
///
/// Returns a sentence when `from` cannot be read or `take` fails.
pub fn pass(
    from: &mut dyn Read,
    take: &mut dyn FnMut(&[u8]) -> Result<bool, String>,
) -> Result<bool, String> {
    let mut piece = vec![0; 1 << 16];
    loop {
        let read = from.read(&mut piece).map_err(|error| unstartable(&error))?;
        if read == 0 {
            return Ok(true);
        }
        if !take(&piece[..read])? {
            return Ok(false);
        }
    }
}

/// The status curl wrote behind the answer, on a line of its own, and the
/// answer before it.
fn status_behind(
    service: &Service<'_>,
    method: &str,
    path: &str,
    mut printed: Vec<u8>,
) -> Result<(u16, Vec<u8>), String> {
    let parsed = printed
        .iter()
        .rposition(|byte| *byte == b'\n')
        .and_then(|at| {
            let status = std::str::from_utf8(&printed[at + 1..]).ok()?;
            Some((status.parse::<u16>().ok()?, at))
        });
    let (status, at) = parsed
        .ok_or_else(|| format!("{} answered {method} {path} without a status", service.name))?;
    printed.truncate(at);
    Ok((status, printed))
}

/// What curl does with the answer of a request besides writing the status
/// behind it.
#[derive(Clone, Copy)]
enum Taken<'a> {
    /// Nothing: the answer as it is, text or not.
    Answer,
    /// It writes the address a redirect names on a line before the status,
    /// and follows no redirect.
    Redirect,
    /// It writes the value of each of these headers on a line of its own
    /// before the status, and follows no redirect.
    Headers(&'a [&'a str]),
}

/// The configuration curl reads from standard input for one request. The
/// address comes last: a configuration that broke off before its end names
/// none, and curl sends nothing.
fn config(
    service: &Service<'_>,
    method: &str,
    url: &str,
    body: &Body<'_>,
    taken: Taken<'_>,
) -> String {
    let mut lines = vec![
        "silent".to_owned(),
        "show-error".to_owned(),
        // No address of the stage is a pattern: `[]{}` in one stay as they
        // are.
        "globoff".to_owned(),
        format!("proto = {}", quoted(service.protocols)),
    ];
    // A head alone: with `request = HEAD`, curl would wait for the body the
    // head announces.
    if method == "HEAD" {
        lines.push("head".to_owned());
    } else {
        lines.push(format!("request = {}", quoted(method)));
    }
    lines.push(format!("user-agent = {}", quoted("nebensound-repo")));
    for header in service.headers {
        lines.push(format!("header = {}", quoted(header)));
    }
    // No round trip to ask whether a large body may follow.
    lines.push(format!("header = {}", quoted("Expect:")));
    // A request that hangs fails, named, instead of holding the job.
    lines.push(format!("connect-timeout = {CONNECT_TIMEOUT}"));
    lines.push(format!("max-time = {}", service.max_time));
    let write_out = match taken {
        Taken::Redirect => "\n%{redirect_url}\n%{http_code}".to_owned(),
        Taken::Answer => "\n%{http_code}".to_owned(),
        Taken::Headers(wanted) => {
            let mut write_out = String::new();
            for name in wanted {
                write_out.push_str("\n%header{");
                write_out.push_str(name);
                write_out.push('}');
            }
            write_out.push_str("\n%{http_code}");
            write_out
        }
    };
    lines.push(format!("write-out = {}", quoted(&write_out)));
    match body {
        Body::None => {}
        Body::Json(body) => {
            lines.push(format!(
                "header = {}",
                quoted("Content-Type: application/json")
            ));
            lines.push(format!("data-raw = {}", quoted(&body.to_string())));
        }
        Body::File(file) => file_body(&mut lines, file, "application/octet-stream"),
        Body::Media(file, media) => file_body(&mut lines, file, media),
    }
    lines.push(format!("url = {}", quoted(url)));
    let mut config = lines.join("\n");
    config.push('\n');
    config
}

/// The lines of curl's configuration that send the bytes of `file` as the
/// media type `media`, byte for byte: curl's `upload-file` streams them from
/// the file as it sends them, with the length of the file as the
/// `Content-Length`, so that no body is held in memory whatever its size. The
/// method stays the one the request names, and the empty `Expect` above keeps
/// curl from waiting for a `100 Continue`. The size of a file is known, so
/// curl sends no chunks. It appends the file's name to an address that has
/// neither a file part nor a query; every address the stage sends a file to
/// has one of them, an upload of a registry its digest in the query.
fn file_body(lines: &mut Vec<String>, file: &Path, media: &str) {
    lines.push(format!(
        "header = {}",
        quoted(&format!("Content-Type: {media}"))
    ));
    lines.push(format!(
        "upload-file = {}",
        quoted(&file.display().to_string())
    ));
}

/// A value of curl's configuration, in double quotes. Inside them curl reads a
/// backslash as the start of an escape, so a backslash and a double quote are
/// escaped, and so is a line break, which would end the line. No other control
/// character reaches here: a body is JSON, which escapes them, the settings
/// refuse them ([`super::Settings::read`]), and so does the stage in the name
/// of an archive it uploads and in the address of an archive it fetches
/// ([`super::artifacts`]).
fn quoted(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for character in value.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

/// Why curl could not be run, or not be handed its configuration.
fn unstartable(error: &io::Error) -> String {
    format!("curl cannot be run: {error}")
}
