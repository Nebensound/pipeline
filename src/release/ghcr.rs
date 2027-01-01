//! The publish target `ghcr`: the image a unit's build `docker` handed on,
//! pushed to the GitHub Container Registry by the tool itself, through the
//! registry's HTTP API, with the token of the run.
//!
//! Nothing of the image is started or loaded, and Docker is not called: the
//! build handed on the OCI layout it built and tested, `image.tar`, as an
//! artifact of the run, and the stage reads it as data ([`super::oci`]). What
//! goes up is that layout, byte for byte: every blob the manifest names and
//! the manifest itself, whose digest is the image's identity.
//!
//! Each unit has an image of its own: `<registry>/<owner>/<repository>` for
//! the repository, `<registry>/<owner>/<repository>/<component>` for a
//! component, all in small letters ([`image`]). An image gets two tags that
//! are written once and never moved, the version (`X.Y.Z`, without the
//! unit's prefix) and the commit it was built from (`sha-<the full SHA>`),
//! and `latest`, which a full release moves and a pre-release never does.
//!
//! Before anything is written, for every unit to release that publishes here
//! (`prepare`):
//!
//! - a unit whose release is published already pushes nothing and asks
//!   nothing of the artifacts or of the registry: a release is published only
//!   after its image is pushed with its tags;
//! - the name of its image is one a registry takes;
//! - the artifact of its build is there, of this version and this commit, and
//!   holds `image.tar` and nothing else, no larger than [`IMAGE_LIMIT`];
//! - the layout in it is what the build writes, every blob of it holds the
//!   bytes its digest names ([`super::oci::read`]);
//! - neither of the two fixed tags stands on another image in the registry.
//!   A tag that stands on this image already is kept, as after an earlier
//!   attempt.
//!
//! Then, after the crates of `crates.io` are uploaded and listed, every image
//! is pushed: every blob the registry does not hold, copied out of the layout
//! and hashed again on the way, then the manifest under each tag still to
//! write. The registry has to answer every push of the manifest with the
//! digest of the manifest in the layout, or the stage fails by name. A push
//! that fails ends the stage; what went up stands, and a re-run completes it.
//!
//! The token of the run goes to the registry's host alone. The stage asks the
//! registry how to authenticate (`GET /v2/`) and fetches a token for the push
//! from the address it names, which has to be on the same host; a token that
//! address hands out is masked in the log at once. An upload address on
//! another host gets no credential, and no redirect is followed. Every
//! request has a limit of time and of the bytes it may answer with.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::Value;

use super::curl::{self, Body, Service};
use super::oci::{self, Layout};
use super::{Artifacts, Declared, Existing, Planned, Report, assets};
use crate::UnitName;
use crate::build::cargo_package::encoded;

/// The publish target this module is, as the register names it.
pub const TARGET: &str = "ghcr";

/// Where the registry answers.
pub const REGISTRY: &str = "https://ghcr.io";

/// The variable that names another address of the registry, for a double of
/// it in a test.
pub const REGISTRY_VARIABLE: &str = "NEBENSOUND_GHCR_REGISTRY";

/// The variable that names the user the token of the run belongs to.
pub const ACTOR: &str = "GITHUB_ACTOR";

/// The one file the artifact of the build holds.
pub const FILE: &str = "image.tar";

/// The largest artifact of an image, and the largest `image.tar` in it, in
/// bytes.
pub const IMAGE_LIMIT: u64 = 4 << 30;

/// The most bytes an answer of the registry may have, its head included.
pub const ANSWER_LIMIT: u64 = 1 << 20;

/// How long the requests of the registry may take at most, in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Times {
    /// A call: a question, a token, the start of an upload, a manifest.
    pub call: u64,
    /// The upload of a blob.
    pub blob: u64,
}

impl Times {
    /// What a run allows: a minute for a call, ten for a blob.
    pub const RUN: Self = Self {
        call: 60,
        blob: 600,
    };
}

/// The one tag that moves.
const LATEST: &str = "latest";

