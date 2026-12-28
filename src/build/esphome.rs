//! The build `esphome` of one unit: every device configuration of the unit,
//! compiled with `ESPHome`, which runs from its official container image, the
//! one the register pins. A unit that is published
//! hands its firmware on in one archive; one that is not shows that its
//! configurations compile, with placeholders for their secrets.
//!
//! The steps run in this order, each in a group of the log, and the first that
//! fails ends the build:
//!
//! 1. **The configurations of the unit**: every YAML file the check `yaml`
//!    covers below the unit's path, as `nebensound-repo files` lists it
//!    ([`Context::covered`]), that holds the key `esphome` at its top
//!    ([`configures`]). One that an `[[exclude]]` entry takes out of the check
//!    is left out, with a line in the log, and so is every other YAML file.
//!    One that takes its content from others and that no other names
//!    ([`derives`]) looks like a device whose `esphome` stands in a package,
//!    and fails the build, which would otherwise pass without that device. A
//!    tracked [`SECRETS`] anywhere in the repository fails the build. The version is the unit's version of the run, as the plan gives
//!    it ([`Context::version`]), and the commit the one the checkout holds,
//!    `HEAD`.
//! 2. **The sources laid out**: a copy of every file Git tracks in the
//!    build's folder, since `ESPHome` writes beside a configuration and a
//!    configuration can name files outside its unit. For a unit that is not
//!    published, each [`PLACEHOLDERS`] is copied to [`SECRETS`] beside it. For
//!    one that is published it is not, so no firmware with a placeholder can
//!    reach a release, and a configuration that needs a secret fails.
//! 3. **`ESPHome` fetched**: its image pulled by its digest.
//! 4. **The configurations compiled**: `esphome compile`, once per
//!    configuration, each one even when another failed, in a container of its
//!    own ([`arguments`]). The version reaches a
//!    configuration as the substitution [`SUBSTITUTION`]. Every error
//!    `ESPHome` or the compiler names is a finding at its place
//!    ([`failure`]). For a unit that is published, the firmware is taken from
//!    what `ESPHome` recorded of the compilation ([`FIRMWARE`]). The folder a
//!    configuration was compiled in goes before the next one, since the
//!    folders of many devices would fill the machine.
//! 5. **The product**: the firmware, each file under a name that carries the
//!    unit, the version and the configuration, at the top of one archive; or
//!    [`REPORT`], which names what was compiled.
//!
//! The artifact is named after the unit's path, its version and the commit:
//! `firmware-<path>@<version>@<sha>`, or `compiled-…` for a unit that is not
//! published, the path percent-encoded as for a crate ([`encoded`]). The
//! step's outputs `artifact` and `path` give the name and the one file, which
//! stays in the build's folder in the temporary directory once the build
//! passed.
//!
//! A configuration is code: its lambdas and the components it names are
//! compiled, and the Python of those components runs while it is read. So the
//! build runs in a job that holds no secret, and the container gets the
//! variables of [`variables`] and none of the job's. It sees the build's
//! folder alone, and what `ESPHome` fetches goes with that. No cache. `ESPHome` writes
//! the time of the compilation into the firmware, so two builds of one commit
//! differ in it.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::Context;
use super::cargo_package::{encoded, sha256};
use super::cargo_release::{Entry, archive};
use super::docker::command;
use super::platformio::PRODUCES;
use super::typst::kept;
use crate::path::RelativePath;
use crate::repository::{NotRead, Unread, left_out, read_plain, read_text};
use crate::workflow::{self, Log};
use crate::workspace;

/// The name the register gives the image of `ESPHome`, the command in it, and
/// the key that tells a configuration.
pub const NAME: &str = "esphome";

/// The substitution that carries the version of the run.
pub const SUBSTITUTION: &str = "firmware_version";

/// The file `ESPHome` reads the values of `!secret` from, beside the file
/// that names one or beside the configuration.
pub const SECRETS: &str = "secrets.yaml";

