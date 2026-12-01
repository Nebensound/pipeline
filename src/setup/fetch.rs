//! Downloading a file and holding it against the digest the register pins.
//!
//! The download goes through curl, which every supported operating system
//! brings (Windows since Windows 10), so the tool links no HTTP and TLS stack
//! of its own. The digest is computed here.
//!
//! A download that fails for a reason that can pass is tried again, up to
//! [`ATTEMPTS`] times in all, with a pause before each further attempt that
//! starts at [`FIRST_PAUSE`] and doubles. What can pass is decided by
//! [`passing`]. The digest is held against the file once it has arrived
//! whole, outside the attempts: a file with another digest is never fetched
//! again.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::programs::{Algorithm, Digest, Download};
use sha2::{Sha256, Sha512};

use super::{Environment, cannot, find};

/// How many times a download is tried in all before it fails.
pub const ATTEMPTS: u32 = 4;

/// The pause before the second attempt of a download. Each further pause is
/// twice the one before it.
pub const FIRST_PAUSE: Duration = Duration::from_secs(2);

/// How long an attempt waits for its connection to be made before it gives
/// up, as a timeout.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// The fewest bytes per second a transfer may stay below for [`SLOW_TIME`]
/// before the attempt gives up, as a timeout. There is no limit on the whole
/// download, since the archives differ much in size.
pub const SLOWEST: u32 = 1024;

/// How long a transfer may stay below [`SLOWEST`] bytes per second.
pub const SLOW_TIME: Duration = Duration::from_secs(30);

/// Downloads a file into `into`, under the last segment of its address, and
/// refuses it unless it has the digest the register pins: then it is deleted
/// again. Each further attempt of the download is named in `notes`, one line
/// each.
///
/// # Errors
///
/// Returns a sentence saying what went wrong when there is no curl, the
/// download fails, or the file has another digest.
pub fn download(
    download: &Download,
    into: &Path,
    env: &Environment,
    notes: &mut dyn io::Write,
) -> Result<PathBuf, String> {
    fs::create_dir_all(into).map_err(cannot("cannot be made", into))?;
    let file = into.join(file_name(&download.url));
    fetch(&download.url, &file, env, notes)?;
    verify(&file, &download.url, &download.digest).inspect_err(|_| drop(fs::remove_file(&file)))?;
    Ok(file)
}

/// Holds a downloaded file against the digest the register pins.
///
/// # Errors
///
/// Returns a sentence when the file cannot be read or has another digest.
pub fn verify(file: &Path, url: &str, digest: &Digest) -> Result<(), String> {
    let actual = digest_of(file, digest.algorithm()).map_err(cannot("cannot be read", file))?;
    if actual == digest.hex() {
        Ok(())
    } else {
        Err(format!(
            "the download from {url} has the digest {}:{actual}, and the register pins \
             {digest}; it was refused and deleted",
            digest.algorithm().as_str()
        ))
    }
}

/// The name a download is saved under: the last segment of its address,
/// reduced to characters that are safe in a file name everywhere.
#[must_use]
pub fn file_name(url: &str) -> String {
    let last = url.rsplit('/').next().unwrap_or(url);
    let name: String = last
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
        .collect();
    if name.chars().all(|c| c == '.') {
        "download".to_owned()
    } else {
        name
    }
}

