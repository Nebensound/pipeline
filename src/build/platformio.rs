//! The build `platformio` of one unit: the firmware of every environment the
//! unit's `platformio.ini` builds by default, compiled with the `PlatformIO`
//! Core the register pins, packed into one archive, and named for the action
//! that hands the archive on as an artifact of the run.
//!
//! The steps run in this order, each in a group of the log, and the first that
//! fails ends the build:
//!
//! 1. **The environments of the unit**: `PlatformIO` reads the unit's
//!    `platformio.ini`, with the files it includes, and names every
//!    environment (`platformio project config`). The build takes the ones
//!    `default_envs` names, and all of them when it names none
//!    ([`environments`]). The version is the unit's version of the run, as
//!    the plan gives it ([`Context::version`]), and the commit the one the
//!    checkout holds, `HEAD`.
//! 2. **The firmware compiled**: `platformio run`, once per environment, each
//!    one even when another failed, so that one build reports every finding.
//!    The version reaches the code as the definition [`DEFINITION`], a string
//!    ([`variables`]), so no file of the tree carries it. An error of the
//!    compiler is a finding at its place, and what `PlatformIO` could not
//!    fetch without a credential is one that says so ([`failure`]). What an
//!    environment left moves out of the folder `PlatformIO` builds in before
//!    `PlatformIO` starts again: it empties that folder whenever the source
//!    files of the project changed, and a script of the project can write one.
//! 3. **The firmware found**: `PlatformIO` names the program of each
//!    environment (`platformio project metadata`), and its firmware is the
//!    file beside it that is written to a board ([`FIRMWARE`]). An environment
//!    that leaves none, such as one of the platform `native`, whose program
//!    runs on the computer, fails by name. A board that takes more than that
//!    file while it is empty, such as an ESP32 with its bootloader and its
//!    partition table, gets a second one that holds all of it ([`whole`]).
//! 4. **The archive**: every firmware file under a name that carries the
//!    unit, the version and the environment ([`file_name`]), at the top of
//!    one archive whose bytes depend on the files alone
//!    ([`archive`]). The publish target
//!    `release-assets` takes the files out of it and attaches each one.
//!
//! The artifact is named after the unit's path, its version and the commit:
//! `firmware-<path>@<version>@<sha>`, the path percent-encoded as for a crate
//! ([`encoded`]). The step's outputs `artifact` and `path` give the name and
//! the one file, the archive, which stays in the build's folder in the
//! temporary directory once the build passed.
//!
//! A project is code: `PlatformIO` starts the scripts it names, and the
//! platforms and libraries it fetches bring scripts of their own. So the build
//! runs in a job that holds no secret, and it takes every variable that could
//! carry a setting or a token of `PlatformIO` away ([`steers`]). `PlatformIO`
//! keeps what it fetches and what it compiles in the build's folder, which
//! goes when the build ends. No cache: what is built here is the artifact a
//! release hands on.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use super::Context;
use super::cargo_package::{encoded, sha256};
use super::cargo_release::{Entry, archive};
use super::typst::kept;
use crate::path::RelativePath;
use crate::run::cpp::Paths;
use crate::run::cpp::tests::{Read, build_findings};
use crate::run::python::at;
use crate::workflow::{self, Log};

/// The name the register gives `PlatformIO` Core.
pub const NAME: &str = "platformio";

/// The preprocessor definition that carries the version of the run, a string.
pub const DEFINITION: &str = "FIRMWARE_VERSION";

/// The extensions of a file that is written to a board, in the order they are
/// looked for beside the program of an environment: the first there is the
/// firmware. A platform writes a UF2 file only for a board whose bootloader
/// takes one, and an Intel HEX file alone where it writes no plain image.
pub const FIRMWARE: &[&str] = &["uf2", "bin", "hex"];

/// The extension of the file for an empty board, which holds the firmware and
/// every other image `PlatformIO` writes to the flash beside it.
pub const FACTORY: &str = "factory.bin";

/// The most flash a file for an empty board spans, in bytes: more than any
/// board the platforms name, and little enough to be held in memory.
pub const FLASH: usize = 64 * 1024 * 1024;

/// The kind of artifact the build produces, as the register names it.
pub const PRODUCES: &str = "firmware";

/// The name of the artifact of the unit at `path`: see [`encoded`].
#[must_use]
pub fn artifact(path: &str, version: &str, commit: &str) -> String {
    format!("{PRODUCES}-{}@{version}@{commit}", encoded(path))
}

