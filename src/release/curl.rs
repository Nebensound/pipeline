//! One request through curl, for every service the release stage calls:
//! GitHub, and the registry and the index of crates.io.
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
    let name = service.name;
    let curl = find::search("curl", service.search_path, cfg!(windows))
        .ok_or_else(|| format!("there is no curl on the PATH to call {name} with"))?;
    let config = config(service, method, url, body);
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
    let printed = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        return Err(format!(
            "curl failed on {method} {path} ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    // curl writes the status behind the answer, on a line of its own.
    printed
        .rsplit_once('\n')
        .and_then(|(answer, status)| Some((status.parse::<u16>().ok()?, answer.to_owned())))
        .ok_or_else(|| format!("{name} answered {method} {path} without a status"))
}

/// The configuration curl reads from standard input for one request. The
/// address comes last: a configuration that broke off before its end names
/// none, and curl sends nothing.
fn config(service: &Service<'_>, method: &str, url: &str, body: &Body<'_>) -> String {
    let mut lines = vec![
        "silent".to_owned(),
        "show-error".to_owned(),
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
    lines.push(format!("write-out = {}", quoted("\n%{http_code}")));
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
/// of an archive it uploads.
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