/// How long a token of the registry lives, in seconds, when the registry
/// names no time: what the specification of the token gives.
pub const TOKEN_LIFE: u64 = 60;

/// How long before its end a token is fetched again.
const MARGIN: Duration = Duration::from_secs(10);

/// The media types a manifest of a tag is asked for in.
const ACCEPT: &str = "Accept: application/vnd.oci.image.manifest.v1+json, \
                      application/vnd.oci.image.index.v1+json, \
                      application/vnd.docker.distribution.manifest.v2+json, \
                      application/vnd.docker.distribution.manifest.list.v2+json";

/// How to reach the registry.
#[derive(Clone, PartialEq, Eq)]
pub struct Ghcr {
    /// The address of the registry, without a slash at the end.
    pub registry: String,
    /// The user the token belongs to.
    pub user: String,
    /// The token of the run.
    pub token: String,
    /// Where curl is looked for: the `PATH`.
    pub search_path: OsString,
    /// Where the blobs are copied out for their upload, each folder of its
    /// own.
    pub scratch: PathBuf,
    /// How long a request may take.
    pub times: Times,
}

impl std::fmt::Debug for Ghcr {
    // The token is shown as stars, so that no `{:?}` puts it in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ghcr")
            .field("registry", &self.registry)
            .field("user", &self.user)
            .field("token", &"***")
            .field("search_path", &self.search_path)
            .field("scratch", &self.scratch)
            .field("times", &self.times)
            .finish()
    }
}

impl Ghcr {
    /// The registry of a run: [`REGISTRY`], unless [`REGISTRY_VARIABLE`]
    /// names a double of it, a loopback address of the computer with a port
    /// ([`curl::loopback`]) and nothing else. `optional` gives a variable
    /// that is set and not empty, `owner` is the owner of the repository,
    /// the user when [`ACTOR`] names none, and `token` the token of the run.
    ///
    /// # Errors
    ///
    /// Returns the sentence of `optional`, or one that names
    /// [`REGISTRY_VARIABLE`] when it names any other address.
    pub fn read(
        optional: &dyn Fn(&str) -> Result<Option<String>, String>,
        owner: &str,
        token: &str,
        search_path: OsString,
    ) -> Result<Self, String> {
        let registry = match optional(REGISTRY_VARIABLE)? {
            None => REGISTRY.to_owned(),
            Some(given) if curl::loopback(&given) => given.trim_end_matches('/').to_owned(),
            Some(given) => {
                return Err(format!(
                    "{REGISTRY_VARIABLE} is {given:?}, and it may name only a loopback address \
                     of the computer with a port, such as http://127.0.0.1:4711, for a double of \
                     the registry in a test"
                ));
            }
        };
        Ok(Self {
            registry,
            user: optional(ACTOR)?.unwrap_or_else(|| owner.to_owned()),
            token: token.to_owned(),
            search_path,
            scratch: std::env::temp_dir(),
            times: Times::RUN,
        })
    }

    /// The host of the registry, with its port where it names one: what an
    /// image's name starts with.
    #[must_use]
    pub fn host(&self) -> &str {
        self.registry
            .split_once("://")
            .map_or(self.registry.as_str(), |(_, rest)| rest)
            .split('/')
            .next()
            .unwrap_or_default()
    }
}

/// The name of a unit's image in the registry, without the host: the
/// repository (`owner/name`) for the repository, and the component's name
/// below it for a component, in small letters.
#[must_use]
pub fn image(repository: &str, unit: &UnitName) -> String {
    let base = repository.to_lowercase();
    match unit {
        UnitName::Repository => base,
        UnitName::Component(name) => format!("{base}/{name}"),
    }
}

/// Whether a registry takes `name` as the name of an image: parts of small
/// letters and digits, separated by one `.`, one or two `_` or any number of
/// `-`, the parts of the path separated by `/`.
#[must_use]
pub fn valid(name: &str) -> bool {
    Regex::new(
        r"^[a-z0-9]+(?:(?:\.|_|__|-+)[a-z0-9]+)*(?:/[a-z0-9]+(?:(?:\.|_|__|-+)[a-z0-9]+)*)*$",
    )
    .is_ok_and(|pattern| pattern.is_match(name))
}