/// The tracked file that names every secret with a placeholder for its value.
pub const PLACEHOLDERS: &str = "secrets.example.yaml";

/// The product of a unit that is not published.
pub const REPORT: &str = "compiled.json";

/// The files `ESPHome` leaves of a firmware beside the program, each with the
/// ending it is published under: the image for an empty board, the one for an
/// update, and the one for a board whose bootloader takes UF2 files or Intel
/// HEX files; for an nRF52, the image for an update and the package for its
/// serial bootloader. Every one there is is published.
pub const FIRMWARE: &[(&str, &str)] = &[
    ("firmware.factory.bin", "factory.bin"),
    ("firmware.ota.bin", "ota.bin"),
    ("firmware.uf2", "uf2"),
    ("firmware.hex", "hex"),
    ("zephyr/app_update.bin", "ota.bin"),
    ("firmware.zip", "dfu.zip"),
];

/// The images for the board of an nRF52, in the order `ESPHome` offers them:
/// the first there is is published.
pub const ZEPHYR: &[(&str, &str)] = &[
    ("zephyr/zephyr.uf2", "uf2"),
    ("zephyr/merged.hex", "hex"),
    ("zephyr/zephyr.hex", "hex"),
];

/// The one file of a board that gets none of the others.
const PLAIN: (&str, &str) = ("firmware.bin", "bin");

/// The name of the artifact of the unit at `path`: see [`encoded`].
#[must_use]
pub fn artifact(path: &str, version: &str, commit: &str, published: bool) -> String {
    let kind = if published { PRODUCES } else { "compiled" };
    format!("{kind}-{}@{version}@{commit}", encoded(path))
}

/// The variables `ESPHome` gets, with `folder` the build's folder and
/// `created` when the commit was committed, in seconds since 1970: everything
/// it fetches and compiles goes into `folder`, which is its home as well,
/// since the user it runs as has none in the image; a compiler that knows
/// `SOURCE_DATE_EPOCH` dates by the commit rather than the clock; Git asks for
/// no credential; and nothing is coloured or reported.
#[must_use]
pub fn variables(folder: &Path, created: i64) -> Vec<(&'static str, OsString)> {
    let within = |name: &str| folder.join(name).into_os_string();
    vec![
        ("HOME", folder.into()),
        ("ESPHOME_DATA_DIR", within("data")),
        ("XDG_CACHE_HOME", within("cache")),
        ("PLATFORMIO_CORE_DIR", within("platformio")),
        ("PLATFORMIO_SETTING_ENABLE_TELEMETRY", "No".into()),
        ("NO_COLOR", "1".into()),
        ("PYTHONUNBUFFERED", "1".into()),
        ("SOURCE_DATE_EPOCH", created.to_string().into()),
        ("GIT_TERMINAL_PROMPT", "0".into()),
    ]
}

/// Who owns a folder, as `docker run --user` takes it: the user the tool runs
/// as, for a folder it made. Nothing where the system knows no such numbers.
fn owner(folder: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        fs::metadata(folder)
            .ok()
            .map(|folder| format!("{}:{}", folder.uid(), folder.gid()))
    }
    #[cfg(not(unix))]
    {
        let _ = folder;
        None
    }
}

/// The arguments of `docker` that start `esphome` from `image`, in a container
/// that goes when it ends, before the ones of `esphome` itself. The build's
/// folder `work` is all it sees of the computer. It stands at the same path in
/// the container, so that a path `ESPHome` prints or records is one of the
/// computer too, and `ESPHome` runs as the folder's owner, who can delete what
/// it writes. The command stands in for the entry point of the image, which
/// would move the folders of [`variables`] and which else starts a server.
#[must_use]
pub fn arguments(image: &str, work: &Path, created: i64) -> Vec<OsString> {
    let mut mount = OsString::from("type=bind,source=");
    mount.push(work);
    mount.push(",target=");
    mount.push(work);
    let mut args: Vec<OsString> = ["run", "--rm", "--init", "--entrypoint", NAME, "--mount"]
        .map(OsString::from)
        .into();
    args.extend([mount, "--workdir".into(), sources(work).into_os_string()]);
    if let Some(owner) = owner(work) {
        args.extend(["--user".into(), owner.into()]);
    }
    for (name, value) in variables(work, created) {
        let mut set = OsString::from(format!("{name}="));
        set.push(value);
        args.extend(["--env".into(), set]);
    }
    args.push(image.into());
    args
}

