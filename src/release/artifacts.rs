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
//! arrives has to have that size and that digest. No call holds the archive in
//! memory whole: it is written to a file of its own in the folder below as it
//! arrives, its digest taken on the way, the tool counts its bytes itself and
//! stops the download once more arrived than the listing names, and it is
//! unpacked from that file, which is removed then. The archive is a ZIP archive
//! that holds exactly one entry, a plain file at its top whose name is text
//! without a control character and exactly one normal part of a path, without
//! a backslash. That file is unpacked under that name, each into a folder of
//! its own named by a number, bounded by the size its entry declares (the
//! reader of the archive fails on an entry that unpacks to more, and on one
//! whose checksum does not match), into a folder the tool creates for the run
//! outside the checkout, which only its user may read, and which goes with the
//! stage. Nothing of an artifact is started.
//!
//! An artifact of the kind `firmware` holds a tar archive compressed with
//! gzip, and a release takes the files in it rather than the archive
//! ([`Artifacts::firmware`]). They are held to the same: plain files at the
//! top, each under a name GitHub keeps as it is, no name twice, and no more
//! than [`FIRMWARE_SIZE`] bytes in all, unpacked each into a folder of its own.

use std::cell::{Cell, OnceCell};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read, Write as _};
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;
use sha2::{Digest as _, Sha256};
use tempfile::{NamedTempFile, TempDir};

use super::assets::Archive;
use super::curl::{self, Downloaded, Service};
use super::github::{Artifact, GitHub};
use crate::build::typst::kept;

/// How long the download of an archive may take at most, in seconds.
pub const DOWNLOAD_TIME: u64 = 600;

