//! Unpacking the gems of a program on Ruby.
//!
//! A gem is a plain tar that holds the description of the gem, `metadata.gz`,
//! and its files, `data.tar.gz`. The tool unpacks the files of each gem into a
//! folder of its own below [`GEMS`], named `<name>-<version>` as the
//! description gives them, and writes [`LOAD_PATH`]: the folders Ruby loads
//! the program from, each gem's `require_paths`, in the order of the gems. No
//! installer runs, so nothing of a gem runs while it is put in place. A gem
//! that names a native extension is refused: its extension would have to be
//! compiled, and the tool compiles nothing.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use yaml_rust2::{Yaml, YamlLoader};

use super::cannot;

/// The file, in the folder of a program unpacked from gems, that lists the
/// folders Ruby loads it from, as a JSON array of paths from that folder with
/// `/` between their parts. It is written last of the gems' files, so it
/// shows that they are there.
pub const LOAD_PATH: &str = "load-path.json";

/// The folder, in the folder of a program unpacked from gems, that holds one
/// folder per gem.
pub const GEMS: &str = "gems";

/// What the description of a gem says that the tool needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Description {
    /// Its name.
    pub name: String,
    /// Its version.
    pub version: String,
    /// The folders of the gem Ruby loads it from, each a path from the gem's
    /// folder.
    pub require_paths: Vec<String>,
}

/// Unpacks the gems `files`, a program and its companions, into `dir`, and
/// writes [`LOAD_PATH`] last.
///
/// # Errors
///
/// Returns a sentence when a gem cannot be read or unpacked, when its
/// description does not read, or when it names a native extension.
pub fn unpack(files: &[PathBuf], dir: &Path) -> Result<(), String> {
    let mut load_path = Vec::new();
    for file in files {
        let (metadata, data) = parts(file)?;
        let gem = described(&metadata).map_err(|problem| {
            format!("the gem {} cannot be unpacked: {problem}", file.display())
        })?;
        let folder = format!("{}-{}", gem.name, gem.version);
        let target = dir.join(GEMS).join(&folder);
        fs::create_dir_all(&target)
            .and_then(|()| tar::Archive::new(GzDecoder::new(data.as_slice())).unpack(&target))
            .map_err(cannot("cannot be unpacked", file))?;
        load_path.extend(
            gem.require_paths
                .iter()
                .map(|path| format!("{GEMS}/{folder}/{path}")),
        );
    }
    let list = dir.join(LOAD_PATH);
    fs::write(&list, serde_json::Value::from(load_path).to_string())
        .map_err(cannot("cannot be written", &list))
}

/// The folders Ruby loads the program unpacked into `dir` from, as
/// [`LOAD_PATH`] lists them.
///
/// # Errors
///
/// Returns a sentence when the list cannot be read or is no list of paths.
pub fn load_path(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let list = dir.join(LOAD_PATH);
    let text = fs::read_to_string(&list).map_err(cannot("cannot be read", &list))?;
    let paths: Vec<String> = serde_json::from_str(&text).map_err(|error| {
        format!(
            "{} is no list of the folders to load from: {error}",
            list.display()
        )
    })?;
    Ok(paths
        .iter()
        .map(|path| super::find::below(dir, path))
        .collect())
}

/// The description and the files of a gem, each still compressed with gzip
/// as the gem holds them.
fn parts(file: &Path) -> Result<(Vec<u8>, Vec<u8>), String> {
    let entries = fs::File::open(file)
        .and_then(|source| {
            tar::Archive::new(source).entries().and_then(|entries| {
                entries
                    .map(|entry| {
                        entry.and_then(|mut entry| {
                            let name = entry.path_bytes().into_owned();
                            let mut bytes = Vec::new();
                            entry.read_to_end(&mut bytes).map(|_| (name, bytes))
                        })
                    })
                    .collect::<std::io::Result<Vec<(Vec<u8>, Vec<u8>)>>>()
            })
        })
        .map_err(cannot("cannot be read as a gem", file))?;
    let part = |wanted: &[u8]| {
        entries
            .iter()
            .find(|(name, _)| name.as_slice() == wanted)
            .map(|(_, bytes)| bytes)
    };
    let (Some(metadata), Some(data)) = (part(b"metadata.gz"), part(b"data.tar.gz")) else {
        return Err(format!(
            "{} is no gem: a gem holds metadata.gz and data.tar.gz",
            file.display()
        ));
    };
    let mut text = Vec::new();
    GzDecoder::new(metadata.as_slice())
        .read_to_end(&mut text)
        .map_err(cannot("cannot be read as a gem", file))?;
    Ok((text, data.clone()))
}

/// What the description of a gem, the YAML of `metadata.gz`, says.
///
/// # Errors
///
/// Returns why it does not read: it is no YAML, it names no name or no
/// version, either would make no name of a folder, a folder to load from
/// leaves the gem's folder, or it names a native extension.
pub fn described(metadata: &[u8]) -> Result<Description, String> {
    let text =
        std::str::from_utf8(metadata).map_err(|_| "its description is not UTF-8".to_owned())?;
    let documents = YamlLoader::load_from_str(text)
        .map_err(|error| format!("its description is no YAML: {error}"))?;
    let spec = documents.first().unwrap_or(&Yaml::BadValue);
    let name = spec["name"].as_str().filter(|name| plain(name));
    let version = spec["version"]["version"]
        .as_str()
        .filter(|version| plain(version));
    let (Some(name), Some(version)) = (name, version) else {
        return Err(
            "its description names no name and version of letters, digits, '.', '-' and '_'"
                .to_owned(),
        );
    };
    let extensions = spec["extensions"].as_vec().map_or(0, Vec::len);
    if extensions > 0 {
        return Err(format!(
            "{name} {version} names a native extension, which would have to be compiled, and the \
             tool compiles nothing"
        ));
    }
    let require_paths = match &spec["require_paths"] {
        Yaml::BadValue => vec!["lib".to_owned()],
        paths => paths
            .as_vec()
            .map(|paths| {
                paths
                    .iter()
                    .map(|path| path.as_str().filter(|path| inside(path)).map(str::to_owned))
                    .collect::<Option<Vec<String>>>()
            })
            .unwrap_or_default()
            .ok_or_else(|| {
                format!(
                    "{name} {version} names a folder to load from that is no path inside the gem"
                )
            })?,
    };
    Ok(Description {
        name: name.to_owned(),
        version: version.to_owned(),
        require_paths,
    })
}

/// Whether a name or a version makes the name of a folder as it is.
fn plain(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('.')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// Whether a path of the description stays inside the gem's folder: parts
/// with `/` between them, none empty, `.` or `..`.
fn inside(path: &str) -> bool {
    path.split('/')
        .all(|part| !part.is_empty() && part != "." && part != ".." && !part.contains('\\'))
}
