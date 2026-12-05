//! One request through curl, for every service the release stage calls:
//! GitHub, the storage GitHub keeps the artifacts of a run in, and the
//! registry and the index of crates.io.
//!
//! The tool links no HTTP or TLS library: like the downloads of `setup`, every
//! request goes through curl, which the runners of GitHub bring. A token never
//! stands on curl's command line, which a process list shows, and never in
//! what the tool prints: curl reads the whole request, a token's header among
//! it, as its configuration from standard input. Its command line is
//! `curl --disable --config -` and nothing else, so no `.curlrc` of the
//! computer changes the request either.

use std::ffi::OsStr;
use std::io::{self, Write as _};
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
    let config = config(service, method, url, body, Taken::Text);
    let printed = run(service, &config, method, path)?.map_err(|(_, message)| message)?;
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
    let printed = run(service, &config, "GET", path)?.map_err(|(_, message)| message)?;
    let (status, rest) = status_behind(service, "GET", path, printed)?;
    // curl writes the address on a line of its own before the status.
    let rest = String::from_utf8_lossy(&rest);
    let (answer, address) = rest.rsplit_once('\n').unwrap_or(("", &rest));
    Ok((status, answer.to_owned(), address.to_owned()))
}

/// What a download got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Downloaded {
    /// The answer: its status and its bytes.
    Answer(u16, Vec<u8>),
    /// Nothing: the answer is larger than the download may be, and curl
    /// stopped.
    TooLarge,
}

/// One `GET` of `url`, named `path` in what it says, of at most `limit`
/// bytes: curl refuses an answer that announces more and stops one that
/// grows past it.
///
/// # Errors
///
/// Returns a sentence when there is no curl, it cannot be run, it fails, or
/// its answer carries no status.
pub fn download(
    service: &Service<'_>,
    url: &str,
    path: &str,
    limit: u64,
) -> Result<Downloaded, String> {
    let config = config(service, "GET", url, &Body::None, Taken::Limited(limit));
    match run(service, &config, "GET", path)? {
        Ok(printed) => {
            let (status, answer) = status_behind(service, "GET", path, printed)?;
            Ok(Downloaded::Answer(status, answer))
        }
        Err((Some(MAX_FILESIZE), _)) => Ok(Downloaded::TooLarge),
        Err((_, message)) => Err(message),
    }
}

/// The exit code of curl for an answer larger than `max-filesize`.
const MAX_FILESIZE: i32 = 63;

/// How curl ended: what it printed when it succeeded, else its exit code and
/// the sentence for its failure.
type Ended = Result<Vec<u8>, (Option<i32>, String)>;

/// Runs curl with `config` on its standard input and says how it ended. The
/// error is a curl that is missing or cannot be run.
fn run(service: &Service<'_>, config: &str, method: &str, path: &str) -> Result<Ended, String> {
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
    // Dropping the pipe closes it, so that curl reads to its end.
    let written = child
        .stdin
        .take()
        .map_or(Ok(()), |mut stdin| stdin.write_all(config.as_bytes()));
    let output = written
        .and(child.wait_with_output())
        .map_err(|error| unstartable(&error))?;
    if !output.status.success() {
        let said = if service.secret_address {
            "its own message is left out, since it can name the address, which is secret".to_owned()
        } else {
            String::from_utf8_lossy(&output.stderr).trim().to_owned()
        };
        return Ok(Err((
            output.status.code(),
            format!("curl failed on {method} {path} ({}): {said}", output.status),
        )));
    }
    Ok(Ok(output.stdout))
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
enum Taken {
    /// Nothing.
    Text,
    /// It writes the address a redirect names on a line before the status,
    /// and follows no redirect.
    Redirect,
    /// It takes no answer larger than this many bytes.
    Limited(u64),
}

/// The configuration curl reads from standard input for one request. The
/// address comes last: a configuration that broke off before its end names
/// none, and curl sends nothing.
fn config(service: &Service<'_>, method: &str, url: &str, body: &Body<'_>, taken: Taken) -> String {
    let mut lines = vec![
        "silent".to_owned(),
        "show-error".to_owned(),
        // No address of the stage is a pattern: `[]{}` in one stay as they
        // are.
        "globoff".to_owned(),
        format!("proto = {}", quoted(service.protocols)),
        format!("request = {}", quoted(method)),
        format!("user-agent = {}", quoted("nebensound-repo")),
    ];
    for header in service.headers {
        lines.push(format!("header = {}", quoted(header)));
    }
    // No round trip to ask whether a large body may follow.
    lines.push(format!("header = {}", quoted("Expect:")));
    // A request that hangs fails, named, instead of holding the job.
    lines.push(format!("connect-timeout = {CONNECT_TIMEOUT}"));
    lines.push(format!("max-time = {}", service.max_time));
    // A limit of 0 would be none at all.
    if let Taken::Limited(limit) = taken {
        lines.push(format!("max-filesize = {}", limit.max(1)));
    }
    let write_out = match taken {
        Taken::Redirect => "\n%{redirect_url}\n%{http_code}",
        Taken::Text | Taken::Limited(_) => "\n%{http_code}",
    };
    lines.push(format!("write-out = {}", quoted(write_out)));
    match body {
        Body::None => {}
        Body::Json(body) => {
            lines.push(format!(
                "header = {}",
                quoted("Content-Type: application/json")
            ));
            lines.push(format!("data-raw = {}", quoted(&body.to_string())));
        }
        // `@` makes curl read the file, byte for byte.
        Body::File(file) => {
            lines.push(format!(
                "header = {}",
                quoted("Content-Type: application/octet-stream")
            ));
            lines.push(format!(
                "data-binary = {}",
                quoted(&format!("@{}", file.display()))
            ));
        }
    }
    lines.push(format!("url = {}", quoted(url)));
    let mut config = lines.join("\n");
    config.push('\n');
    config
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