/// How many bytes the archive of a firmware artifact may unpack to at most,
/// the headers of the archive included.
pub const FIRMWARE_SIZE: u64 = 256 * 1024 * 1024;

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
        // The archive goes to a file of its own in the folder of the
        // archives as it arrives, its digest taken on the way, and is removed
        // once it was unpacked.
        let unpackable = |error: io::Error| format!("{label} cannot be unpacked: {error}");
        let (folder, mut file) = self.archive().map_err(unpackable)?;
        let mut sha256 = Sha256::new();
        let mut keep = |piece: &[u8]| {
            sha256.update(piece);
            file.write_all(piece)
        };
        let got =
            match curl::download(&service, &address, &label, size, &mut keep).map_err(unfetched)? {
                Downloaded::TooLarge => {
                    return Err(format!(
                        "{label} is larger than the {size} bytes the listing names"
                    ));
                }
                Downloaded::Answer(200, got) => got,
                Downloaded::Answer(status, _) => {
                    return Err(unfetched(format!(
                        "the storage of the artifacts answered with {status}"
                    )));
                }
            };
        if got != size {
            return Err(format!(
                "{label} is {got} bytes, and the listing names {size}"
            ));
        }
        let hashed = hex(&sha256.finalize());
        if hashed != digest {
            return Err(format!(
                "{label} has the SHA-256 {hashed}, and the listing names {digest}"
            ));
        }
        self.unpack(&label, folder, file, limit, unpackable)
    }

    /// Unpacks the one file of the archive in `file`, called `label`, under
    /// its name into a folder of its own in `folder`, the folder of the
    /// archives: the archive a release takes, whose name the stage checks
    /// further. `unpackable` words an error of the file system.
    fn unpack(
        &self,
        label: &str,
        folder: &Path,
        file: NamedTempFile,
        limit: Option<u64>,
        unpackable: impl Fn(io::Error) -> String,
    ) -> Result<Archive, String> {
        let not_zip =
            |error: zip::result::ZipError| format!("{label} does not read as ZIP: {error}");
        let mut archive = zip::ZipArchive::new(file).map_err(not_zip)?;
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
            .file(folder, &file_name)
            .and_then(|(path, mut file)| io::copy(&mut hashing, &mut file).map(|_| path))
            .map_err(unpackable)?;
        Ok(Archive {
            name: file_name,
            file: path,
            sha256: hex(&hashing.hasher.finalize()),
        })
    }

    /// The files in `archive`, the one file of a firmware artifact, each
    /// unpacked as a file a release takes, in the order of the archive.
    /// `limit` bounds what it unpacks to, in bytes.
    ///
    /// # Errors
    ///
    /// Returns a sentence that names the archive when it does not read as a
    /// tar archive compressed with gzip, is larger than `limit`, holds no
    /// file, or holds anything but plain files at its top, each under a name
    /// of its own that GitHub keeps ([`kept`]).
    pub fn firmware(&self, archive: &Archive, limit: u64) -> Result<Vec<Archive>, String> {
        let label = &archive.name;
        let broken =
            |error: io::Error| format!("the firmware in {label} cannot be unpacked: {error}");
        // An archive that is larger ends early here, and does not read. The
        // one byte more keeps the cut off the end of an entry, where the rest
        // would be missing without an error: entries are aligned to 512 bytes,
        // and so is the limit.
        let mut tar = File::open(&archive.file)
            .map(|file| tar::Archive::new(GzDecoder::new(file).take(limit + 1)))
            .map_err(broken)?;
        let mut files: Vec<Archive> = Vec::new();
        // The entries of an archive nothing was read of yet are always there.
        for entry in tar.entries().into_iter().flatten() {
            let entry = entry.map_err(broken)?;
            let raw = entry.path_bytes().into_owned();
            let name = String::from_utf8_lossy(&raw).into_owned();
            if !entry.header().entry_type().is_file() {
                return Err(format!("{label} holds {name:?}, which is no plain file"));
            }
            if name.is_empty() || !kept(&name) {
                return Err(format!(
                    "{label} holds {name:?}, and GitHub keeps a name of ASCII letters, digits, \
                     '.', '-' and '_' alone that does not start with a dot"
                ));
            }
            if files.iter().any(|earlier| earlier.name == name) {
                return Err(format!("{label} holds two files named {name}"));
            }
            let mut hashing = Hashing {
                inner: entry,
                hasher: Sha256::new(),
            };
            let path = self
                .folder()
                .and_then(|folder| self.file(folder, &name))
                .and_then(|(path, mut file)| io::copy(&mut hashing, &mut file).map(|_| path))
                .map_err(broken)?;
            files.push(Archive {
                name,
                file: path,
                sha256: hex(&hashing.hasher.finalize()),
            });
        }
        if files.is_empty() {
            return Err(format!("{label} holds no firmware"));
        }
        Ok(files)
    }

    /// The folder of the archives, which the first call creates, and a new
    /// file in it for an archive as it arrives, removed when it is dropped.
    fn archive(&self) -> io::Result<(&Path, NamedTempFile)> {
        let folder = self.folder()?;
        tempfile::Builder::new()
            .prefix("archive-")
            .suffix(".zip")
            .tempfile_in(folder)
            .map(|file| (folder, file))
    }

    /// A new file named `name` in a folder of its own, named by a number,
    /// in `folder`, the folder of the archives. `name` is one part of a path,
    /// neither `.` nor `..`.
    fn file(&self, folder: &Path, name: &str) -> io::Result<(PathBuf, File)> {
        let number = self.unpacked.get() + 1;
        self.unpacked.set(number);
        let own = folder.join(number.to_string());
        let path = own.join(name);
        fs::create_dir(&own)
            .and_then(|()| File::create_new(&path))
            .map(|file| (path, file))
    }

    /// The folder of the archives, which the first call creates.
    fn folder(&self) -> io::Result<&Path> {
        if let Some(folder) = self.folder.get() {
            return Ok(folder.path());
        }
        let mut builder = tempfile::Builder::new();
        builder.prefix("nebensound-artifacts-");
        // Readable by the user of the job alone.
        #[cfg(unix)]
        builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
        let created = builder.tempdir_in(self.scratch)?;
        Ok(self.folder.get_or_init(|| created).path())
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
pub(super) fn hex(bytes: &[u8]) -> String {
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