/// The name of the firmware of an environment: the unit, the version, the
/// environment, and the extension of the file.
#[must_use]
pub fn file_name(unit: &str, version: &str, environment: &str, extension: &str) -> String {
    format!("{unit}-{version}-{environment}.{extension}")
}

/// Whether a variable of this process is kept from `PlatformIO`: its own
/// settings and its token (`PLATFORMIO_*`), the ones that steer the Python it
/// runs on (`PYTHON*`), and what the workflow hands the tool
/// ([`workflow::handed_in`]).
#[must_use]
pub fn steers(name: &OsStr) -> bool {
    let shown = name.to_string_lossy();
    shown.starts_with("PLATFORMIO_") || shown.starts_with("PYTHON") || workflow::handed_in(name)
}

/// The variables the build sets for `PlatformIO`, with `folder` the build's
/// folder, `version` the version of the run and `created` when the commit was
/// committed, in seconds since 1970: everything it fetches and compiles goes
/// into `folder`; the version is a definition of every environment, on top of
/// the flags the project names; a compiler that knows `SOURCE_DATE_EPOCH`
/// dates by the commit rather than the clock; Git asks for no credential; and
/// nothing is reported to its makers.
#[must_use]
pub fn variables(folder: &Path, version: &str, created: i64) -> Vec<(&'static str, OsString)> {
    let within = |name: &str| folder.join(name).into_os_string();
    vec![
        ("PLATFORMIO_CORE_DIR", within("core")),
        ("PLATFORMIO_WORKSPACE_DIR", within("work")),
        ("PLATFORMIO_BUILD_DIR", within("build")),
        ("PLATFORMIO_LIBDEPS_DIR", within("libraries")),
        (
            "PLATFORMIO_BUILD_FLAGS",
            format!("-D{DEFINITION}=\\\"{version}\\\"").into(),
        ),
        ("PLATFORMIO_SETTING_ENABLE_TELEMETRY", "No".into()),
        ("PLATFORMIO_NO_ANSI", "true".into()),
        ("PLATFORMIO_DISABLE_PROGRESSBAR", "true".into()),
        ("PYTHONUNBUFFERED", "1".into()),
        ("SOURCE_DATE_EPOCH", created.to_string().into()),
        ("GIT_TERMINAL_PROMPT", "0".into()),
    ]
}

/// The environments the build compiles, from the project's configuration as
/// `platformio project config --json-output` prints it, a list of sections,
/// each a name and a list of options: the ones `default_envs` names, else
/// every one, in the order of the file.
///
/// # Errors
///
/// Returns a sentence, to stand at `platformio.ini`, when the configuration
/// does not read, names no environment, or has a default environment it does
/// not define.
pub fn environments(config: &[u8]) -> Result<Vec<String>, String> {
    type Section = (String, Vec<(String, Value)>);
    let sections: Vec<Section> = serde_json::from_slice(config)
        .map_err(|error| format!("what PlatformIO reads in it cannot be told: {error}"))?;
    let defined: Vec<&str> = sections
        .iter()
        .filter_map(|(name, _)| name.strip_prefix("env:"))
        .collect();
    if defined.is_empty() {
        return Err(
            "defines no environment, a section [env:<name>], so there is no firmware to \
                    build"
                .to_owned(),
        );
    }
    let defaults: Vec<&str> = sections
        .iter()
        .filter(|(name, _)| name == "platformio")
        .flat_map(|(_, options)| options)
        .filter(|(name, _)| name == "default_envs")
        .filter_map(|(_, value)| value.as_array())
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if let Some(unknown) = defaults.iter().find(|name| !defined.contains(name)) {
        return Err(format!(
            "names {unknown} in default_envs, and defines no environment of that name"
        ));
    }
    let named = if defaults.is_empty() {
        defined
    } else {
        defaults
    };
    let mut taken: Vec<String> = Vec::new();
    for name in named {
        if !taken.iter().any(|known| known == name) {
            taken.push(name.to_owned());
        }
    }
    Ok(taken)
}

/// What `PlatformIO` or Git prints, in small letters, when a package is not
/// there for someone without a credential. The registry answers for a private
/// package as for one that does not exist.
const REFUSED: &[&str] = &[
    "could not find the package with",
    "you are not authorized",
    "could not read username",
    "could not read password",
    "authentication failed",
    "permission denied (publickey",
];