/// Whether a YAML file is the configuration of a device: it holds the key
/// `esphome` at its top.
///
/// # Errors
///
/// Returns a sentence when the file is no YAML.
pub fn configures(text: &str) -> Result<bool, String> {
    crate::run::yaml::holds(text, NAME).map_err(|error| format!("is not valid YAML: {error}"))
}

/// Whether a YAML file takes content from others at its top: it holds the key
/// `packages` or a merge key there. A file that does not read holds neither.
#[must_use]
pub fn derives(text: &str) -> bool {
    ["packages", "<<"]
        .iter()
        .any(|key| crate::run::yaml::holds(text, key) == Ok(true))
}

/// A finding read off what a compilation printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    /// The file, from the repository root, where it is one Git tracks.
    pub file: Option<String>,
    /// The line and the column, where they are named.
    pub place: Option<(String, Option<String>)>,
    /// What is wrong.
    pub message: String,
}

/// An error as `ESPHome` writes it with `--error-format line`, and as GCC and
/// Clang do.
static ERROR: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<file>[^:]+)(?::(?P<line>\d+)(?::(?P<column>\d+))?)?: (?:fatal )?error: (?P<message>.+)$",
    )
    .ok()
});

/// The tracked file a compiler or `ESPHome` names: the path itself, or, for a
/// source of a component, which `ESPHome` copies into the folder it compiles
/// in, the one tracked file whose path ends as the copy's does.
fn tracked_file(named: &str, tracked: &[String]) -> Option<String> {
    if tracked.iter().any(|file| file == named) {
        return Some(named.to_owned());
    }
    let (_, inside) = named.split_once("src/esphome/components/")?;
    let mut fitting = tracked
        .iter()
        .filter(|file| Path::new(file).ends_with(inside));
    let found = fitting.next()?;
    fitting.next().is_none().then(|| found.clone())
}

/// The findings of the configuration at `configuration` that did not compile,
/// from what `ESPHome` printed: every error at its place, one that asks for a
/// secret with what to do about it; else that the configuration failed.
#[must_use]
pub fn failure(
    configuration: &str,
    tracked: &[String],
    published: bool,
    printed: &[String],
) -> Vec<Read> {
    let mut found: Vec<Read> = Vec::new();
    let errors = printed
        .iter()
        .filter_map(|line| ERROR.as_ref().and_then(|error| error.captures(line)));
    for parts in errors {
        let part = |name: &str| parts.name(name).map(|part| part.as_str().to_owned());
        let named = part("file").unwrap_or_default();
        let mut message = part("message").unwrap_or_default();
        let file = tracked_file(&named, tracked);
        if file.is_none() {
            message = format!("{named}: {message}");
        }
        if message.contains(SECRETS) || message.contains("Secret '") {
            message.push_str(if published {
                ". The build of a unit that is published gets no secret: it runs code of the \
                 repository, and a release would hand the secret out with the firmware. Take the \
                 publish target away, and the build compiles the configuration with placeholders"
            } else {
                ". The build compiles with placeholders: name the secret in a tracked \
                 secrets.example.yaml, where its secrets.yaml would lie, with a value of the same \
                 form that is not the real one"
            });
        }
        let read = Read {
            place: file
                .as_ref()
                .and(part("line"))
                .map(|line| (line, part("column"))),
            file: file.or_else(|| Some(configuration.to_owned())),
            message,
        };
        if !found.contains(&read) {
            found.push(read);
        }
    }
    if found.is_empty() {
        found.push(Read {
            file: Some(configuration.to_owned()),
            place: None,
            message: "does not compile, and what ESPHome printed names no place: its lines above \
                      say why"
                .to_owned(),
        });
    }
    found
}

