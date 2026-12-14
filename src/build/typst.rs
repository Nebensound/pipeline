//! The build `typst` of one unit: the PDF of the unit's one Typst document,
//! compiled with the Typst compiler the register pins under the limits of the
//! check `typst`, and named for the action that hands that file on as an
//! artifact of the run.
//!
//! The steps run in this order, each in a group of the log, and the first that
//! fails ends the build:
//!
//! 1. **The Typst files of the unit**: every file below the unit's path that
//!    the check `typst` checks, as `nebensound-repo files` lists it
//!    ([`Context::covered`]), so that what is published has been checked. A
//!    Typst file of the unit that an `[[exclude]]` entry takes out of the
//!    check as a whole ([`Context::excluded`]) fails the build at that file:
//!    the document is told by what the other files read, so without one of
//!    them a part could come out as the document. Each file is read as that
//!    check reads it: a symbolic link, or a file behind one, is left out with
//!    a line in the log; a file that cannot be read, or that is not UTF-8,
//!    fails by name. A unit without a Typst file fails. The version is the
//!    unit's version of the run, as the plan gives it
//!    ([`Context::version`]), the commit the one the checkout holds, `HEAD`,
//!    and the date of the document the time that commit was committed
//!    ([`Repository::committed`](crate::repository::Repository::committed)),
//!    never the clock, so the same commit gives the same PDF.
//! 2. **The files compiled**: the Typst compiler compiles every Typst file of
//!    the unit on its own, the way the check compiles it and with its limits
//!    ([`compiling`](crate::run::typst::compiling)): the unit's folder as the
//!    root, the fonts Typst carries and copies of the font files Git tracks in
//!    the unit ([`handed`](crate::run::typst::handed)) and none of the
//!    computer's, an empty folder of packages and an empty cache, behind the
//!    proxy of the tool that refuses every request ([`Offline`]), and without
//!    any variable of the computer that Typst reads ([`isolate`]). The build
//!    adds fixed flags of its own ([`arguments`]): the date of the document,
//!    and the file in which Typst names every file the compilation read. Every
//!    diagnostic, a warning as an error does, and every request the proxy
//!    refused fails the build at its file, as it fails the check
//!    ([`judge`](crate::run::typst::judge)).
//! 3. **The document handed on**: the document is the one Typst file of the
//!    unit that no compilation of another file read ([`document`]); every
//!    other file is a part of it. Its PDF, named after it ([`pdf`]), is moved
//!    into the build's folder, and the folder of the work goes with everything
//!    else Typst wrote, so the build leaves that one file. A name GitHub would
//!    not keep as the name of a release asset ([`kept`]) fails the build at
//!    the document.
//!
//! The artifact is named after the unit's path, its version and the commit:
//! `document-<path>@<version>@<sha>`, the path percent-encoded as for a crate
//! ([`encoded`]). The step's outputs `artifact` and `path` give the name and
//! the one file, the PDF, which stays in the build's folder in the temporary
//! directory once the build passed.
//!
//! Typst starts in the repository root, with the search path of the run.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde::Deserialize;

use super::Context;
use super::cargo_package::{encoded, sha256};
use crate::path::RelativePath;
use crate::repository::read_plain;
use crate::run::asciidoc::without_extension;
use crate::run::typst::{Offline, Reported, compiling, handed, isolate, judge};
use crate::workflow::{self, Log};

/// The name the register gives the Typst compiler.
pub const NAME: &str = "typst";

/// The finding at a Typst file of the unit that an `[[exclude]]` entry takes
/// out of the check as a whole.
const EXCLUDED: &str = "is taken out of the check typst as a whole by an [[exclude]] entry, and \
                        the build needs every Typst file of the unit to tell which one is the \
                        document: remove the entry, or, if the file is not part of the document, \
                        move it out of the unit";

/// Whether the upload of an artifact takes `name` as it is and GitHub keeps it
/// as the name of a release asset: ASCII letters, digits, `.`, `-` and `_`,
/// and no dot at the start. GitHub renames an asset whose name holds anything
/// else, and the upload leaves out a file whose name starts with a dot.
#[must_use]
pub fn kept(name: &str) -> bool {
    !name.starts_with('.')
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_')
        })
}