/// The units that publish to the registry, each with the largest artifact
/// it takes.
#[must_use]
pub fn with_limit(mut units: Vec<Declared>) -> Vec<Declared> {
    for unit in &mut units {
        unit.limit = Some(IMAGE_LIMIT);
    }
    units
}

/// An image of the run, held against the registry and ready to go up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// The label of its unit, for what the stage says.
    pub label: String,
    /// Its name in the registry, without the host.
    pub name: String,
    /// The tags to write, in this order.
    pub tags: Vec<String>,
    /// Whether both fixed tags stand on it already, so that the registry
    /// holds every blob.
    pub held: bool,
    /// Its layout.
    pub layout: Layout,
}

/// What `prepare` works with.
pub(super) struct Given<'a> {
    /// The units that publish to the registry.
    pub declared: &'a [Declared],
    /// The artifacts of the run's builds.
    pub artifacts: &'a Artifacts<'a>,
    /// The releases of the repository, read once.
    pub existing: &'a Existing<'a>,
    /// The commit pushed.
    pub head: &'a str,
    /// The repository, `owner/name`.
    pub repository: &'a str,
    /// How to reach the registry.
    pub ghcr: &'a Ghcr,
}

/// Holds every unit to release that publishes to the registry against what
/// its push needs, writing nothing: the images to push, or [`None`] when
/// something stands in the way, each reason named.
///
/// # Errors
///
/// Returns a sentence when a call fails.
pub(super) fn prepare(
    releases: &[(&Planned, Option<&str>)],
    given: &Given<'_>,
    report: &mut Report<'_, '_>,
) -> Result<Option<Vec<Image>>, String> {
    let host = given.ghcr.host().to_owned();
    let mut problems = Vec::new();
    let mut read = Vec::new();
    for (unit, _) in releases {
        let Some(declared) = given.declared.iter().find(|each| each.name == unit.name) else {
            continue;
        };
        let label = unit.name.to_string();
        // A release is published only after its image is pushed.
        if given.existing.published(&unit.tag)? {
            report.line(&format!(
                "{label}: the release {} is published already, so its image is not pushed \
                 again.",
                unit.tag
            ));
            continue;
        }
        let name = image(given.repository, &unit.name);
        if !valid(&name) {
            problems.push(format!(
                "{label}: {host}/{name} is no name a registry takes for an image: its parts \
                 are small letters and digits, separated by one '.', one or two '_' or any \
                 number of '-'."
            ));
            continue;
        }
        let version = unit.version.to_string();
        match assets::found(given.artifacts, declared, &version, given.head, None)? {
            Err(found) => problems.extend(
                found
                    .into_iter()
                    .map(|problem| format!("{label}: {problem}.")),
            ),
            Ok(archives) => {
                for archive in archives {
                    if archive.name != FILE {
                        problems.push(format!(
                            "{label}: the artifact of its build holds {}, and the build docker \
                             hands on {FILE}.",
                            archive.name
                        ));
                        continue;
                    }
                    match oci::read(&archive.file) {
                        Ok(layout) => read.push((*unit, label.clone(), name.clone(), layout)),
                        Err(problem) => problems.push(format!(
                            "{label}: the layout in {FILE} is not the one the build docker \
                             writes: {problem}."
                        )),
                    }
                }
            }
        }
    }
    if read.is_empty() && problems.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let mut images = Vec::new();
    if problems.is_empty() {
        for (unit, label, name, layout) in read {
            let found = Found {
                unit,
                label,
                name,
                layout,
            };
            images.push(held_against(found, given, &mut problems, report)?);
        }
    }
    if !problems.is_empty() {
        for problem in problems {
            report.error(&problem);
        }
        return Ok(None);
    }
    for image in &images {
        report.line(&format!(
            "{}: the image {} goes to {host}/{} as {}.",
            image.label,
            image.layout.digest,
            image.name,
            image.tags.join(", ")
        ));
    }
    Ok(Some(images))
}

