//! The build `static` of one unit: the files of the unit that Git tracks, as
//! they are, packed into one tar file as a site and named for the action that
//! hands that file on as an artifact of the run.
//!
//! The unit is the site: its path says which folder is published, and each
//! file lies in the site at its path from that folder ([`place`]). The build
//! starts no program and no code of the repository, and it changes no file of
//! the repository: it only reads them.
//!
//! The steps run in this order, each in a group of the log, and the first that
//! fails ends the build:
//!
//! 1. **The files of the unit**: every file below the unit's path that Git
//!    tracks, less what the repository's own `[[exclude]]` entries take out
//!    ([`Context::files`]). The defaults' patterns for what nobody checks take
//!    nothing out, so a logo or a font is published like any other file. Each
//!    is held to what a file of the repository has to be to be read
//!    ([`plain_file`]): a symbolic link, or a file behind one, fails the build
//!    at the link, since the tar of a site holds no link; so does anything that
//!    is no regular file, such as the folder of a submodule, and a file the
//!    file system cannot tell anything about, such as one that is not there. A
//!    unit without a file fails, and so does one the plan gives no version of
//!    this run. The version is the unit's version of the run, as the plan
//!    gives it ([`Context::version`]), and the commit the one the checkout
//!    holds, `HEAD`.
//! 2. **The site packed**: each file copied to its place in the site, in a
//!    folder of the work inside the build's folder, and the site packed by the
//!    tool into one plain tar file, [`TAR`](asciidoctor::TAR), the way the
//!    build `asciidoctor` packs its pages ([`asciidoctor::pack`]), and its
//!    SHA-256 named. No program starts for it. The folder of the work then
//!    goes, so the build leaves that one file.
//!
//! The artifact is named as the one of every site:
//! `site-<path>@<version>@<sha>` ([`asciidoctor::artifact`]). The step's
//! outputs `artifact` and `path` give the name and the one file,
//! [`TAR`](asciidoctor::TAR), which stays in the build's folder in the
//! temporary directory once the build passed.

use std::fs;
use std::path::PathBuf;

use super::Context;
use super::asciidoctor::{self, Folders, SITE};
use crate::path::RelativePath;
use crate::repository::{NotRead, plain_file};
use crate::workflow::{self, Log};

/// One file of the site.
struct File {
    /// Its path from the repository root.
    path: String,
    /// Its place in the site ([`place`]).
    place: String,
    /// Where it lies, held to be a regular file reached through no link.
    source: PathBuf,
}

/// The files of the unit, as the build carries them from step to step.
struct Found {
    /// The files, in path order.
    files: Vec<File>,
    artifact: String,
}

/// The place in the site of the unit at `unit` of its file `file`: the
/// file's path from the unit's folder, or its name where the unit is that one
/// file.
#[must_use]
pub fn place(unit: &RelativePath, file: &RelativePath) -> String {
    let below = file
        .segments()
        .get(unit.segments().len()..)
        .unwrap_or_default();
    if below.is_empty() {
        file.file_name().unwrap_or_default().to_owned()
    } else {
        below.join("/")
    }
}

/// Runs the build; whether it passed.
pub(super) fn run(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> bool {
    steps(context, unit, log).is_some()
}

fn steps(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> Option<()> {
    let found = log.step("Find the files of the unit", |log| {
        files(context, unit, log)
    })?;
    let tar = log.step("Pack the site", |log| {
        lay_out(context, &found, log).and_then(|folders| asciidoctor::packed(unit, folders, log))
    })?;
    match workflow::output(
        context.variables,
        &[
            ("artifact", &found.artifact),
            ("path", &tar.to_string_lossy()),
        ],
    ) {
        Ok(()) => Some(()),
        Err(message) => {
            log.error(&message);
            None
        }
    }
}

/// The files of the unit, each held to be a regular file reached through no
/// link, and the name of the artifact; or nothing, with why written.
fn files(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> Option<Found> {
    let shown = unit.to_string();
    let commit = match context.repository.head() {
        Ok(commit) => commit,
        Err(error) => {
            log.error(&format!("The commit of the build is not known: {error}"));
            return None;
        }
    };
    let mut files = Vec::new();
    let mut plain = true;
    for file in context.files {
        let path = file.to_string();
        match plain_file(context.root, &path) {
            Ok(source) => files.push(File {
                place: place(unit, file),
                path,
                source,
            }),
            Err(NotRead::Link(link)) => {
                log.error_on(
                    &link,
                    "is a symbolic link, and a site holds no link: GitHub Pages takes a tar of \
                     nothing but files and folders, so keep the file itself here.",
                );
                plain = false;
            }
            Err(NotRead::NotRegular) => {
                log.error_on(
                    &path,
                    "is no regular file, and a site holds nothing but files and folders.",
                );
                plain = false;
            }
            Err(NotRead::Io(error)) => {
                log.error_on(&path, &format!("cannot be read: {error}"));
                plain = false;
            }
        }
    }
    if !plain {
        return None;
    }
    if files.is_empty() {
        log.error(&format!(
            "'{shown}' builds static but holds no file to publish: an [[exclude]] entry takes \
             out every file Git tracks below it."
        ));
        return None;
    }
    let Some(version) = context.version else {
        log.error(&format!(
            "The plan gives '{shown}' no version of this run, so there is no version to name its \
             site after."
        ));
        return None;
    };
    let artifact = asciidoctor::artifact(&shown, version, &commit);
    for file in &files {
        log.line(&format!("{} -> {}", file.path, file.place));
    }
    log.line(&format!(
        "'{shown}' holds {} file(s) at {version}; its artifact is '{artifact}'.",
        files.len()
    ));
    Some(Found { files, artifact })
}

/// Every file copied to its place in the folder of the site, in the folder of
/// the work, with the folders, which are returned; or nothing, with why
/// written.
fn lay_out(context: &Context<'_>, found: &Found, log: &mut Log<'_>) -> Option<Folders> {
    let made = tempfile::Builder::new()
        .prefix("build-static-")
        .tempdir_in(context.temp)
        .and_then(|product| {
            tempfile::tempdir_in(product.path()).map(|work| Folders { product, work })
        });
    let folders = match made {
        Ok(folders) => folders,
        Err(error) => {
            log.error(&format!(
                "no folder can be made in {} for the site: {error}",
                context.temp.display()
            ));
            return None;
        }
    };
    let site = folders.work.path().join(SITE);
    for file in &found.files {
        let to = site.join(&file.place);
        let copied = to
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::copy(&file.source, &to));
        if let Err(error) = copied {
            log.error_on(
                &file.path,
                &format!("cannot be copied into the site: {error}"),
            );
            return None;
        }
    }
    Some(folders)
}