/// What `ESPHome` records of a compilation.
#[derive(Debug, Deserialize)]
struct Recorded {
    /// What it compiled for, such as `ESP32`.
    #[serde(rename = "esp_platform")]
    platform: String,
    /// The folder it compiled in.
    #[serde(rename = "build_path")]
    folder: PathBuf,
    /// The program.
    #[serde(rename = "firmware_bin_path")]
    program: PathBuf,
}

/// The record `ESPHome` keeps of the configuration `name`, a file name, in its
/// folder `data`.
fn recorded(data: &Path, name: &str) -> Option<Recorded> {
    fs::read(data.join("storage").join(format!("{name}.json")))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

/// The firmware beside the program, each file with the ending it is published
/// under: every one of [`FIRMWARE`] there is and the first of [`ZEPHYR`], else
/// the plain image.
fn firmware(program: &Path) -> Vec<(Vec<u8>, &'static str)> {
    let read = |(file, ending): (&'static str, &'static str)| {
        fs::read(program.with_file_name(file))
            .ok()
            .map(|bytes| (bytes, ending))
    };
    let mut found: Vec<_> = FIRMWARE.iter().copied().filter_map(read).collect();
    found.extend(ZEPHYR.iter().copied().find_map(read));
    if found.is_empty() {
        found.extend(read(PLAIN));
    }
    found
}

/// What was compiled, for a unit that is not published.
#[derive(Debug, Serialize)]
struct Report<'a> {
    unit: &'a str,
    version: &'a str,
    commit: &'a str,
    /// Every configuration, from the repository root, with the platform it
    /// was compiled for.
    configurations: &'a BTreeMap<String, String>,
}

/// The unit, as the build carries it from step to step.
struct Found<'a> {
    context: &'a Context<'a>,
    /// The reference of the image of `ESPHome`.
    image: String,
    /// The component, or the repository by its name.
    name: String,
    /// The configurations, from the repository root.
    configurations: Vec<String>,
    version: &'a str,
    commit: String,
    created: i64,
    artifact: String,
}

/// What the compilations gave.
#[derive(Default)]
struct Compiled {
    firmware: Vec<Entry>,
    platforms: BTreeMap<String, String>,
}