/// The name of the artifact of the unit at `path`: see [`encoded`].
#[must_use]
pub fn artifact(path: &str, version: &str, commit: &str) -> String {
    format!("document-{}@{version}@{commit}", encoded(path))
}

/// The name of the PDF of the document at this path: the name of its file,
/// with `.pdf` in place of its extension. `handbook/handbook.typ` gives
/// `handbook.pdf`.
#[must_use]
pub fn pdf(document: &str) -> String {
    let name = document.rsplit('/').next().unwrap_or(document);
    format!("{}.pdf", without_extension(name))
}

/// The arguments of the compilation of `file`, the Typst file at the place
/// `index` among those of the unit `unit`, in `folder`, the folder of the
/// work: those of the check ([`compiling`]), with the date of the document
/// fixed to `created`, in seconds since 1970, every file the compilation
/// reads named as JSON in the file `<index>.json` in `folder`, and the PDF
/// written to `<index>.pdf` there.
#[must_use]
pub fn arguments(
    unit: &str,
    folder: &Path,
    file: &str,
    created: i64,
    index: usize,
) -> Vec<OsString> {
    let flags: Vec<OsString> = vec![
        "--creation-timestamp".into(),
        created.to_string().into(),
        "--deps".into(),
        folder.join(listing(index)).into_os_string(),
        "--deps-format".into(),
        "json".into(),
    ];
    compiling(
        unit,
        folder,
        file,
        &flags,
        &folder.join(format!("{index}.pdf")),
    )
}

/// The file in which Typst names what the compilation at the place `index`
/// read.
fn listing(index: usize) -> String {
    format!("{index}.json")
}