/// The findings of an environment that failed, from what `PlatformIO` printed:
/// every error of the compiler at its place; else the line that says that
/// something could not be fetched, with why a build holds no credential for
/// it; else that the environment failed. The last two stand at no place.
#[must_use]
pub fn failure(paths: &Paths, environment: &str, printed: &str) -> Vec<Read> {
    let found = build_findings(paths, printed);
    if !found.is_empty() {
        return found;
    }
    let refused = printed.lines().map(str::trim).find(|line| {
        let line = line.to_lowercase();
        REFUSED.iter().any(|words| line.contains(words))
    });
    let message = refused.map_or_else(
        || {
            format!(
                "the environment {environment} does not build, and what PlatformIO printed names \
                 no place in the code: its lines above say why"
            )
        },
        |line| {
            format!(
                "the environment {environment} names something PlatformIO cannot fetch without a \
                 credential, or that does not exist ({line}): a build runs code of the \
                 repository, so its job holds no credential, and everything the project names has \
                 to be public"
            )
        },
    );
    vec![Read {
        place: None,
        message,
    }]
}

/// What `PlatformIO` says about an environment it built.
#[derive(Debug, PartialEq, Eq)]
pub struct Described {
    /// The program, beside which the firmware lies.
    pub program: PathBuf,
    /// The images it writes to the flash beside the firmware, each with its
    /// address as the platform words it. Empty for a board that takes the
    /// firmware alone.
    pub images: Vec<(String, PathBuf)>,
    /// The address of the firmware in the flash, as the platform words it;
    /// empty when it names none.
    pub address: String,
}

/// The entry of the environment in what `platformio project metadata` writes,
/// an object with an entry per environment: `prog_path` names the program,
/// `extra.flash_images` the other images and `extra.application_offset` the
/// address of the firmware. Nothing when it names no program.
#[must_use]
pub fn described(metadata: &[u8], environment: &str) -> Option<Described> {
    // A platform gives an address as a text, a board's file as a number too.
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    };
    let metadata: Value = serde_json::from_slice(metadata).unwrap_or_default();
    let entry = &metadata[environment];
    let extra = &entry["extra"];
    Some(Described {
        program: PathBuf::from(entry["prog_path"].as_str()?),
        images: extra["flash_images"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|image| (text(&image["offset"]), PathBuf::from(text(&image["path"]))))
            .collect(),
        address: text(&extra["application_offset"]),
    })
}

/// The address a text names, hexadecimal after `0x` and decimal otherwise.
fn address(text: &str) -> Option<usize> {
    text.strip_prefix("0x").map_or_else(
        || text.parse().ok(),
        |digits| usize::from_str_radix(digits, 16).ok(),
    )
}

/// The content of the flash from its address 0 up to the end of the last
/// image, from every image with its name and its address: what no image covers
/// is `0xff`, as in an erased flash.
///
/// # Errors
///
/// Returns the end of a sentence that starts with the environment, when an
/// address does not read, an image ends beyond [`FLASH`], or two images cover
/// the same place.
pub fn whole(images: &[(String, String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut placed = Vec::new();
    for (name, text, bytes) in images {
        let Some(start) = address(text) else {
            return Err(format!(
                "names no address in the flash for {name} (\"{text}\"), so there is no file for \
                 an empty board: a newer version of its platform may name one"
            ));
        };
        let end = start.saturating_add(bytes.len());
        if end > FLASH {
            return Err(format!(
                "places {name} at {text}, and it ends beyond the {} MiB a file for an empty board \
                 spans at most",
                FLASH / 1024 / 1024
            ));
        }
        placed.push((start, name, bytes));
    }
    placed.sort_by_key(|(start, ..)| *start);
    let mut flash = Vec::new();
    let mut before = "";
    for (start, name, bytes) in placed {
        if start < flash.len() {
            return Err(format!(
                "places {before} and {name} at the same place of the flash"
            ));
        }
        flash.resize(start, 0xff);
        flash.extend_from_slice(bytes);
        before = name;
    }
    Ok(flash)
}

/// The folder what the environment left moves to, in the build's folder.
fn made(paths: &Paths, environment: &str) -> PathBuf {
    paths.temp.join("made").join(environment)
}

/// Where a file `PlatformIO` names is now: what lay in the environment's
/// folder was moved, and anything else, such as a file of a package or of a
/// place the project names itself, is where it was.
fn moved(paths: &Paths, environment: &str, file: PathBuf) -> PathBuf {
    match file.strip_prefix(paths.build().join(environment)) {
        Ok(inside) => made(paths, environment).join(inside),
        Err(_) => file,
    }
}

/// Moves what the environment left out of the folder `PlatformIO` builds in.
fn put_aside(paths: &Paths, environment: &str) -> io::Result<()> {
    fs::create_dir_all(paths.temp.join("made"))
        .and_then(|()| fs::rename(paths.build().join(environment), made(paths, environment)))
}

/// The firmware beside the program: the first of [`FIRMWARE`] that is a file
/// that can be read, with its extension.
fn firmware(program: &Path) -> Option<(Vec<u8>, &'static str)> {
    FIRMWARE.iter().find_map(|extension| {
        fs::read(program.with_extension(extension))
            .ok()
            .map(|bytes| (bytes, *extension))
    })
}

/// How the build starts `PlatformIO`.
struct Core<'a> {
    context: &'a Context<'a>,
    program: PathBuf,
    /// The variables it sets ([`variables`]).
    variables: Vec<(&'static str, OsString)>,
}

impl Core<'_> {
    /// `PlatformIO` with these arguments, on the unit's project.
    fn command(&self, paths: &Paths, args: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command
            .env_clear()
            .envs(std::env::vars_os().filter(|(name, _)| !steers(name)))
            .env("PATH", self.context.search_path)
            .envs(self.variables.iter().map(|(name, value)| (name, value)))
            .current_dir(&paths.dir)
            .stdin(Stdio::null())
            .args(args)
            .arg("--project-dir")
            .arg(&paths.dir);
        command
    }
}

/// The unit, as the build carries it from step to step.
struct Found<'a> {
    paths: Paths,
    /// `platformio.ini`, from the repository root.
    project: String,
    environments: Vec<String>,
    version: &'a str,
    artifact: String,
}