/// Runs the build; whether it passed.
pub(super) fn run(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> bool {
    steps(context, unit, log).is_some()
}

fn steps(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> Option<()> {
    let made = tempfile::Builder::new()
        .prefix("build-esphome-")
        .tempdir_in(context.temp)
        .and_then(|product| tempfile::tempdir_in(product.path()).map(|work| (product, work)));
    let (product, work) = match made {
        Ok(folders) => folders,
        Err(error) => {
            log.error(&format!(
                "no folder can be made in {} for the firmware: {error}",
                context.temp.display()
            ));
            return None;
        }
    };
    // Docker takes the folder at its path without links.
    let folder = fs::canonicalize(work.path()).unwrap_or(work.path().to_path_buf());
    let found = log.step("Find the configurations of the unit", |log| {
        find(context, unit, log)
    })?;
    log.step("Lay out the sources", |log| lay_out(context, &folder, log))?;
    log.step("Fetch ESPHome", |log| {
        fetch(&found, &folder, log).then_some(())
    })?;
    let compiled = log.step("Compile the configurations", |log| {
        compile(&found, &folder, log)
    })?;
    let path = log.step("Pack the product", |log| {
        pack(&found, &compiled, product.path(), log)
    })?;
    // The folder of the product stays, and holds the one file alone.
    drop(work);
    let _ = product.keep();
    match workflow::output(
        context.variables,
        &[
            ("artifact", &found.artifact),
            ("path", &path.to_string_lossy()),
        ],
    ) {
        Ok(()) => Some(()),
        Err(message) => {
            log.error(&message);
            None
        }
    }
}

/// Whether the YAML file `holder` names `file` in its text, as `!include`
/// does: by the path from the folder `holder` lies in. Behind a substitution,
/// which `ESPHome` alone fills in, the name of the file has to do.
#[must_use]
pub fn names(holder: &str, text: &str, file: &str) -> bool {
    let folder = holder.rsplit_once('/').map_or("", |(folder, _)| folder);
    let folder = RelativePath::new(folder).unwrap_or_else(|_| RelativePath::root());
    let name = file.rsplit('/').next();
    text.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .flat_map(|line| line.split([' ', '\t', '"', '\'', ',', '[', ']']))
        .map(|word| word.trim_start_matches('{').trim_end_matches('}'))
        .filter(|word| !word.is_empty())
        .any(|word| {
            if word.contains('$') {
                word.rsplit('/').next() == name
            } else {
                workspace::resolve(&folder, word).is_some_and(|path| path.to_string() == file)
            }
        })
}

/// The configurations of the unit, with a line for every YAML file that is
/// none; or nothing, with why written.
fn configurations(context: &Context<'_>, log: &mut Log<'_>) -> Option<Vec<String>> {
    let mut usable = true;
    let mut found = Vec::new();
    let mut others = Vec::new();
    let mut texts = Vec::new();
    for file in (context.covered)("yaml") {
        let file = file.to_string();
        let judged = match read_text(context.root, &file, "YAML") {
            Ok(text) => {
                let judged = configures(&text);
                texts.push((file.clone(), text));
                judged
            }
            Err(Unread::LeftOut(reason)) => {
                log.line(&left_out(&file, &reason));
                continue;
            }
            Err(Unread::Failed(message)) => Err(message),
        };
        match judged {
            Ok(true) => found.push(file),
            Ok(false) => others.push(file),
            Err(message) => {
                log.error_on(&file, &message);
                usable = false;
            }
        }
    }
    for file in others {
        let named = texts
            .iter()
            .any(|(other, text)| *other != file && names(other, text, &file));
        let derived = texts
            .iter()
            .any(|(known, text)| *known == file && derives(text));
        if derived && !named {
            log.error_on(
                &file,
                "takes its content from other files and holds no key esphome at its top, by which \
                 the build tells a device: write esphome with the name of the device here and \
                 leave the rest in the package, or take the file out with an [[exclude]] entry \
                 if it is none",
            );
            usable = false;
        } else {
            log.line(&format!(
                "{file} holds no key esphome at its top, so it is not compiled on its own."
            ));
        }
    }
    usable.then_some(found)
}

/// The configurations, and what the build says of the unit.
fn find<'a>(context: &'a Context<'a>, unit: &RelativePath, log: &mut Log<'_>) -> Option<Found<'a>> {
    let shown = unit.to_string();
    let mut usable = true;
    for file in context.tracked.iter().map(ToString::to_string) {
        if Path::new(&file).ends_with(SECRETS) {
            log.error_on(
                &file,
                "is the file ESPHome reads real secrets from, and is never committed: take it out \
                 of Git, name it in .gitignore, and replace every secret it held, since the \
                 history keeps them. Its names stand in secrets.example.yaml, with placeholders",
            );
            usable = false;
        }
    }
    for file in (context.excluded)("yaml") {
        let file = file.to_string();
        if read_text(context.root, &file, "YAML").is_ok_and(|text| configures(&text) == Ok(true)) {
            log.line(&format!(
                "{file} is taken out of the check yaml by an [[exclude]] entry, so it is not \
                 compiled."
            ));
        }
    }
    let configurations = configurations(context, log).filter(|_| usable)?;
    if configurations.is_empty() {
        log.error(&format!(
            "'{shown}' builds esphome but holds no configuration of a device, a YAML file with \
             the key esphome at its top that the check yaml checks."
        ));
        return None;
    }
    let Some(version) = context.version else {
        log.error(&format!(
            "The plan gives '{shown}' no version of this run, so there is no version for its \
             firmware to carry."
        ));
        return None;
    };
    let repository = context.repository;
    let (commit, created) = match repository
        .head()
        .and_then(|commit| repository.committed().map(|created| (commit, created)))
    {
        Ok(known) => known,
        Err(error) => {
            log.error(&format!("The commit of the build is not known: {error}"));
            return None;
        }
    };
    let image = super::docker::pinned(context, NAME, log)?;
    let artifact = artifact(&shown, version, &commit, context.published);
    log.line(&format!(
        "'{shown}' compiles {} at {version}; its artifact is '{artifact}'.",
        configurations.join(", ")
    ));
    log.line(if context.published {
        "The unit is published, so its firmware is handed on, and no configuration gets a secret."
    } else {
        "The unit is not published, so its configurations compile with the placeholders of \
         secrets.example.yaml, and no firmware is handed on."
    });
    Some(Found {
        context,
        image,
        name: context.component.map_or_else(
            || super::docker::repository_name(context),
            ToOwned::to_owned,
        ),
        configurations,
        version,
        commit,
        created,
        artifact,
    })
}

