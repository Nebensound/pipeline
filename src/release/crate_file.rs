//! The `.crate` file a build handed on, read as data.
//!
//! The publish target `crates.io` uploads the file of the build's artifact as
//! it is, and writes the header of the registry's publish call from the
//! `Cargo.toml` inside it ([`metadata`]). The file is read here, by the tool
//! itself: gzip, then tar, in memory, entry by entry. Nothing of it is unpacked
//! to disk, and nothing of it is started.
//!
//! Like every artifact it is hostile input, so everything that is not what
//! Cargo packages stops the stage, named ([`read`]):
//!
//! - the file, what it unpacks to, or a file read from it, the manifest or the
//!   readme, is larger than the [`Limits`] allow; the file is read with that
//!   bound, and the stream to its last byte;
//! - its name is no name of a crate ([`valid_name`]);
//! - it is no gzip-compressed tar;
//! - an entry is no plain file: a link, a folder or anything else;
//! - an entry lies outside `<name>-<version>/`, or its path is absolute, holds
//!   an empty part, `.`, `..`, a backslash or a control character, or is no
//!   UTF-8;
//! - two entries carry the same path, or two entries at the root are named
//!   `Cargo.toml` in any capitals;
//! - data follows the end of the archive (other than the zeros that pad it),
//!   the compressed stream is cut off, or a second one follows it;
//! - there is no `<name>-<version>/Cargo.toml`, or it is no TOML, or its
//!   package carries another name or version;
//! - the readme the manifest names is not in the file, or is no UTF-8.

use std::collections::BTreeSet;
use std::io::{self, Read};
use std::path::Path;

use flate2::bufread::GzDecoder;
use serde_json::{Map, Value, json};
use toml::Table;

use crate::build::cargo_package::sha256;

/// How much of a crate is read at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The largest file read.
    pub file: u64,
    /// The most bytes the file may unpack to, headers of the entries
    /// included.
    pub unpacked: u64,
    /// The largest file read out of the crate into memory: the manifest and
    /// the readme.
    pub text: u64,
}

impl Limits {
    /// What a run reads at most: a crate on crates.io is far below each.
    pub const RUN: Self = Self {
        file: 64 * 1024 * 1024,
        unpacked: 512 * 1024 * 1024,
        text: 10 * 1024 * 1024,
    };
}

/// The file name Cargo gives the manifest inside a crate.
const MANIFEST: &str = "Cargo.toml";

/// A `.crate` file, read.
#[derive(Debug, Clone, PartialEq)]
pub struct Crate {
    /// The name of its package.
    pub name: String,
    /// Its version.
    pub version: String,
    /// The bytes of the file, as they are uploaded.
    pub bytes: Vec<u8>,
    /// Their SHA-256, in small hexadecimal digits: what the index calls
    /// `cksum`.
    pub sha256: String,
    /// The `Cargo.toml` inside it.
    pub manifest: Table,
    /// The readme its manifest names, by its path inside the package, and its
    /// text; [`None`] when it names none.
    pub readme: Option<(String, String)>,
}

/// Reads the crate at `file`, which a build named `<name>-<version>.crate`,
/// for the release of `version`, within the limits of a run.
///
/// # Errors
///
/// Returns the sentence that says why the file is not a crate of that
/// version (see [the module](self)).
pub fn read(file: &Path, version: &str) -> Result<Crate, String> {
    read_within(file, version, Limits::RUN)
}

