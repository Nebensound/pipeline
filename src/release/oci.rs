//! The OCI layout the build `docker` hands on as `image.tar`, read as data.
//!
//! The file is hostile input: the build that made it ran code of the
//! repository. It is read where it lies and never unpacked onto the disk: the
//! tool reads the tar once, from its first byte to its last, looks only at
//! the names it works out itself (`index.json` and `blobs/sha256/<hex>`), and
//! takes the SHA-256 of every blob on the way. No name of an entry becomes a
//! path, and no link is followed: an entry that is neither a plain file nor a
//! folder fails the layout, and so do two entries of one name. A name and a
//! size are what the header of 512 bytes holds: an extension header (a GNU
//! long name or long link, a pax header), which the build does not write,
//! fails the layout before a byte of it is read. What is kept in memory is
//! bounded: `index.json`, and the blobs of at most [`MANIFEST`] bytes that
//! read as JSON, at most [`KEPT`] bytes of them in all, since the manifest is
//! among them. Before a byte of it is believed ([`read`]):
//!
//! - it holds at most [`ENTRIES`] entries, each read to its end;
//! - `index.json` is there, at most [`INDEX`] bytes, and names exactly one
//!   manifest, an OCI image manifest, as the build writes it;
//! - that manifest is the entry its digest names, of the size the index gives
//!   it, at most [`MANIFEST`] bytes, and its SHA-256 is that digest;
//! - every blob the manifest names, its configuration and its layers, is an
//!   entry of the layout, of the size the manifest gives it, and its SHA-256
//!   is the digest that names it.
//!
//! Every digest is a SHA-256, `sha256:` and 64 small hexadecimal digits. A
//! blob is copied out for its upload only into a file the stage names
//! itself, at the place the tar holds it, and hashed again on the way
//! ([`copy`]).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest as _, Sha256};

/// The media type of the one manifest a layout names.
pub const MANIFEST_TYPE: &str = "application/vnd.oci.image.manifest.v1+json";

/// The most entries a layout may hold.
pub const ENTRIES: usize = 10_000;

/// The largest `index.json` a layout may hold, in bytes.
pub const INDEX: u64 = 1 << 20;

/// The largest manifest a layout may hold, in bytes: what a registry takes at
/// least.
pub const MANIFEST: u64 = 4 << 20;

/// The most bytes of blobs that read as JSON the reading keeps in memory.
pub const KEPT: u64 = 16 << 20;

/// The most bytes of a name the reading shows.
const SHOWN: usize = 100;

/// A blob of the layout: its digest, its size and where its bytes stand in
/// the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    /// Its digest, `sha256:<hex>`.
    pub digest: String,
    /// Its size in bytes.
    pub size: u64,
    /// Where its first byte stands in the file.
    offset: u64,
}

/// An image as its layout holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// The file of the layout.
    pub file: PathBuf,
    /// The digest of the manifest: the image's identity.
    pub digest: String,
    /// The media type of the manifest.
    pub media_type: String,
    /// The bytes of the manifest, as the layout holds them.
    pub manifest: Vec<u8>,
    /// The blobs the manifest names, its configuration first, each once.
    pub blobs: Vec<Blob>,
}

/// A blob entry of the tar: its size, where its bytes stand, the SHA-256 of
/// what it holds, and its bytes, where they were kept.
#[derive(Debug, Clone)]
struct Entry {
    size: u64,
    offset: u64,
    digest: String,
    kept: Option<Vec<u8>>,
}

/// What one reading of the tar found: `index.json`, and every blob by the
/// hexadecimal digits of its name.
#[derive(Debug, Default)]
struct Found {
    index: Option<Vec<u8>>,
    blobs: BTreeMap<String, Entry>,
}