/// The folder of the sources in the folder of the work.
fn sources(work: &Path) -> PathBuf {
    work.join("sources")
}

/// A copy of every tracked file, with the placeholders in the place of the
/// secrets for a unit that is not published.
fn lay_out(context: &Context<'_>, work: &Path, log: &mut Log<'_>) -> Option<()> {
    let folder = sources(work);
    let write = |file: &str, bytes: &[u8]| -> io::Result<()> {
        let path = folder.join(file);
        fs::create_dir_all(path.parent().unwrap_or(&folder))?;
        fs::write(path, bytes)
    };
    let mut copied = 0_usize;
    let mut complete = true;
    for file in context.tracked.iter().map(ToString::to_string) {
        let bytes = match read_plain(context.root, &file) {
            Ok(bytes) => bytes,
            Err(NotRead::Io(error)) => {
                log.error_on(&file, &format!("cannot be read: {error}"));
                complete = false;
                continue;
            }
            Err(reason) => {
                log.line(&left_out(&file, &reason));
                continue;
            }
        };
        let beside = file
            .strip_suffix(PLACEHOLDERS)
            .filter(|folder| !context.published && (folder.is_empty() || folder.ends_with('/')));
        let written = write(&file, &bytes).and_then(|()| match beside {
            Some(folder) => write(&format!("{folder}{SECRETS}"), &bytes),
            None => Ok(()),
        });
        if let Err(error) = written {
            log.error_on(&file, &format!("cannot be copied: {error}"));
            complete = false;
        }
        copied += 1;
    }
    log.line(&format!("{copied} file(s) copied."));
    complete.then_some(())
}

/// The image of `ESPHome`, pulled by its digest: whether it is there.
fn fetch(found: &Found<'_>, work: &Path, log: &mut Log<'_>) -> bool {
    let mut command = command("docker", work, found.context.search_path);
    command.args(["pull", "--quiet", &found.image]);
    let pulled = log.stream(command, "docker");
    if !pulled {
        log.error(&format!(
            "The image of ESPHome, {}, cannot be pulled: the build esphome needs Docker, running, \
             and the registry the image comes from.",
            found.image
        ));
    }
    pulled
}