/// [`read`] within these limits.
///
/// # Errors
///
/// As [`read`].
pub fn read_within(file: &Path, version: &str, limits: Limits) -> Result<Crate, String> {
    let shown = file.display();
    let base = file
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let name = base
        .strip_suffix(".crate")
        .and_then(|stem| stem.strip_suffix(&format!("-{version}")))
        .filter(|name| valid_name(name))
        .ok_or_else(|| {
            format!(
                "the artifact holds {base}, and a crate of {version} is named \
                 <name>-{version}.crate, its name an ASCII letter and then at most 63 ASCII \
                 letters, digits, `-` and `_`"
            )
        })?;
    let bytes = bounded_file(file, limits.file)?;
    let prefix = format!("{name}-{version}");
    let manifest_path = format!("{prefix}/{MANIFEST}");
    let mut found = None;
    walk(&bytes, &prefix, limits, &mut |path, entry| {
        if path == manifest_path {
            found = Some(text(entry, path, limits.text)?);
        }
        Ok(())
    })
    .map_err(|problem| format!("the crate {shown} {problem}"))?;
    let manifest_text =
        found.ok_or_else(|| format!("the crate {shown} holds no {manifest_path}"))?;
    let manifest: Table = manifest_text
        .parse()
        .map_err(|error| format!("the {manifest_path} in the crate {shown} is no TOML: {error}"))?;
    let package = manifest.get("package").and_then(toml::Value::as_table);
    let field = |key: &str| {
        package
            .and_then(|package| package.get(key))
            .and_then(toml::Value::as_str)
    };
    if field("name") != Some(name) || field("version") != Some(version) {
        return Err(format!(
            "the {manifest_path} in the crate {shown} names the package {} at {}, and the file \
             is named for {name} at {version}",
            field("name").unwrap_or("<none>"),
            field("version").unwrap_or("<none>"),
        ));
    }
    let readme = match field("readme") {
        None => None,
        Some(readme) => {
            let wanted = format!("{prefix}/{}", readme.trim_start_matches("./"));
            let mut content = None;
            walk(&bytes, &prefix, limits, &mut |path, entry| {
                if path == wanted {
                    content = Some(text(entry, path, limits.text)?);
                }
                Ok(())
            })
            .map_err(|problem| format!("the crate {shown} {problem}"))?;
            let content = content.ok_or_else(|| {
                format!("the manifest of the crate {shown} names the readme {readme}, and the crate holds no {wanted}")
            })?;
            Some((readme.to_owned(), content))
        }
    };
    Ok(Crate {
        name: name.to_owned(),
        version: version.to_owned(),
        sha256: sha256(&bytes),
        bytes,
        manifest,
        readme,
    })
}

/// The bytes of the file, no more than `limit` of them.
fn bounded_file(file: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let shown = file.display();
    let opened = std::fs::File::open(file)
        .map_err(|error| format!("the crate {shown} cannot be read: {error}"))?;
    let mut bytes = Vec::new();
    Bounded::new(opened, limit)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("the crate {shown} cannot be read: {error}"))?;
    Ok(bytes)
}

/// Walks every entry of the gzip-compressed tar `bytes`, each held against
/// [the rules](self), and hands the path and the reader of each to `visit`.
///
/// # Errors
///
/// The sentence, behind the name of the crate, that says what is wrong.
fn walk(
    bytes: &[u8],
    prefix: &str,
    limits: Limits,
    visit: &mut dyn FnMut(&str, &mut dyn Read) -> Result<(), String>,
) -> Result<(), String> {
    let unpacked = Bounded::new(GzDecoder::new(bytes), limits.unpacked);
    let mut archive = tar::Archive::new(unpacked);
    let unreadable = |error: io::Error| format!("cannot be read as a gzip-compressed tar: {error}");
    let mut seen = BTreeSet::new();
    let mut manifests = Vec::new();
    // Entries are only refused once reading has begun, which it has not.
    for entry in archive.entries().into_iter().flatten() {
        let mut entry = entry.map_err(unreadable)?;
        let raw = entry.path_bytes().into_owned();
        let path = String::from_utf8(raw)
            .map_err(|_| "holds an entry whose path is no UTF-8".to_owned())?;
        // A reader on Windows takes a backslash for a separator.
        if path.contains('\\') {
            return Err(format!(
                "holds {path:?}, whose path holds a backslash, which a reader could take for a \
                 separator"
            ));
        }
        let kind = entry.header().entry_type();
        if kind.is_symlink() || kind.is_hard_link() {
            return Err(format!("holds {path:?}, which is a link"));
        }
        if !kind.is_file() {
            return Err(format!("holds {path:?}, which is no plain file"));
        }
        let parts: Vec<&str> = path.split('/').collect();
        let well_formed = parts.len() >= 2
            && parts.first() == Some(&prefix)
            && parts.iter().all(|part| {
                !part.is_empty()
                    && *part != "."
                    && *part != ".."
                    && !part.chars().any(char::is_control)
            });
        if !well_formed {
            return Err(format!(
                "holds {path:?}, which does not lie inside {prefix}/ as a plain path"
            ));
        }
        if !seen.insert(path.clone()) {
            return Err(format!("holds {path:?} twice"));
        }
        // crates.io takes every entry at the root named so, in any capitals,
        // for a manifest.
        if parts.len() == 2 && parts[1].eq_ignore_ascii_case(MANIFEST) {
            manifests.push(path.clone());
            if manifests.len() > 1 {
                return Err(format!(
                    "holds two manifests, {}, which a reader could take differently",
                    manifests.join(" and ")
                ));
            }
        }
        visit(&path, &mut entry)?;
    }
    // To the last byte: the end of the archive is followed by nothing but the
    // zeros that pad it, the compressed stream ends whole, and nothing follows
    // it, so no reader finds more than the tool read.
    let mut unpacked = archive.into_inner();
    let mut rest = [0_u8; 8192];
    loop {
        let read = unpacked.read(&mut rest).map_err(unreadable)?;
        if read == 0 {
            break;
        }
        if rest[..read].iter().any(|byte| *byte != 0) {
            return Err("holds data after the end of its archive".to_owned());
        }
    }
    if !unpacked.inner.into_inner().is_empty() {
        return Err("holds a second compressed stream after its first".to_owned());
    }
    Ok(())
}