/// An image read from its layout, not yet held against the registry.
struct Found<'p> {
    unit: &'p Planned,
    label: String,
    name: String,
    layout: Layout,
}

/// The image, held against what the registry holds under its two fixed
/// tags: a tag on this image is kept, and one on another image is a problem,
/// added to `problems`.
///
/// # Errors
///
/// Returns a sentence that names the unit when a call fails.
fn held_against(
    found: Found<'_>,
    given: &Given<'_>,
    problems: &mut Vec<String>,
    report: &mut Report<'_, '_>,
) -> Result<Image, String> {
    let Found {
        unit,
        label,
        name,
        layout,
    } = found;
    let host = given.ghcr.host();
    let named = |message: String| format!("{label}: {message}");
    let mut session = Session::open(given.ghcr, &name, report).map_err(named)?;
    let fixed = [unit.version.to_string(), format!("sha-{}", given.head)];
    let mut tags = Vec::new();
    for tag in fixed {
        match session.tagged(&tag, report).map_err(named)? {
            None => tags.push(tag),
            Some(held) if held == layout.digest => report.line(&format!(
                "{label}: {host}/{name}:{tag} stands on {held} already."
            )),
            Some(held) => problems.push(format!(
                "{label}: the registry holds {host}/{name}:{tag} as {held}, and the image of \
                 this run is {}. A tag of an image is written once and never moved, so nothing \
                 is released in this run. When an earlier attempt of this run pushed that image \
                 and failed, its release can still be a draft: a re-run of the failed job \
                 Publish alone takes that attempt's image again, while a re-run of all jobs \
                 builds the image anew under another digest and ends here. Delete that version \
                 of the package if nobody pulled it, and a re-run pushes this image; or raise \
                 minimum-version past it.",
                layout.digest
            )),
        }
    }
    let held = tags.is_empty();
    // A pre-release never moves `latest`.
    if !unit.version.is_pre() {
        tags.push(LATEST.to_owned());
    }
    Ok(Image {
        label,
        name,
        tags,
        held,
        layout,
    })
}

/// Pushes an image: every blob the registry does not hold, then the manifest
/// under every tag to write, each answered with the digest of the manifest.
///
/// # Errors
///
/// Returns a sentence that names the unit when a call fails, the registry
/// refuses it, or answers a push of the manifest with another digest.
pub(super) fn push(ghcr: &Ghcr, image: &Image, report: &mut Report<'_, '_>) -> Result<(), String> {
    let label = &image.label;
    let host = ghcr.host();
    let name = &image.name;
    let layout = &image.layout;
    let named = |message: String| format!("{label}: {message}");
    let mut session = Session::open(ghcr, name, report).map_err(named)?;
    if !image.held {
        let folder = tempfile::Builder::new()
            .prefix("nebensound-image-")
            .tempdir_in(&ghcr.scratch)
            .map_err(|error| named(format!("no folder can be made for its blobs: {error}")))?;
        for (number, blob) in layout.blobs.iter().enumerate() {
            if session.holds(&blob.digest, report).map_err(named)? {
                report.line(&format!(
                    "{label}: {host}/{name} holds the blob {} already.",
                    blob.digest
                ));
                continue;
            }
            let file = folder.path().join(format!("blob-{number}"));
            oci::copy(layout, blob, &file)
                .and_then(|()| session.upload(&blob.digest, &file, report))
                .map_err(named)?;
            let _ = fs::remove_file(&file);
            report.line(&format!(
                "{label}: uploaded the blob {} to {host}/{name}, {} bytes.",
                blob.digest, blob.size
            ));
        }
    }
    let folder = tempfile::Builder::new()
        .prefix("nebensound-manifest-")
        .tempdir_in(&ghcr.scratch)
        .and_then(|folder| {
            let file = folder.path().join("manifest");
            fs::write(&file, &layout.manifest).map(|()| (folder, file))
        })
        .map_err(|error| named(format!("its manifest cannot be written out: {error}")))?;
    for tag in &image.tags {
        // A fixed tag is asked for once more right before it is put: the
        // registry has no put that holds only while a tag is absent, and
        // minutes may have passed since the stage decided.
        if tag != LATEST {
            match session.tagged(tag, report).map_err(named)? {
                None => {}
                Some(held) if held == layout.digest => {
                    report.line(&format!(
                        "{label}: {host}/{name}:{tag} stands on {held} already."
                    ));
                    continue;
                }
                Some(held) => {
                    return Err(named(format!(
                        "the registry holds {host}/{name}:{tag} as {held} since the stage \
                         decided, and the image of this run is {}. Something else pushed it \
                         meanwhile; a tag of an image is written once and never moved, so \
                         nothing more is written",
                        layout.digest
                    )));
                }
            }
        }
        session.tag(tag, layout, &folder.1, report).map_err(named)?;
        report.line(&format!(
            "{label}: tagged {host}/{name}@{} as {tag}.",
            layout.digest
        ));
    }
    let tags = if image.tags.is_empty() {
        "no tag left to write".to_owned()
    } else {
        image.tags.join(", ")
    };
    report.say(&format!(
        "{label}: pushed {host}/{name}@{}, {tags}.",
        layout.digest
    ));
    Ok(())
}

