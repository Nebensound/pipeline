//! The artifacts of the run's builds, as the release stage takes them: listed
//! and fetched by the tool itself through the API of GitHub, whatever number
//! of them the run has.
//!
//! The listing of the run (`GITHUB_RUN_ID`) is read once, every page of it,
//! when a unit first needs it, and not at all when none does. Which artifacts
//! a release takes the stage works out from names of its own
//! ([`super::assets::found`]); a name from the listing decides what is found,
//! and is never part of a path. Of several artifacts of one name, as a re-run
//! of a job leaves them, the one created last counts: the one with the highest
//! number, as `actions/download-artifact` takes the latest.
//!
//! An artifact is data, and hostile: the build that handed it on ran code of
//! the repository. Its archive is fetched in two calls. The first asks the API
//! for the archive with the token of the run and follows no redirect; the
//! second fetches the address the redirect names, which has to be an `https`
//! address, without any token, so that the token goes to the API's host
//! alone. That address is signed, and no message of the tool names it, curl's
//! own message about the second call left out. Before the download, the
//! listing has to name a SHA-256 of the archive, and its size has to be within
//! the limit of the unit; the download is bounded by that size, and what
//! arrives has to have that size and that digest. The archive is a ZIP archive
//! that holds exactly one entry, a plain file at its top whose name is text
//! without a control character and exactly one normal part of a path, without
//! a backslash. That file is unpacked under that name, each into a folder of
//! its own named by a number, bounded by the size its entry declares (the
//! reader of the archive fails on an entry that unpacks to more, and on one
//! whose checksum does not match), into a folder the tool creates for the run
//! outside the checkout, which only its user may read, and which goes with the
//! stage. Nothing of an artifact is started.

use std::cell::{Cell, OnceCell};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Cursor, Read};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest as _, Sha256};
use tempfile::TempDir;

use super::assets::Archive;
use super::curl::{self, Downloaded, Service};
use super::github::{Artifact, GitHub};

/// How long the download of an archive may take at most, in seconds.
pub const DOWNLOAD_TIME: u64 = 600;

/// The artifacts of one run, listed once and fetched one by one.
pub struct Artifacts<'a> {
    /// How to reach the API.
    github: &'a GitHub,
    /// The number of the run.
    run: u64,
    /// Where the folder of the archives is created.
    scratch: &'a Path,
    /// The listing, once it was read.
    listing: OnceCell<Vec<Artifact>>,
    /// The folder of the archives, once it was created.
    folder: OnceCell<TempDir>,
    /// How many archives were unpacked, which names their files.
    unpacked: Cell<usize>,
}

impl<'a> Artifacts<'a> {
    /// The artifacts of the run `run`, with the folder of their archives in
    /// `scratch`. Nothing is read or created yet.
    #[must_use]
    pub fn new(github: &'a GitHub, run: u64, scratch: &'a Path) -> Self {
        Self {
            github,
            run,
            scratch,
            listing: OnceCell::new(),
            folder: OnceCell::new(),
            unpacked: Cell::new(0),
        }
    }

    /// Every artifact of the run, read at the first call.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the listing cannot be fetched or does not read
    /// as one.
    pub fn listing(&self) -> Result<&[Artifact], String> {
        if let Some(listing) = self.listing.get() {
            return Ok(listing);
        }
        let listing = self.github.artifacts(self.run).map_err(|message| {
            format!(
                "the artifacts of the run {} cannot be listed: {message}",
                self.run
            )
        })?;
        Ok(self.listing.get_or_init(|| listing))
    }

    /// Fetches the archive of `artifact`, checks it, and unpacks its one file:
    /// the archive a release takes, named as the file. `limit` bounds the
    /// archive and the file, in bytes, before either is fetched or unpacked.
    ///
    /// # Errors
    ///
    /// Returns a sentence that names the artifact when anything of it is not
    /// as it has to be, or when it cannot be fetched.
    pub fn fetch(&self, artifact: &Artifact, limit: Option<u64>) -> Result<Archive, String> {
        let name = &artifact.name;
        let size = artifact.size;
        let digest = expected(artifact)?;
        if let Some(limit) = limit
            && size > limit
        {
            return Err(format!(
                "the artifact {name} is {size} bytes, more than the {limit} its archive may be"
            ));
        }
        let label = format!("the archive of the artifact {name}");
        let unfetched = |message: String| format!("{label} cannot be fetched: {message}");
        let address = self
            .github
            .archive_address(artifact.id)
            .map_err(unfetched)?;
        let Some(protocols) = storage(&self.github.protocols, &address) else {
            return Err(format!(
                "GitHub names an address of {label} that is no https address, and the stage \
                 fetches an archive over https only"
            ));
        };
        // The second call carries no token: no header at all.
        let service = Service {
            name: "The storage of the artifacts",
            search_path: &self.github.search_path,
            protocols,
            headers: &[],
            max_time: DOWNLOAD_TIME,
            secret_address: true,
        };
        let bytes = match curl::download(&service, &address, &label, size).map_err(unfetched)? {
            Downloaded::TooLarge => {
                return Err(format!(
                    "{label} is larger than the {size} bytes the listing names"
                ));
            }
            Downloaded::Answer(200, bytes) => bytes,
            Downloaded::Answer(status, _) => {
                return Err(unfetched(format!(
                    "the storage of the artifacts answered with {status}"
                )));
            }
        };
        let got = bytes.len();
        if u64::try_from(got).ok() != Some(size) {
            return Err(format!(
                "{label} is {got} bytes, and the listing names {size}"
            ));
        }
        let hashed = hex(&Sha256::digest(&bytes));
        if hashed != digest {
            return Err(format!(
                "{label} has the SHA-256 {hashed}, and the listing names {digest}"
            ));
        }
        self.unpack(&label, bytes, limit)
    }