/// Whether `name` is the name of a crate as crates.io takes it: an ASCII
/// letter, then ASCII letters, digits, `-` and `_`, 64 characters at most.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    name.len() <= 64
        && name
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic())
        && name
            .chars()
            .all(|each| each.is_ascii_alphanumeric() || each == '-' || each == '_')
}

/// The text of an entry, no more than `limit` bytes of it.
fn text(entry: &mut dyn Read, path: &str, limit: u64) -> Result<String, String> {
    let mut bytes = Vec::new();
    Bounded::new(entry, limit)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("holds {path:?}, which cannot be read: {error}"))?;
    String::from_utf8(bytes).map_err(|_| format!("holds {path:?}, which is no UTF-8"))
}

/// A reader that fails once more than `limit` bytes came from `inner`.
struct Bounded<R> {
    inner: R,
    read: u64,
    limit: u64,
}

impl<R> Bounded<R> {
    fn new(inner: R, limit: u64) -> Self {
        Self {
            inner,
            read: 0,
            limit,
        }
    }
}

impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.read += read as u64;
        if self.read > self.limit {
            return Err(io::Error::other(format!(
                "it is larger than {} bytes",
                self.limit
            )));
        }
        Ok(read)
    }
}

/// One dependency of a crate, as its manifest names it and the registry's
/// publish call takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    /// The name of the package it requires.
    pub name: String,
    /// The requirement on its version.
    pub requirement: String,
    /// `normal`, `dev` or `build`.
    pub kind: &'static str,
    /// The registry it comes from, when that is not the one published to.
    pub registry: Option<String>,
    /// The entry as the publish call takes it.
    pub json: Value,
}

/// The tables of a manifest that list dependencies, with the kind each gives.
const KINDS: [(&str, &str); 3] = [
    ("dependencies", "normal"),
    ("dev-dependencies", "dev"),
    ("build-dependencies", "build"),
];

/// Every dependency the manifest of a crate lists, also per platform, in the
/// order of the tables and of their keys.
///
/// # Errors
///
/// A sentence naming a dependency that names no version requirement: Cargo
/// packages none without one.
pub fn dependencies(manifest: &Table) -> Result<Vec<Dependency>, String> {
    let mut tables: Vec<(Option<&str>, &str, &Table)> = Vec::new();
    for (key, kind) in KINDS {
        if let Some(table) = manifest.get(key).and_then(toml::Value::as_table) {
            tables.push((None, kind, table));
        }
    }
    if let Some(platforms) = manifest.get("target").and_then(toml::Value::as_table) {
        for (platform, inner) in platforms {
            for (key, kind) in KINDS {
                if let Some(table) = inner.get(key).and_then(toml::Value::as_table) {
                    tables.push((Some(platform.as_str()), kind, table));
                }
            }
        }
    }
    let mut found = Vec::new();
    for (platform, kind, table) in tables {
        for (key, entry) in table {
            found.push(dependency(key, entry, kind, platform)?);
        }
    }
    Ok(found)
}