/// Runs the build; whether it passed.
pub(super) fn run(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> bool {
    steps(context, unit, log).is_some()
}

fn steps(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> Option<()> {
    let made = tempfile::Builder::new()
        .prefix("build-platformio-")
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
    // PlatformIO names paths without links, and the build compares them.
    let folder = fs::canonicalize(work.path()).unwrap_or(work.path().to_path_buf());
    let (core, found) = log.step("Find the environments of the unit", |log| {
        find(context, unit, &folder, log)
    })?;
    log.step("Compile the firmware", |log| {
        compile(&core, &found, log).then_some(())
    })?;
    let entries = log.step("Find the firmware", |log| collect(&core, &found, log))?;
    let path = log.step("Pack the archive", |log| {
        pack(product.path(), &found, &entries, log)
    })?;
    // The folder of the product stays, and holds the archive alone.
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

/// `PlatformIO`, the environments the build compiles, and the name of the
/// artifact.
fn find<'a>(
    context: &'a Context<'a>,
    unit: &RelativePath,
    folder: &Path,
    log: &mut Log<'_>,
) -> Option<(Core<'a>, Found<'a>)> {
    let shown = unit.to_string();
    let project = at(&shown, "platformio.ini");
    if !context.root.join(&project).is_file() {
        log.error(&format!(
            "'{shown}' builds platformio but holds no platformio.ini."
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
    let core = Core {
        context,
        program: super::program(context, NAME, "nebensound-repo setup platformio", log)?,
        variables: variables(folder, version, created),
    };
    let paths = Paths {
        root: context.root.to_path_buf(),
        dir: if shown == "." {
            context.root.to_path_buf()
        } else {
            context.root.join(&shown)
        },
        unit: shown.clone(),
        temp: folder.to_path_buf(),
    };
    let command = core.command(&paths, &["project", "config", "--json-output"]);
    let Some(config) = log.capture(command, "platformio project config") else {
        log.error_on(&project, "PlatformIO cannot read it: its lines say why");
        return None;
    };
    let environments = match environments(&config) {
        Ok(environments) => environments,
        Err(message) => {
            log.error_on(&project, &message);
            return None;
        }
    };
    let artifact = artifact(&shown, version, &commit);
    log.line(&format!(
        "'{shown}' builds {} at {version}; its artifact is '{artifact}'.",
        environments.join(", ")
    ));
    Some((
        core,
        Found {
            paths,
            project,
            environments,
            version,
            artifact,
        },
    ))
}

/// Every environment compiled: whether all of them passed. A finding several
/// environments share is written once.
fn compile(core: &Core<'_>, found: &Found<'_>, log: &mut Log<'_>) -> bool {
    let mut written: Vec<Read> = Vec::new();
    let mut passed = true;
    for environment in &found.environments {
        let mut printed = String::new();
        let command = core.command(
            &found.paths,
            &["run", &format!("--environment={environment}")],
        );
        if log.follow(command, NAME, &mut |line| {
            printed.push_str(line);
            printed.push('\n');
        }) {
            if let Err(error) = put_aside(&found.paths, environment) {
                log.error_on(
                    &found.project,
                    &format!("what the environment {environment} left cannot be kept: {error}"),
                );
                passed = false;
            }
            continue;
        }
        passed = false;
        for finding in failure(&found.paths, environment, &printed) {
            if written.contains(&finding) {
                continue;
            }
            match &finding.place {
                Some(place) => log.annotate(&crate::run::annotation(
                    Some(&place.file),
                    Some((&place.line, place.column.as_deref())),
                    &finding.message,
                )),
                None => log.error_on(&found.project, &finding.message),
            }
            written.push(finding);
        }
    }
    passed
}

/// The firmware of every environment, under its name; or nothing, with why
/// written.
fn collect(core: &Core<'_>, found: &Found<'_>, log: &mut Log<'_>) -> Option<Vec<Entry>> {
    let context = core.context;
    let unit = context.component.map_or_else(
        || super::docker::repository_name(context),
        ToOwned::to_owned,
    );
    let mut entries = Vec::new();
    let mut complete = true;
    for environment in &found.environments {
        let files = match files(core, found, environment, log) {
            Ok(files) => files,
            Err(message) => {
                log.error_on(&found.project, &message);
                complete = false;
                continue;
            }
        };
        for (extension, bytes) in files {
            let name = file_name(&unit, found.version, environment, extension);
            if !kept(&name) {
                log.error(&format!(
                    "The firmware would be named {name}, which GitHub would not keep as the name \
                     of a release asset as it is: a name of ASCII letters, digits, '.', '-' and \
                     '_' that does not start with a dot is kept."
                ));
                complete = false;
                continue;
            }
            log.line(&format!("{}  {name}", sha256(&bytes)));
            entries.push((name, bytes, 0o644));
        }
    }
    complete.then_some(entries)
}

/// The files of one environment, each with its extension: its firmware, and
/// for a board that takes more while it is empty the file with all of it; or
/// the finding that says why there is none.
fn files(
    core: &Core<'_>,
    found: &Found<'_>,
    environment: &str,
    log: &mut Log<'_>,
) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    let named = found.paths.temp.join(format!("{environment}.json"));
    let mut command = core.command(
        &found.paths,
        &[
            "project",
            "metadata",
            &format!("--environment={environment}"),
        ],
    );
    command.arg("--json-output-path").arg(&named);
    let described = log
        .stream(command, NAME)
        .then(|| fs::read(&named).ok())
        .flatten()
        .and_then(|metadata| described(&metadata, environment))
        .ok_or_else(|| {
            format!("PlatformIO does not name the program of the environment {environment}")
        })?;
    let program = moved(&found.paths, environment, described.program);
    let (bytes, extension) = firmware(&program).ok_or_else(|| {
        format!(
            "the environment {environment} leaves no firmware, a file ending in .{} beside its \
             program: leave it out of default_envs when it builds for the computer rather than \
             for a board",
            FIRMWARE.join(", .")
        )
    })?;
    let mut files = vec![(extension, bytes)];
    if described.images.is_empty() {
        return Ok(files);
    }
    // The flash takes the plain image, also where a UF2 file is the firmware.
    let mut images = vec![(described.address, program.with_extension("bin"))];
    images.extend(described.images);
    let mut read = Vec::new();
    for (address, path) in images {
        let path = moved(&found.paths, environment, path);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let bytes = fs::read(&path).map_err(|error| {
            format!(
                "the environment {environment} names {name} for the flash of an empty board, and \
                 it cannot be read: {error}"
            )
        })?;
        log.line(&format!("{name} at {address}"));
        read.push((name.into_owned(), address, bytes));
    }
    let flash =
        whole(&read).map_err(|message| format!("the environment {environment} {message}"))?;
    files.push((FACTORY, flash));
    Ok(files)
}

/// The archive of the firmware, in the folder of the product: its path; or
/// nothing, with why written.
fn pack(
    product: &Path,
    found: &Found<'_>,
    entries: &[Entry],
    log: &mut Log<'_>,
) -> Option<PathBuf> {
    let path = product.join("firmware.tar.gz");
    let written = archive(entries).and_then(|bytes| fs::write(&path, &bytes).map(|()| bytes));
    match written {
        Ok(bytes) => {
            let names: Vec<&str> = entries.iter().map(|(name, _, _)| name.as_str()).collect();
            log.line(&format!("{}  {}", sha256(&bytes), path.display()));
            log.line(&format!(
                "The archive holds the firmware of '{}': {}.",
                found.paths.unit,
                names.join(", ")
            ));
            Some(path)
        }
        Err(error) => {
            log.error(&format!("'{}' cannot be written: {error}", path.display()));
            None
        }
    }
}