/// Every configuration compiled, and the firmware of each for a unit that is
/// published; or nothing, with why written.
fn compile(found: &Found<'_>, work: &Path, log: &mut Log<'_>) -> Option<Compiled> {
    let context = found.context;
    let data = work.join("data");
    let tracked: Vec<String> = context.tracked.iter().map(ToString::to_string).collect();
    let mut written: Vec<Read> = Vec::new();
    let mut compiled = Compiled::default();
    let mut passed = true;
    for configuration in &found.configurations {
        let mut command = command("docker", work, context.search_path);
        command
            .args(arguments(&found.image, work, found.created))
            .args(["--error-format", "line"])
            .args(["-s", SUBSTITUTION, found.version])
            .args(["compile", configuration]);
        let mut printed = Vec::new();
        let done = log.follow(command, "docker", &mut |line| printed.push(line.to_owned()));
        if !done {
            passed = false;
            for finding in failure(configuration, &tracked, context.published, &printed) {
                if written.contains(&finding) {
                    continue;
                }
                let place = finding
                    .place
                    .as_ref()
                    .map(|(line, column)| (line.as_str(), column.as_deref()));
                log.annotate(&crate::run::annotation(
                    finding.file.as_deref(),
                    place,
                    &finding.message,
                ));
                written.push(finding);
            }
        }
        let name = configuration.rsplit('/').next().unwrap_or(configuration);
        let record = recorded(&data, name);
        if done {
            passed &= collect(found, configuration, record.as_ref(), &mut compiled, log);
        }
        // A configuration can name the folder it is compiled in, so only one
        // that lies in the build's own goes.
        let made = record.and_then(|record| fs::canonicalize(record.folder).ok());
        if let (Some(made), Ok(data)) = (made, fs::canonicalize(&data))
            && made.starts_with(data)
        {
            let _ = fs::remove_dir_all(made);
        }
    }
    passed.then_some(compiled)
}

/// What one compilation gave, added to `compiled`: whether it gave what the
/// unit hands on.
fn collect(
    found: &Found<'_>,
    configuration: &str,
    record: Option<&Recorded>,
    compiled: &mut Compiled,
    log: &mut Log<'_>,
) -> bool {
    let Some(record) = record else {
        log.error_on(
            configuration,
            "compiled, and ESPHome does not name its program",
        );
        return false;
    };
    compiled
        .platforms
        .insert(configuration.to_owned(), record.platform.clone());
    if !found.context.published {
        return true;
    }
    let files = firmware(&record.program);
    if files.is_empty() {
        log.error_on(
            configuration,
            &format!(
                "leaves no firmware for a board: it compiles for the platform {}. Move it out of \
                 the unit that is published",
                record.platform.to_lowercase()
            ),
        );
        return false;
    }
    let file = configuration.rsplit('/').next().unwrap_or(configuration);
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    let mut complete = true;
    for (bytes, extension) in files {
        let name = format!("{}-{}-{stem}.{extension}", found.name, found.version);
        if !kept(&name) {
            log.error_on(
                configuration,
                &format!(
                    "its firmware would be named {name}, which GitHub would not keep as the name \
                     of a release asset as it is: a name of ASCII letters, digits, '.', '-' and \
                     '_' that does not start with a dot is kept"
                ),
            );
            return false;
        }
        if compiled.firmware.iter().any(|(known, _, _)| *known == name) {
            log.error_on(
                configuration,
                &format!(
                    "its firmware would be named {name}, as that of another configuration of the \
                     unit is: give one of the two files another name"
                ),
            );
            complete = false;
            continue;
        }
        log.line(&format!("{}  {name}", sha256(&bytes)));
        compiled.firmware.push((name, bytes, 0o644));
    }
    complete
}

/// The one file the build hands on, in the folder of the product: its path; or
/// nothing, with why written.
fn pack(
    found: &Found<'_>,
    compiled: &Compiled,
    product: &Path,
    log: &mut Log<'_>,
) -> Option<PathBuf> {
    let (path, bytes) = if found.context.published {
        (product.join("firmware.tar.gz"), archive(&compiled.firmware))
    } else {
        let report = Report {
            unit: &found.name,
            version: found.version,
            commit: &found.commit,
            configurations: &compiled.platforms,
        };
        // A report is text and a map of text, which always write.
        let text = serde_json::to_string_pretty(&report).unwrap_or_default() + "\n";
        log.lines(&text);
        (product.join(REPORT), Ok(text.into_bytes()))
    };
    match bytes.and_then(|bytes| fs::write(&path, &bytes).map(|()| bytes)) {
        Ok(bytes) => {
            log.line(&format!("{}  {}", sha256(&bytes), path.display()));
            Some(path)
        }
        Err(error) => {
            log.error(&format!("'{}' cannot be written: {error}", path.display()));
            None
        }
    }
}