/// Fetches one address into one file with curl, following redirects over the
/// protocols the environment allows, and tries again as [the module](self)
/// says: each further attempt is named in `notes` with the reason and the
/// pause before it, and the environment makes the pause.
///
/// # Errors
///
/// Returns a sentence when there is no curl on the search path, curl cannot
/// be started, it fails for a reason that does not pass, or every attempt
/// failed.
pub fn fetch(
    url: &str,
    to: &Path,
    env: &Environment,
    notes: &mut dyn io::Write,
) -> Result<(), String> {
    let curl = find::search("curl", &env.search_path, env.windows)
        .ok_or_else(|| "there is no curl on the PATH to download with".to_owned())?;
    let mut pause = FIRST_PAUSE;
    let mut attempt = 1;
    loop {
        let output = Command::new(&curl)
            .args(["--fail", "--silent", "--show-error", "--location"])
            .args(["--write-out", "%{http_code}"])
            .arg("--connect-timeout")
            .arg(CONNECT_TIMEOUT.as_secs().to_string())
            .arg("--speed-limit")
            .arg(SLOWEST.to_string())
            .arg("--speed-time")
            .arg(SLOW_TIME.as_secs().to_string())
            .arg("--proto")
            .arg(&env.protocols)
            .arg("--proto-redir")
            .arg(&env.protocols)
            .arg("--output")
            .arg(to)
            .arg("--")
            .arg(url)
            .env("PATH", &env.search_path)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("curl cannot be started: {error}"))?;
        if output.status.success() {
            return Ok(());
        }
        let failure = format!(
            "curl failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        let status = String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse()
            .unwrap_or(0);
        if !passing(output.status.code(), status) {
            return Err(failure);
        }
        if attempt == ATTEMPTS {
            return Err(format!(
                "the download from {url} failed after {ATTEMPTS} attempts, and running the job \
                 again may help; the last attempt: {failure}"
            ));
        }
        attempt += 1;
        let _ = writeln!(
            notes,
            "The download from {url} failed: {failure}. Attempt {attempt} of {ATTEMPTS} \
             follows in {} seconds.",
            pause.as_secs()
        );
        (env.pause)(pause);
        pause *= 2;
    }
}

/// Whether a failed download may succeed when it is tried again, from curl's
/// exit code and the last HTTP status it received (0 for none).
///
/// A status of 400 or above decides by itself, since curl does not exit with
/// the same code for it on every protocol version: a status of the server's
/// side (500 and above, GitHub's 618 among them), a request timeout (408) and
/// too many requests (429) can pass; every other one, a 404 above all, cannot.
/// Without such a status the exit code decides: a host that could not be
/// resolved (6), a connection that could not be made (7), a transfer that
/// broke off (16, 18, 55, 56, 92), a timeout (28, which both limits in time
/// end in) and an empty answer (52)
/// can pass. Everything else cannot: a refused certificate, an address curl
/// cannot read, a protocol that is not allowed.
#[must_use]
pub fn passing(code: Option<i32>, status: u16) -> bool {
    if status >= 400 {
        status >= 500 || matches!(status, 408 | 429)
    } else {
        matches!(code, Some(6 | 7 | 16 | 18 | 28 | 52 | 55 | 56 | 92))
    }
}

/// The digest of a file, in lowercase hexadecimal.
///
/// # Errors
///
/// Returns the error when the file cannot be read.
pub fn digest_of(file: &Path, algorithm: Algorithm) -> io::Result<String> {
    let mut source = File::open(file)?;
    let bytes = match algorithm {
        Algorithm::Sha256 => {
            let mut hasher = Hashing(<Sha256 as sha2::Digest>::new());
            io::copy(&mut source, &mut hasher)?;
            sha2::Digest::finalize(hasher.0).to_vec()
        }
        Algorithm::Sha512 => {
            let mut hasher = Hashing(<Sha512 as sha2::Digest>::new());
            io::copy(&mut source, &mut hasher)?;
            sha2::Digest::finalize(hasher.0).to_vec()
        }
    };
    Ok(bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    }))
}

/// A hash function that bytes can be written into, so that [`io::copy`]
/// feeds it a file piece by piece instead of reading the whole file into
/// memory. Every byte written goes into the hash function, and all of them are
/// taken: the hash functions of `sha2` up to 0.10 were writers themselves in
/// just this way, and from 0.11 on they are not.
pub struct Hashing<D>(pub D);

impl<D: sha2::Digest> io::Write for Hashing<D> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