/// The document of the unit shown as `unit`, by its place in `files`: the one
/// file that no compilation of another file read. `files` holds every Typst
/// file of the unit, as a path from the repository root, each with every file
/// its compilation read, as Typst names it, a path from the repository root
/// as well. A file a compilation of another reads, by `include`, `import` or
/// `read`, is a part of a document.
///
/// # Errors
///
/// Returns a sentence that names the unit when several files are read by no
/// other, since a unit builds the PDF of one document, or when every file is
/// read by another.
pub fn document(unit: &str, files: &[(&str, Vec<String>)]) -> Result<usize, String> {
    let parts: BTreeSet<&str> = files
        .iter()
        .flat_map(|(file, reads)| {
            reads
                .iter()
                .map(String::as_str)
                .filter(move |read| read != file)
        })
        .collect();
    let documents: Vec<usize> = (0..files.len())
        .filter(|index| !parts.contains(files[*index].0))
        .collect();
    match documents.as_slice() {
        [one] => Ok(*one),
        [] => Err(format!(
            "Every Typst file of '{unit}' is read by another one, so none of them is the \
             document whose PDF the unit builds."
        )),
        several => Err(format!(
            "'{unit}' holds {} Typst documents, files no other file of it reads: {}. A unit \
             builds the PDF of one document: give each document a unit of its own, or have one \
             of them include the others.",
            several.len(),
            several
                .iter()
                .map(|index| files[*index].0)
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// What Typst writes about the files a compilation read; the tool takes the
/// inputs and passes over the rest.
#[derive(Deserialize)]
struct Listing {
    /// Every file the compilation read, as a path from where Typst runs.
    inputs: Vec<String>,
}

/// The folders of one build: the folder of the product, which is kept and in
/// the end holds the PDF alone, and inside it the folder of the work, with
/// what Typst is handed and everything it writes, which is dropped before the
/// product is handed on.
struct Folders {
    product: tempfile::TempDir,
    work: tempfile::TempDir,
}

/// The Typst files of the unit, as the build carries them from step to step.
struct Found {
    /// The files, as paths from the repository root, in path order.
    files: Vec<String>,
    /// The date of the document: when the commit was committed, in seconds
    /// since 1970.
    created: i64,
    artifact: String,
}

/// Every Typst file of the unit compiled: the folders, and for each file, in
/// the order of the files, every file its compilation read.
struct Compiled {
    folders: Folders,
    reads: Vec<Vec<String>>,
}

/// Runs the build; whether it passed.
pub(super) fn run(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> bool {
    steps(context, unit, log).is_some()
}

fn steps(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> Option<()> {
    let found = log.step("Find the Typst files of the unit", |log| {
        files(context, unit, log)
    })?;
    let compiled = log.step("Compile the files", |log| {
        compile(context, unit, &found, log)
    })?;
    let pdf = log.step("Hand on the document", |log| {
        hand_on(unit, &found, compiled, log)
    })?;
    match workflow::output(
        context.variables,
        &[
            ("artifact", &found.artifact),
            ("path", &pdf.to_string_lossy()),
        ],
    ) {
        Ok(()) => Some(()),
        Err(message) => {
            log.error(&message);
            None
        }
    }
}

/// The Typst files of the unit, read as the check reads them, the date of the
/// document and the name of the artifact.
fn files(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> Option<Found> {
    let shown = unit.to_string();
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
    let mut files = Vec::new();
    let mut usable = true;
    for file in (context.excluded)(crate::run::Check::Typst.name()) {
        log.error_on(&file.to_string(), EXCLUDED);
        usable = false;
    }
    for file in (context.covered)(crate::run::Check::Typst.name()) {
        let path = file.to_string();
        match read_plain(context.root, &path) {
            Ok(bytes) => match crate::run::utf8(&bytes, "Typst") {
                Ok(_) => files.push(path),
                Err(finding) => {
                    log.error_on(&path, &finding.message);
                    usable = false;
                }
            },
            Err(refused) if refused.refused() => {
                log.line(&crate::run::left_out(&path, &refused));
            }
            Err(error) => {
                log.error_on(&path, &format!("cannot be read: {error}"));
                usable = false;
            }
        }
    }
    if !usable {
        return None;
    }
    if files.is_empty() {
        log.error(&format!(
            "'{shown}' builds typst but holds no Typst file the check typst checks."
        ));
        return None;
    }
    let Some(version) = context.version else {
        log.error(&format!(
            "The plan gives '{shown}' no version of this run, so there is no version to name its \
             document after."
        ));
        return None;
    };
    let artifact = artifact(&shown, version, &commit);
    log.line(&format!(
        "'{shown}' holds {} Typst file(s) at {version}, committed at {created}; its artifact is \
         '{artifact}'.",
        files.len()
    ));
    Some(Found {
        files,
        created,
        artifact,
    })
}

/// The folders of the build, with what Typst is handed in the folder of the
/// work, the way the check hands it over; or nothing, with why written.
fn folders(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> Option<Folders> {
    let (entries, left) = handed(context.root, unit, context.tracked);
    for line in &left {
        log.line(line);
    }
    let made = tempfile::Builder::new()
        .prefix("build-typst-")
        .tempdir_in(context.temp)
        .and_then(|product| {
            tempfile::tempdir_in(product.path()).map(|work| Folders { product, work })
        })
        .and_then(|folders| {
            entries
                .iter()
                .try_for_each(|(name, bytes)| {
                    let at = folders.work.path().join(name);
                    match bytes {
                        Some(bytes) => fs::write(at, bytes),
                        None => fs::create_dir(at),
                    }
                })
                .map(|()| folders)
        });
    match made {
        Ok(folders) => Some(folders),
        Err(error) => {
            log.error(&format!(
                "no folder can be made in {} for the document: {error}",
                context.temp.display()
            ));
            None
        }
    }
}

/// Every Typst file of the unit compiled on its own, each judged as the check
/// judges it, and what each compilation read; or nothing, with why written.
/// Every file is compiled even when another failed, so that one build reports
/// every finding.
fn compile(
    context: &Context<'_>,
    unit: &RelativePath,
    found: &Found,
    log: &mut Log<'_>,
) -> Option<Compiled> {
    let typst = super::program(context, NAME, "nebensound-repo setup typst", log)?;
    let folders = folders(context, unit, log)?;
    let shown = unit.to_string();
    let work = folders.work.path();
    // A part that several files include is reported once.
    let mut seen = BTreeSet::new();
    let mut passed = true;
    for (index, file) in found.files.iter().enumerate() {
        let ran = Offline::start().and_then(|offline| {
            let mut command = Command::new(&typst);
            command
                .current_dir(context.root)
                .env("PATH", context.search_path)
                .stdin(Stdio::null());
            isolate(&mut command, &offline.proxy());
            command.args(arguments(&shown, work, file, found.created, index));
            command.output().map(|output| (output, offline.finish()))
        });
        passed &= match ran {
            Ok((output, asked)) => judged(log, file, &output, &asked, &mut seen),
            Err(error) => {
                log.error(&format!("Typst cannot be started: {error}"));
                false
            }
        };
    }
    if !passed {
        return None;
    }
    let mut reads = Vec::new();
    for (index, file) in found.files.iter().enumerate() {
        let named = fs::read_to_string(work.join(listing(index)))
            .map_err(|error| error.to_string())
            .and_then(|text| {
                serde_json::from_str::<Listing>(&text).map_err(|error| error.to_string())
            });
        match named {
            Ok(named) => reads.push(named.inputs),
            Err(error) => {
                log.error_on(
                    file,
                    &format!("what Typst read to compile it cannot be told: {error}"),
                );
                return None;
            }
        }
    }
    Some(Compiled { folders, reads })
}

/// The findings of one compilation of `file`, written as annotations: whether
/// it passed ([`judge`]).
fn judged(
    log: &mut Log<'_>,
    file: &str,
    output: &Output,
    asked: &[String],
    seen: &mut BTreeSet<Reported>,
) -> bool {
    log.lines(&String::from_utf8_lossy(&output.stdout));
    log.lines(&String::from_utf8_lossy(&output.stderr));
    let judged = judge(file, output, asked, seen, "build");
    for reported in &judged.findings {
        log.annotate(&crate::run::annotation(
            Some(&reported.file),
            reported.position(),
            &reported.message,
        ));
    }
    judged.passed
}

/// The PDF of the document, moved into the folder of the product under its
/// name, and the folder of the work dropped, so that the folder of the
/// product, which is kept, holds that one file: its path; or nothing, with
/// why written.
fn hand_on(
    unit: &RelativePath,
    found: &Found,
    compiled: Compiled,
    log: &mut Log<'_>,
) -> Option<PathBuf> {
    let shown = unit.to_string();
    let Compiled {
        folders: Folders { product, work },
        reads,
    } = compiled;
    let files: Vec<(&str, Vec<String>)> =
        found.files.iter().map(String::as_str).zip(reads).collect();
    let index = match document(&shown, &files) {
        Ok(index) => index,
        Err(message) => {
            log.error(&message);
            return None;
        }
    };
    let file = files[index].0;
    let name = pdf(file);
    if !kept(&name) {
        log.error_on(
            file,
            &format!(
                "its PDF would be named {name}, which GitHub would not keep as the name of a \
                 release asset as it is: rename the document to a name of ASCII letters, digits, \
                 '.', '-' and '_' that does not start with a dot"
            ),
        );
        return None;
    }
    let to = product.path().join(&name);
    let moved =
        fs::rename(work.path().join(format!("{index}.pdf")), &to).and_then(|()| fs::read(&to));
    drop(work);
    match moved {
        Ok(bytes) => {
            let to = product.keep().join(&name);
            log.line(&format!("{}  {}", sha256(&bytes), to.display()));
            log.line(&format!(
                "'{file}' is the document of '{shown}', and its PDF is {name}."
            ));
            Some(to)
        }
        Err(error) => {
            log.error_on(
                file,
                &format!("its PDF cannot be handed on as {name}: {error}"),
            );
            None
        }
    }
}
