//! The artifacts of a workflow run as the API of GitHub serves them, for the
//! doubles of the release stage: the listing of the run, the call that
//! redirects to an archive, and the storage that holds the archives, on the
//! double's own address, so that one double plays both hosts.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use nebensound_repo::build::cargo_package::sha256;
use serde_json::{Value, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// The number of the run the tests hand the stage.
pub const RUN: u64 = 4711;

/// The path of the first page of the run's listing, below the repository.
pub const LISTING: &str = "actions/runs/4711/artifacts?per_page=100&page=1";

/// An answer of a double: its status, its body, the address it redirects
/// to, if it does, and whether its head announces the length of its body.
pub struct Answer {
    pub status: u16,
    pub body: Vec<u8>,
    pub location: Option<String>,
    pub announced: bool,
}

impl Answer {
    /// The answer as HTTP, with the connection closed after it. Without a
    /// length in its head, the end of the connection ends the body.
    pub fn http(&self) -> Vec<u8> {
        let mut head = format!(
            "HTTP/1.1 {} Answer\r\nContent-Type: application/json\r\n",
            self.status
        );
        if self.announced {
            let _ = write!(head, "Content-Length: {}\r\n", self.body.len());
        }
        if let Some(location) = &self.location {
            let _ = write!(head, "Location: {location}\r\n");
        }
        head.push_str("Connection: close\r\n\r\n");
        let mut bytes = head.into_bytes();
        bytes.extend_from_slice(&self.body);
        bytes
    }
}

/// The artifacts of the run, as the builds handed them on.
#[derive(Debug, Default, Clone)]
pub struct Run {
    /// The listing, in the order they were handed on.
    pub listing: Vec<Value>,
    /// The archive of each artifact, by its number.
    pub archives: BTreeMap<u64, Vec<u8>>,
    /// The address the API names for an archive instead of the double's
    /// storage, by the number of the artifact.
    pub addresses: BTreeMap<u64, String>,
    /// The bytes the storage serves for an archive instead of the archive,
    /// by the number of the artifact.
    pub served: BTreeMap<u64, Vec<u8>>,
    /// The artifacts whose archive the storage serves without announcing
    /// its length.
    pub unannounced: BTreeSet<u64>,
}

impl Run {
    /// Hands on an artifact of this name whose archive holds these files,
    /// and returns its number.
    pub fn hand_on(&mut self, name: &str, files: &[(&str, &[u8])]) -> u64 {
        self.hand_on_archive(name, zipped(files))
    }

    /// Hands on an artifact of this name with this archive, and returns its
    /// number: one above every number before it.
    pub fn hand_on_archive(&mut self, name: &str, archive: Vec<u8>) -> u64 {
        let id = 501 + self.listing.len() as u64;
        self.listing.push(json!({
            "id": id,
            "name": name,
            "size_in_bytes": archive.len(),
            "expired": false,
            "digest": format!("sha256:{}", sha256(&archive)),
            "created_at": "2026-12-01T12:00:00Z",
        }));
        self.archives.insert(id, archive);
        id
    }

    /// The entry of the artifact `id` in the listing.
    pub fn entry(&mut self, id: u64) -> &mut Value {
        self.listing
            .iter_mut()
            .find(|entry| entry["id"] == id)
            .expect("an artifact handed on")
    }

    /// The double's answer to `method` on `path`, below the repository or
    /// `/storage/<id>`, when it is a call about the artifacts. `address` is
    /// where the double answers.
    pub fn answer(&self, address: &str, method: &str, path: &str) -> Option<Answer> {
        if method != "GET" {
            return None;
        }
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        if path == format!("actions/runs/{RUN}/artifacts") {
            // As GitHub pages: the first page and 30 a page by default.
            let parameter = |name: &str, default: usize| {
                query
                    .split('&')
                    .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
                    .map_or(default, |value| value.parse().expect("a number"))
            };
            let page = parameter("page", 1);
            let per_page = parameter("per_page", 30);
            let listed: Vec<Value> = self
                .listing
                .iter()
                .skip((page - 1) * per_page)
                .take(per_page)
                .cloned()
                .collect();
            let body = json!({ "total_count": self.listing.len(), "artifacts": listed });
            return Some(json_answer(200, &body));
        }
        if let Some(id) = path
            .strip_prefix("actions/artifacts/")
            .and_then(|rest| rest.strip_suffix("/zip"))
        {
            let id: u64 = id.parse().expect("a number");
            if !self.archives.contains_key(&id) {
                return Some(json_answer(404, &json!({ "message": "Not Found" })));
            }
            let location = self
                .addresses
                .get(&id)
                .cloned()
                .unwrap_or_else(|| format!("{address}/storage/{id}"));
            return Some(Answer {
                status: 302,
                body: Vec::new(),
                location: Some(location),
                announced: true,
            });
        }
        let id: u64 = path.strip_prefix("/storage/")?.parse().expect("a number");
        let body = self
            .served
            .get(&id)
            .or_else(|| self.archives.get(&id))
            .cloned()
            .expect("an archive handed on");
        Some(Answer {
            status: 200,
            body,
            location: None,
            announced: !self.unannounced.contains(&id),
        })
    }
}

fn json_answer(status: u16, body: &Value) -> Answer {
    Answer {
        status,
        body: body.to_string().into_bytes(),
        location: None,
        announced: true,
    }
}

/// A ZIP archive of these files, at its top, stored, as an artifact of a
/// build is packed.
pub fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
    zip_with(|writer| {
        for (name, bytes) in files {
            writer.start_file(*name, stored()).expect("an entry");
            writer.write_all(bytes).expect("its bytes");
        }
    })
}

/// A ZIP archive that `build` writes.
pub fn zip_with(build: impl FnOnce(&mut ZipWriter<Cursor<Vec<u8>>>)) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    build(&mut writer);
    writer.finish().expect("the archive").into_inner()
}

/// An entry stored as it is, a plain file readable by everyone.
pub fn stored() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .unix_permissions(0o644)
}