    /// Unpacks the one file of the archive `bytes`, called `label`, under its
    /// name into a folder of its own in the folder of the archives: the
    /// archive a release takes, whose name the stage checks further.
    fn unpack(&self, label: &str, bytes: Vec<u8>, limit: Option<u64>) -> Result<Archive, String> {
        let not_zip =
            |error: zip::result::ZipError| format!("{label} does not read as ZIP: {error}");
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(not_zip)?;
        let one = |what: &str| {
            format!(
                "{label} holds {what}, and the archive of an artifact holds exactly one plain \
                 file at its top"
            )
        };
        // The archive counts its entries by name, so several of one name
        // count as one.
        if archive.has_duplicate_names() {
            return Err(one("several entries of one name"));
        }
        if archive.len() != 1 {
            return Err(one(&format!("{} entries", archive.len())));
        }
        let entry = archive.by_index(0).map_err(not_zip)?;
        let raw = entry.name_raw();
        let shown = String::from_utf8_lossy(raw);
        let shown = format!("{shown:?}");
        if entry.is_dir() {
            return Err(one(&format!("the folder {shown}")));
        }
        // A link, or anything else the Unix mode names that is no plain file.
        let plain = entry
            .unix_mode()
            .is_none_or(|mode| matches!(mode & 0o170_000, 0 | 0o100_000));
        if entry.is_symlink() || !plain {
            return Err(one(&format!("{shown}, which is no plain file")));
        }
        let Ok(file_name) = std::str::from_utf8(raw).map(ToOwned::to_owned) else {
            return Err(one(&format!("{shown}, whose name is no UTF-8")));
        };
        if file_name.is_empty() || file_name.chars().any(char::is_control) {
            return Err(one(&format!(
                "{shown}, whose name is no text without control characters"
            )));
        }
        // One rule: the name is exactly one normal part of a path, which
        // leaves out a separator, `.`, `..`, a root and a prefix of Windows,
        // and holds no backslash, a separator elsewhere.
        let mut parts = Path::new(&file_name).components();
        let single = matches!(
            (parts.next(), parts.next()),
            (Some(Component::Normal(part)), None) if part == OsStr::new(&file_name)
        );
        if !single || file_name.contains('\\') {
            return Err(one(&format!("{shown}, whose name is a path")));
        }
        let declared = entry.size();
        if let Some(limit) = limit
            && declared > limit
        {
            return Err(format!(
                "{label} holds {file_name} of {declared} bytes, more than the {limit} it may be"
            ));
        }
        // The reader of the archive fails on an entry that unpacks to more
        // than it declares, and on one whose checksum does not match.
        let mut hashing = Hashing {
            inner: entry,
            hasher: Sha256::new(),
        };
        let path = self
            .file(&file_name)
            .and_then(|(path, mut file)| io::copy(&mut hashing, &mut file).map(|_| path))
            .map_err(|error| format!("{label} cannot be unpacked: {error}"))?;
        Ok(Archive {
            name: file_name,
            file: path,
            sha256: hex(&hashing.hasher.finalize()),
        })
    }

    /// A new file named `name` in a folder of its own, named by a number,
    /// in the folder of the archives, which the first call creates. `name`
    /// is one part of a path, neither `.` nor `..`.
    fn file(&self, name: &str) -> io::Result<(PathBuf, File)> {
        let folder = if let Some(folder) = self.folder.get() {
            folder
        } else {
            let mut builder = tempfile::Builder::new();
            builder.prefix("nebensound-artifacts-");
            // Readable by the user of the job alone.
            #[cfg(unix)]
            builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
            let created = builder.tempdir_in(self.scratch)?;
            self.folder.get_or_init(|| created)
        };
        let number = self.unpacked.get() + 1;
        self.unpacked.set(number);
        let own = folder.path().join(number.to_string());
        let path = own.join(name);
        fs::create_dir(&own)
            .and_then(|()| File::create_new(&path))
            .map(|file| (path, file))
    }
}

/// The SHA-256 of the artifact's archive as the listing names it, in small
/// hexadecimal digits.
fn expected(artifact: &Artifact) -> Result<String, String> {
    let name = &artifact.name;
    let Some(digest) = &artifact.digest else {
        return Err(format!(
            "the listing names no digest of the artifact {name}, and the stage takes no archive \
             it cannot check"
        ));
    };
    match digest.strip_prefix("sha256:") {
        Some(hex) if hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
            Ok(hex.to_ascii_lowercase())
        }
        _ => Err(format!(
            "the listing names the digest {digest:?} of the artifact {name}, which is no SHA-256"
        )),
    }
}

/// The protocols curl may fetch the archive at `address` with: `=https` for
/// an `https` address; plain HTTP only to a loopback address of the computer
/// ([`curl::loopback`]), and only when the API itself answers there (`api`
/// is `=http`), as a double in a test does. [`None`] for any other address,
/// and for one with a control character or white space.
fn storage(api: &str, address: &str) -> Option<&'static str> {
    if address
        .chars()
        .any(|character| character.is_control() || character.is_whitespace())
    {
        return None;
    }
    if address.starts_with("https://") {
        return Some("=https");
    }
    (api == "=http" && curl::protocols(address) == "=http").then_some("=http")
}

/// Bytes in small hexadecimal digits.
fn hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// A reader that hashes what passes through it.
struct Hashing<R> {
    /// What it reads from.
    inner: R,
    /// The hash of what was read.
    hasher: Sha256,
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buffer);
        read.inspect(|count| self.hasher.update(&buffer[..*count]))
    }
}