/// Reads the layout in `file`, and holds it to what the build writes.
///
/// # Errors
///
/// Returns a sentence naming what the layout holds that it may not, or why
/// it cannot be read.
pub fn read(file: &Path) -> Result<Layout, String> {
    let found = scan(file)?;
    let index = found.index.as_ref().ok_or("it holds no index.json")?;
    let index: Value = serde_json::from_slice(index)
        .map_err(|error| format!("its index.json does not read as JSON: {error}"))?;
    let manifests = index["manifests"].as_array().map_or(0, Vec::len);
    if manifests != 1 {
        return Err(format!(
            "its index.json names {manifests} manifests, and the build writes exactly one"
        ));
    }
    let descriptor = &index["manifests"][0];
    let media_type = descriptor["mediaType"].as_str().unwrap_or_default();
    if media_type != MANIFEST_TYPE {
        return Err(format!(
            "its index.json names a manifest of the type {media_type:?}, and the build writes \
             one of the type {MANIFEST_TYPE}"
        ));
    }
    let manifest = blob(&found, descriptor, "the manifest")?;
    if manifest.size > MANIFEST {
        return Err(format!(
            "its manifest is {} bytes, more than the {MANIFEST} it may be",
            manifest.size
        ));
    }
    let parsed: Option<Value> = manifest
        .kept
        .as_ref()
        .and_then(|bytes| serde_json::from_slice(bytes).ok());
    let (Some(parsed), Some(bytes)) = (parsed, manifest.kept.clone()) else {
        return Err("its manifest does not read as JSON".to_owned());
    };
    if parsed["mediaType"]
        .as_str()
        .is_some_and(|own| own != MANIFEST_TYPE)
    {
        return Err(format!(
            "its manifest names itself of the type {}, and the index names it {MANIFEST_TYPE}",
            parsed["mediaType"]
        ));
    }
    let layers = parsed["layers"]
        .as_array()
        .ok_or("its manifest names no layers")?;
    let mut blobs: Vec<Blob> = Vec::new();
    let named = std::iter::once(("the configuration", &parsed["config"]))
        .chain(layers.iter().map(|layer| ("a layer", layer)));
    for (what, descriptor) in named {
        let entry = blob(&found, descriptor, what)?;
        if !blobs.iter().any(|blob| blob.digest == entry.digest) {
            blobs.push(Blob {
                digest: entry.digest.clone(),
                size: entry.size,
                offset: entry.offset,
            });
        }
    }
    Ok(Layout {
        file: file.to_owned(),
        digest: manifest.digest.clone(),
        media_type: media_type.to_owned(),
        manifest: bytes,
        blobs,
    })
}

/// Copies `blob` out of the layout into the new file `to`, hashing it on the
/// way.
///
/// # Errors
///
/// Returns a sentence when the layout cannot be read, the file cannot be
/// written, or the bytes copied are not the ones the digest names.
pub fn copy(layout: &Layout, blob: &Blob, to: &Path) -> Result<(), String> {
    let from = File::open(&layout.file)
        .and_then(|mut from| from.seek(SeekFrom::Start(blob.offset)).map(|_| from))
        .map_err(unreadable)?;
    let mut out = File::create_new(to)
        .map_err(|error| format!("{} cannot be written: {error}", to.display()))?;
    let mut hashing = Hashing {
        inner: from.take(blob.size),
        hasher: Sha256::new(),
    };
    // A read or a write that fails ends the copy short.
    let copied = io::copy(&mut hashing, &mut out).unwrap_or(0);
    if copied != blob.size {
        return Err(format!(
            "a blob {} cannot be copied out whole: {copied} of its {} bytes",
            blob.digest, blob.size
        ));
    }
    let hashed = format!("sha256:{}", hex(&hashing.hasher.finalize()));
    if hashed != blob.digest {
        return Err(mismatch("a blob", &blob.digest, &hashed));
    }
    Ok(())
}