/// How the registry asks for a token: where to fetch it, and for which
/// service.
#[derive(Debug, Clone)]
struct Challenge {
    realm: String,
    service: Option<String>,
}

/// A token of the registry, when it was fetched, how long it lives, and
/// how to fetch the next.
struct Token {
    value: String,
    fetched: Instant,
    life: Duration,
    challenge: Challenge,
}

/// The calls of one image: its name, and the token of the registry for it,
/// fetched again before it runs out.
struct Session<'a> {
    ghcr: &'a Ghcr,
    name: &'a str,
    /// The name of the registry in what the stage says.
    shown: String,
    protocols: &'static str,
    token: Option<Token>,
}

/// One request of a session.
struct Call<'a> {
    method: &'a str,
    url: &'a str,
    path: &'a str,
    body: Body<'a>,
    headers: &'a [String],
    wanted: &'a [&'a str],
    time: u64,
    /// Whether the token of the session goes with it: only to the registry's
    /// host.
    authorized: bool,
}

impl<'a> Session<'a> {
    /// Asks the registry how to authenticate, and fetches a token for pushing
    /// `name` where it asks for one.
    fn open(ghcr: &'a Ghcr, name: &'a str, report: &mut Report<'_, '_>) -> Result<Self, String> {
        let mut session = Self {
            ghcr,
            name,
            shown: format!("The registry {}", ghcr.host()),
            protocols: curl::protocols(&ghcr.registry),
            token: None,
        };
        let url = format!("{}/v2/", ghcr.registry);
        let answer = session.call(
            &Call {
                method: "GET",
                url: &url,
                path: "/v2/",
                body: Body::None,
                headers: &[],
                wanted: &["www-authenticate"],
                time: ghcr.times.call,
                authorized: false,
            },
            report,
        )?;
        match answer.status {
            200 => {}
            401 => {
                let challenge = session.challenged(&answer.headers[0])?;
                session.fetch(challenge, report)?;
            }
            status => return Err(session.refused("GET", "/v2/", status, &answer.answer)),
        }
        Ok(session)
    }