/// One dependency from its key and its entry.
fn dependency(
    key: &str,
    entry: &toml::Value,
    kind: &'static str,
    platform: Option<&str>,
) -> Result<Dependency, String> {
    let empty = Table::new();
    let (requirement, table) = match entry {
        toml::Value::String(requirement) => (Some(requirement.as_str()), &empty),
        toml::Value::Table(table) => (table.get("version").and_then(toml::Value::as_str), table),
        _ => (None, &empty),
    };
    let requirement = requirement.ok_or_else(|| {
        format!(
            "the dependency {key} names no version requirement, and a published crate needs one"
        )
    })?;
    let text = |field: &str| table.get(field).and_then(toml::Value::as_str);
    let flag = |fields: &[&str], default: bool| {
        fields
            .iter()
            .find_map(|field| table.get(*field).and_then(toml::Value::as_bool))
            .unwrap_or(default)
    };
    let name = text("package").unwrap_or(key).to_owned();
    let registry = text("registry-index").map(ToOwned::to_owned);
    let features: Vec<Value> = table
        .get("features")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_str)
        .map(|feature| Value::String(feature.to_owned()))
        .collect();
    let json = json!({
        "name": name,
        "version_req": requirement,
        "features": features,
        "optional": flag(&["optional"], false),
        "default_features": flag(&["default-features", "default_features"], true),
        "target": platform,
        "kind": kind,
        "registry": registry,
        "explicit_name_in_toml": text("package").map(|_| key),
    });
    Ok(Dependency {
        name,
        requirement: requirement.to_owned(),
        kind,
        registry,
        json,
    })
}

/// The JSON header of the registry's publish call for the crate: every field
/// Cargo's reference of the registry web API lists, filled from the
/// `Cargo.toml` inside the file, and the readme the manifest names, read from
/// inside it.
///
/// # Errors
///
/// A sentence naming a dependency without a version requirement.
pub fn metadata(found: &Crate) -> Result<Value, String> {
    let empty = Table::new();
    let package = found
        .manifest
        .get("package")
        .and_then(toml::Value::as_table)
        .unwrap_or(&empty);
    let text = |key: &str| {
        package
            .get(key)
            .and_then(toml::Value::as_str)
            .map_or(Value::Null, |value| Value::String(value.to_owned()))
    };
    let list = |key: &str| {
        Value::Array(
            package
                .get(key)
                .and_then(toml::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(toml::Value::as_str)
                .map(|value| Value::String(value.to_owned()))
                .collect(),
        )
    };
    let features: Map<String, Value> = found
        .manifest
        .get("features")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flatten()
        .map(|(name, enabled)| {
            let enabled = enabled
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(toml::Value::as_str)
                .map(|value| Value::String(value.to_owned()))
                .collect();
            (name.clone(), Value::Array(enabled))
        })
        .collect();
    let badges = found
        .manifest
        .get("badges")
        .and_then(|badges| serde_json::to_value(badges).ok())
        .unwrap_or_else(|| json!({}));
    let deps: Vec<Value> = dependencies(&found.manifest)?
        .into_iter()
        .map(|dependency| dependency.json)
        .collect();
    let (readme_file, readme) = found
        .readme
        .as_ref()
        .map_or((Value::Null, Value::Null), |(file, text)| {
            (Value::String(file.clone()), Value::String(text.clone()))
        });
    Ok(json!({
        "name": found.name,
        "vers": found.version,
        "deps": deps,
        "features": features,
        "authors": list("authors"),
        "description": text("description"),
        "documentation": text("documentation"),
        "homepage": text("homepage"),
        "readme": readme,
        "readme_file": readme_file,
        "keywords": list("keywords"),
        "categories": list("categories"),
        "license": text("license"),
        "license_file": text("license-file"),
        "repository": text("repository"),
        "badges": badges,
        "links": text("links"),
        "rust_version": text("rust-version"),
    }))
}

/// The body of the registry's publish call: the length of the JSON header as
/// a little-endian 32-bit number, the header, the length of the file the same
/// way, and the file.
///
/// Both lengths fit: the file and the readme in the header are no larger than
/// the [`Limits`] of a run allow.
#[must_use]
pub fn body(header: &Value, file: &[u8]) -> Vec<u8> {
    let header = header.to_string();
    let length = |bytes: usize| u32::try_from(bytes).unwrap_or(u32::MAX).to_le_bytes();
    let mut body = Vec::with_capacity(header.len() + file.len() + 8);
    body.extend_from_slice(&length(header.len()));
    body.extend_from_slice(header.as_bytes());
    body.extend_from_slice(&length(file.len()));
    body.extend_from_slice(file);
    body
}