/// Reads the tar once: `index.json`, and every blob with its digest; a
/// folder and every other file are passed over.
fn scan(file: &Path) -> Result<Found, String> {
    let mut archive = tar::Archive::new(File::open(file).map_err(unreadable)?);
    let mut found = Found::default();
    let mut kept = 0;
    let mut count = 0;
    // Raw: every header as the tar holds it, an extension header among them,
    // which the tar crate would otherwise read whole into memory to rename the
    // entry after it.
    let entries = archive
        .entries()
        .into_iter()
        .flat_map(|entries| entries.raw(true));
    for entry in entries {
        let mut entry = entry.map_err(not_tar)?;
        count += 1;
        if count > ENTRIES {
            return Err(format!("it holds more than the {ENTRIES} entries it may"));
        }
        // The name the header itself holds: 256 bytes at most.
        let raw = entry.path_bytes().into_owned();
        let name = raw.strip_prefix(b"./").unwrap_or(&raw).to_vec();
        let shown = format!(
            "{:?}",
            String::from_utf8_lossy(&name[..name.len().min(SHOWN)])
        );
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        let extension = [
            (kind.is_gnu_longname(), "a GNU long name"),
            (kind.is_gnu_longlink(), "a GNU long link"),
            (kind.is_pax_local_extensions(), "a pax header"),
            (kind.is_pax_global_extensions(), "a global pax header"),
        ]
        .into_iter()
        .find_map(|(is, what)| is.then_some(what));
        if let Some(what) = extension {
            return Err(format!(
                "it holds {what} of {} bytes, which the build docker does not write; a layout \
                 is read with the names and sizes its headers of 512 bytes hold, and nothing \
                 extends them",
                entry.size()
            ));
        }
        if !kind.is_file() {
            return Err(format!(
                "it holds {shown}, which is no plain file and no folder; a layout is read as \
                 data, and no link in it is followed"
            ));
        }
        let size = entry.size();
        let offset = entry.raw_file_position();
        let blob = name
            .strip_prefix(b"blobs/sha256/")
            .map(|hex| String::from_utf8_lossy(hex).into_owned());
        let twice = if name == b"index.json" {
            if size > INDEX {
                return Err(format!(
                    "its index.json is {size} bytes, more than the {INDEX} it may be"
                ));
            }
            let (_, bytes) = through(&mut entry, size, &shown, Keep::All)?;
            found.index.replace(bytes.unwrap_or_default()).is_some()
        } else if let Some(hex) = blob {
            let keep = if size <= MANIFEST {
                Keep::Json
            } else {
                Keep::None
            };
            let (digest, bytes) = through(&mut entry, size, &shown, keep)?;
            kept += bytes.as_ref().map_or(0, |bytes| bytes.len() as u64);
            if kept > KEPT {
                return Err(format!(
                    "its blobs that read as JSON are more than the {KEPT} bytes it may hold"
                ));
            }
            let entry = Entry {
                size,
                offset,
                digest,
                kept: bytes,
            };
            found.blobs.insert(hex, entry).is_some()
        } else {
            false
        };
        if twice {
            return Err(format!("it holds two entries named {shown}"));
        }
    }
    Ok(found)
}

/// Which bytes of an entry the reading keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// None.
    None,
    /// All of them.
    All,
    /// All of them when the entry starts as JSON does, with `{`.
    Json,
}

/// Reads an entry of `size` bytes, called `shown`, to its end: its digest,
/// and the bytes `keep` names.
fn through(
    entry: &mut dyn Read,
    size: u64,
    shown: &str,
    keep: Keep,
) -> Result<(String, Option<Vec<u8>>), String> {
    let mut hasher = Sha256::new();
    let mut bytes = (keep != Keep::None).then(Vec::new);
    let mut piece = vec![0; 1 << 16];
    let mut read: u64 = 0;
    loop {
        // A read that fails ends the entry short.
        let count = entry.read(&mut piece).unwrap_or(0);
        if count == 0 {
            break;
        }
        hasher.update(&piece[..count]);
        if read == 0 && keep == Keep::Json && piece[0] != b'{' {
            bytes = None;
        }
        if let Some(bytes) = &mut bytes {
            bytes.extend_from_slice(&piece[..count]);
        }
        read += count as u64;
    }
    if read != size {
        return Err(format!(
            "it ends inside {shown}: {read} of its {size} bytes can be read"
        ));
    }
    Ok((format!("sha256:{}", hex(&hasher.finalize())), bytes))
}

/// The blob entry a descriptor names, `what` in what it says, of the size the
/// descriptor gives and with the digest that names it.
fn blob<'f>(found: &'f Found, descriptor: &Value, what: &str) -> Result<&'f Entry, String> {
    let digest = descriptor["digest"].as_str().unwrap_or_default();
    let Some(hex) = digest.strip_prefix("sha256:").filter(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    }) else {
        return Err(format!(
            "it names {what} by {digest:?}, which is no SHA-256 digest"
        ));
    };
    let Some(size) = descriptor["size"].as_u64() else {
        return Err(format!("it names {what} {digest} without its size"));
    };
    let Some(entry) = found.blobs.get(hex) else {
        return Err(format!(
            "it names {what} {digest}, and holds no blob of that digest"
        ));
    };
    if entry.size != size {
        return Err(format!(
            "it names {what} {digest} of {size} bytes, and the blob is {} bytes",
            entry.size
        ));
    }
    if entry.digest != digest {
        return Err(mismatch(what, digest, &entry.digest));
    }
    Ok(entry)
}

/// The sentence for bytes whose digest is not the one that names them.
fn mismatch(what: &str, named: &str, hashed: &str) -> String {
    format!("{what} {named} has the digest {hashed}")
}

/// Why the file cannot be read.
fn unreadable(error: impl std::fmt::Display) -> String {
    format!("it cannot be read: {error}")
}

/// Why the file does not read as a tar.
fn not_tar(error: impl std::fmt::Display) -> String {
    format!("it does not read as a tar: {error}")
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
    inner: R,
    hasher: Sha256,
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buffer);
        read.inspect(|count| self.hasher.update(&buffer[..*count]))
    }
}