    /// The challenge of the registry, read from its `WWW-Authenticate`: a
    /// bearer token from an address on the registry's own host.
    fn challenged(&self, given: &str) -> Result<Challenge, String> {
        let unread = || {
            format!(
                "{} answered GET /v2/ with 401 and asks for no bearer token: {given:?}",
                self.shown
            )
        };
        let (scheme, rest) = given.split_once(' ').ok_or_else(unread)?;
        if !scheme.eq_ignore_ascii_case("bearer") {
            return Err(unread());
        }
        let parameters = parameters(rest).ok_or_else(unread)?;
        let value = |key: &str| {
            parameters
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, value)| value.clone())
        };
        let realm = value("realm").ok_or_else(unread)?;
        let base = &self.ghcr.registry;
        let own = [format!("{base}/"), format!("{base}?")]
            .iter()
            .any(|start| realm.starts_with(start.as_str()));
        if !own
            || realm
                .chars()
                .any(|character| character.is_control() || character.is_whitespace())
        {
            return Err(format!(
                "{} names {realm:?} to fetch its token from, which is not on {base}, and the \
                 token of the run goes to the registry's host alone",
                self.shown
            ));
        }
        Ok(Challenge {
            realm,
            service: value("service"),
        })
    }

    /// Fetches a token for pushing the image, with the token of the run, and
    /// has it masked in the log.
    fn fetch(&mut self, challenge: Challenge, report: &mut Report<'_, '_>) -> Result<(), String> {
        let mut url = challenge.realm.clone();
        url.push(if url.contains('?') { '&' } else { '?' });
        if let Some(service) = &challenge.service {
            let _ = write!(url, "service={}&", encoded(service));
        }
        let _ = write!(
            url,
            "scope={}",
            encoded(&format!("repository:{}:pull,push", self.name))
        );
        let basic = base64(format!("{}:{}", self.ghcr.user, self.ghcr.token).as_bytes());
        let headers = [format!("Authorization: Basic {basic}")];
        let answer = self.call(
            &Call {
                method: "GET",
                url: &url,
                path: "the address of its token",
                body: Body::None,
                headers: &headers,
                wanted: &[],
                time: self.ghcr.times.call,
                authorized: false,
            },
            report,
        )?;
        // Nothing of the answer goes into the sentence: it can carry a token
        // that is not masked yet.
        if answer.status != 200 {
            return Err(format!(
                "{}. The job Publish pushes with the token of the run, which can write packages \
                 only where the job asks for packages: write",
                self.refused("GET", "the address of its token", answer.status, "")
            ));
        }
        let parsed: Value = serde_json::from_str(&answer.answer).unwrap_or(Value::Null);
        let value = parsed["token"]
            .as_str()
            .or_else(|| parsed["access_token"].as_str())
            .filter(|token| {
                !token.is_empty()
                    && !token
                        .chars()
                        .any(|character| character.is_control() || character.is_whitespace())
            })
            .ok_or_else(|| {
                format!(
                    "{} answered the request for a token without one",
                    self.shown
                )
            })?;
        // Masked before any request carries it.
        report.mask(value);
        let life = parsed["expires_in"].as_u64().unwrap_or(TOKEN_LIFE);
        self.token = Some(Token {
            value: value.to_owned(),
            fetched: Instant::now(),
            life: Duration::from_secs(life),
            challenge,
        });
        Ok(())
    }

    /// The header of the token, fetched again when it is about to run out;
    /// none where the registry asks for none.
    fn authorization(&mut self, report: &mut Report<'_, '_>) -> Result<Vec<String>, String> {
        let due = self
            .token
            .as_ref()
            .filter(|token| token.fetched.elapsed() + MARGIN >= token.life)
            .map(|token| token.challenge.clone());
        if let Some(challenge) = due {
            self.fetch(challenge, report)?;
        }
        Ok(self
            .token
            .iter()
            .map(|token| format!("Authorization: Bearer {}", token.value))
            .collect())
    }

    /// The digest the registry holds `tag` of the image as, if it holds it.
    fn tagged(&mut self, tag: &str, report: &mut Report<'_, '_>) -> Result<Option<String>, String> {
        let path = format!("/v2/{}/manifests/{tag}", self.name);
        let url = format!("{}{path}", self.ghcr.registry);
        let answer = self.call(
            &Call {
                method: "HEAD",
                url: &url,
                path: &path,
                body: Body::None,
                headers: &[ACCEPT.to_owned()],
                wanted: &["docker-content-digest"],
                time: self.ghcr.times.call,
                authorized: true,
            },
            report,
        )?;
        match answer.status {
            404 => Ok(None),
            200 if digest(&answer.headers[0]) => Ok(Some(answer.headers[0].clone())),
            200 => Err(format!(
                "{} answered HEAD {path} without the digest of what the tag stands on",
                self.shown
            )),
            status => Err(self.refused("HEAD", &path, status, "")),
        }
    }

    /// Whether the registry holds the blob of `digest`.
    fn holds(&mut self, blob: &str, report: &mut Report<'_, '_>) -> Result<bool, String> {
        let path = format!("/v2/{}/blobs/{blob}", self.name);
        let url = format!("{}{path}", self.ghcr.registry);
        let answer = self.call(
            &Call {
                method: "HEAD",
                url: &url,
                path: &path,
                body: Body::None,
                headers: &[],
                wanted: &[],
                time: self.ghcr.times.call,
                authorized: true,
            },
            report,
        )?;
        match answer.status {
            200 => Ok(true),
            404 => Ok(false),
            status => Err(self.refused("HEAD", &path, status, "")),
        }
    }

    /// Uploads the blob of `digest`, whose bytes lie in `file`: an upload
    /// started with `POST`, and its bytes put whole to the address the
    /// registry names for it.
    fn upload(
        &mut self,
        blob: &str,
        file: &Path,
        report: &mut Report<'_, '_>,
    ) -> Result<(), String> {
        let path = format!("/v2/{}/blobs/uploads/", self.name);
        let url = format!("{}{path}", self.ghcr.registry);
        let answer = self.call(
            &Call {
                method: "POST",
                url: &url,
                path: &path,
                body: Body::None,
                headers: &["Content-Length: 0".to_owned()],
                wanted: &["location"],
                time: self.ghcr.times.call,
                authorized: true,
            },
            report,
        )?;
        if answer.status != 202 {
            return Err(self.refused("POST", &path, answer.status, &answer.answer));
        }
        let (address, own) = self.location(&answer.headers[0], &path)?;
        let separator = if address.contains('?') { '&' } else { '?' };
        let url = format!("{address}{separator}digest={}", encoded(blob));
        let shown = format!("the upload of {blob}");
        let answer = self.call(
            &Call {
                method: "PUT",
                url: &url,
                path: &shown,
                body: Body::File(file),
                headers: &[],
                wanted: &["docker-content-digest"],
                time: self.ghcr.times.blob,
                authorized: own,
            },
            report,
        )?;
        if !(200..300).contains(&answer.status) {
            return Err(self.refused("PUT", &shown, answer.status, &answer.answer));
        }
        let given = &answer.headers[0];
        if !given.is_empty() && given != blob {
            return Err(format!(
                "{} answered {shown} with the digest {given}, and the blob is {blob}",
                self.shown
            ));
        }
        Ok(())
    }

    /// The address of an upload the registry named in `given`, answering
    /// `path`, and whether it is on the registry's host, where the token goes
    /// with it. A path is taken on the registry's host; an address on
    /// another host has to be `https`, or plain HTTP on a loopback address
    /// where the registry itself answers there, as a double in a test does.
    fn location(&self, given: &str, path: &str) -> Result<(String, bool), String> {
        let refused = |why: &str| {
            format!(
                "{} answered POST {path} with the address of the upload {given:?}, {why}",
                self.shown
            )
        };
        if given.is_empty() {
            return Err(format!(
                "{} answered POST {path} without the address of the upload",
                self.shown
            ));
        }
        if given
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
        {
            return Err(refused("which holds white space or a control character"));
        }
        if given.starts_with('/') && !given.starts_with("//") {
            return Ok((format!("{}{given}", self.ghcr.registry), true));
        }
        let Some((scheme, rest)) = given.split_once("://") else {
            return Err(refused("which is neither a path nor an address"));
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if authority.contains('@') {
            return Err(refused("which names a user"));
        }
        let base = &self.ghcr.registry;
        let own =
            format!("{scheme}://{}", authority.to_ascii_lowercase()) == base.to_ascii_lowercase();
        if own {
            return Ok((given.to_owned(), true));
        }
        let allowed =
            scheme == "https" || (self.protocols == "=http" && curl::protocols(given) == "=http");
        if !allowed {
            return Err(refused(
                "on another host, and an upload goes there over https only",
            ));
        }
        Ok((given.to_owned(), false))
    }

    /// Puts the manifest, whose bytes lie in `file`, under `tag`, and holds
    /// the digest the registry answers to the layout's.
    fn tag(
        &mut self,
        tag: &str,
        layout: &Layout,
        file: &Path,
        report: &mut Report<'_, '_>,
    ) -> Result<(), String> {
        let path = format!("/v2/{}/manifests/{tag}", self.name);
        let url = format!("{}{path}", self.ghcr.registry);
        let answer = self.call(
            &Call {
                method: "PUT",
                url: &url,
                path: &path,
                body: Body::Media(file, &layout.media_type),
                headers: &[],
                wanted: &["docker-content-digest"],
                time: self.ghcr.times.call,
                authorized: true,
            },
            report,
        )?;
        if !(200..300).contains(&answer.status) {
            return Err(self.refused("PUT", &path, answer.status, &answer.answer));
        }
        let given = &answer.headers[0];
        if given != &layout.digest {
            let given = if given.is_empty() { "none" } else { given };
            return Err(format!(
                "{} answered PUT {path} with the digest {given}, and the image is {}: the \
                 registry does not hold the image that was tested under that tag",
                self.shown, layout.digest
            ));
        }
        Ok(())
    }

    /// Makes one request, with the token where it is `authorized`.
    fn call(
        &mut self,
        call: &Call<'_>,
        report: &mut Report<'_, '_>,
    ) -> Result<curl::Exchanged, String> {
        let mut headers = call.headers.to_vec();
        if call.authorized {
            headers.extend(self.authorization(report)?);
        }
        let protocols = if call.url.starts_with("https://") {
            "=https"
        } else {
            self.protocols
        };
        let service = Service {
            name: &self.shown,
            search_path: &self.ghcr.search_path,
            protocols,
            headers: &headers,
            max_time: call.time,
            secret_address: false,
        };
        curl::exchange(
            &service,
            call.method,
            call.url,
            call.path,
            &call.body,
            call.wanted,
            ANSWER_LIMIT,
        )
    }

    /// The sentence for a request the registry refused: its status and the
    /// message of its first error, else the beginning of its answer.
    fn refused(&self, method: &str, path: &str, status: u16, answer: &str) -> String {
        let parsed = serde_json::from_str::<Value>(answer).ok();
        let message = parsed
            .as_ref()
            .and_then(|value| value["errors"][0]["message"].as_str())
            .unwrap_or(answer);
        let message: String = message.trim().chars().take(300).collect();
        let message = if message.is_empty() {
            String::new()
        } else {
            format!(": {message}")
        };
        format!(
            "{} refused {method} {path} with {status}{message}",
            self.shown
        )
    }
}

/// The parameters of a challenge, `key="value"` separated by commas; [`None`]
/// when they do not read so.
fn parameters(text: &str) -> Option<Vec<(String, String)>> {
    let mut found = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let (key, after) = rest.split_once('=')?;
        let after = after.strip_prefix('"')?;
        let (value, after) = after.split_once('"')?;
        found.push((key.trim().to_owned(), value.to_owned()));
        rest = after.trim_start();
        rest = rest.strip_prefix(',').unwrap_or(rest).trim_start();
    }
    Some(found)
}

/// Whether `text` is a SHA-256 digest, `sha256:` and 64 small hexadecimal
/// digits.
fn digest(text: &str) -> bool {
    text.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Bytes in Base64, with padding.
#[must_use]
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let triple = chunk
            .iter()
            .enumerate()
            .fold(0_u32, |triple, (index, byte)| {
                triple | (u32::from(*byte) << (16 - 8 * index))
            });
        for place in 0..4 {
            if place <= chunk.len() {
                let index = (triple >> (18 - 6 * place)) & 0x3f;
                encoded.push(char::from(ALPHABET[index as usize]));
            } else {
                encoded.push('=');
            }
        }
    }
    encoded
}
