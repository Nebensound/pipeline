//! The step of the Rust check that holds the dependencies of the workspace to
//! the policy of the defaults ([`crate::rust_dependencies`]): where they come
//! from, which licences they stand under, and the advisories against them.
//!
//! Before cargo-deny starts, the tool judges what it can see itself: a local
//! package outside the repository, a dependency by path cargo-deny would let
//! pass, is a finding; so is a Cargo configuration in the workspace's
//! folder or a folder above it that replaces a source ([`replaced`]), which
//! cargo-deny cannot see, or that the tool cannot read as a plain file of the
//! repository, a link on the way included; so is every file cargo-deny would read by itself in the
//! workspace's folder or a folder above it, up to the repository root, and
//! every reason the repository's file of exceptions does not read. Any of them
//! ends the step before cargo-deny starts, so that nothing reaches it past the
//! tool. Then cargo-deny checks the sources, the licences, in the layers the
//! policy allows for the repository's audience, and the advisories of the
//! workspace with all features, its excluded members left out by their
//! package IDs ([`excluded`]), with the configuration the tool wrote, and each
//! finding it reports is one of the tool's, on the workspace's `Cargo.lock`.
//!
//! cargo-deny fetches the advisory database itself, in every run, so the
//! result depends on the day: an advisory published since the last run fails
//! a pull request that changed nothing. On a computer the register has no
//! build of cargo-deny for, and that has none of its own, the step says that
//! it did not check the dependencies and passes: the gate checks them on
//! Linux.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use toml::Table;

use super::{Local, command};
use crate::linter_config;
use crate::names::ProgramName;
use crate::path::RelativePath;
use crate::run::Session;
use crate::rust_dependencies::{
    Exceptions, PROGRAM, Reported, configuration, exceptions_file, reported, unless_needed,
};
use crate::setup::find;

/// Holds the dependencies of the workspace in `dir` to the policy, with the
/// members of `locals` that are out left out: whether they hold.
pub(super) fn dependencies(
    session: &mut Session<'_, '_, '_>,
    dir: &Path,
    locals: &[Local],
) -> bool {
    let register = session.context.register;
    let Some((name, program)) = ProgramName::new(PROGRAM)
        .ok()
        .and_then(|name| register.program.get_key_value(&name))
    else {
        session.log.error(
            None,
            None,
            "the register does not know cargo-deny, which the Rust check runs",
        );
        return false;
    };
    let unit = session.unit.to_string();
    let lockfile = if unit == "." {
        "Cargo.lock".to_owned()
    } else {
        format!("{unit}/Cargo.lock")
    };
    let mut found = outside(session, locals, &lockfile);
    found += replaced(session, &unit);
    let beside = read_by_itself(session.context.root, &unit, &program.configuration_not_read);
    let beside: Vec<&RelativePath> = beside.iter().collect();
    for unread in linter_config::locate(&beside, &|_| true, name, program).unread {
        session
            .log
            .error(Some(&unread.file.to_string()), None, &unread.why);
        found += 1;
    }
    let tracked: Vec<&RelativePath> = session.context.packages.tracked.iter().collect();
    let file = exceptions_file(&tracked, register).map(ToString::to_string);
    let exceptions = match &file {
        None => Exceptions::default(),
        Some(file) => exceptions(session, file, &mut found),
    };
    if let Some(file) = &file {
        unmatched(session, &exceptions, (file, &unit), &lockfile);
    }
    if found > 0 {
        session.log.line(&format!(
            "cargo-deny is not started: {found} finding(s) above come first."
        ));
        return false;
    }
    let env = session.context.env;
    let no_build = env
        .platform
        .is_none_or(|platform| !program.download.contains_key(&platform));
    if no_build && find::locate(register, name, env).is_none() {
        session.log.warning(
            None,
            None,
            &format!(
                "cargo-deny {} has no build for {} and is not on the computer, so the \
                 dependencies are not checked here; the gate checks them on Linux",
                program.version, env.computer
            ),
        );
        return true;
    }
    let file = file.unwrap_or_else(|| program.configuration.first().cloned().unwrap_or_default());
    deny(
        session,
        dir,
        &excluded(locals),
        &exceptions,
        (&file, &lockfile),
    )
}

/// The arguments that leave the members of `locals` that are out out of
/// cargo-deny's graph, each by its package ID. cargo-deny takes every package
/// an `--exclude` matches out of the whole graph, not only out of the
/// members: a bare name would match a package of a registry that shares it
/// too, and hide it, with its advisories and its licence. The package ID
/// names the package's source, its folder, and matches it alone.
fn excluded(locals: &[Local]) -> Vec<String> {
    locals
        .iter()
        .filter(|local| local.member && local.reason.is_some())
        .map(|local| format!("--exclude={}", local.id))
        .collect()
}

/// Every local package outside the repository, a dependency by path
/// cargo-deny would let pass, as a finding on the workspace's `lockfile`:
/// how many there are.
fn outside(session: &mut Session<'_, '_, '_>, locals: &[Local], lockfile: &str) -> usize {
    let mut found = 0;
    for local in locals {
        if Path::new(&local.dir).is_absolute() {
            session.log.error(
                Some(lockfile),
                None,
                &format!(
                    "{} at {} is a dependency by path outside the repository, and the policy \
                     allows packages from its registries only: take the package from there, or \
                     move it into the repository",
                    local.name, local.dir
                ),
            );
            found += 1;
        }
    }
    found
}

/// The repository's exceptions, read from `file`; or none, with every reason
/// the file does not read a finding on it, counted in `found`. Phase 0 lists
/// them with the other exceptions ([`crate::rust_dependencies::excepted`]).
fn exceptions(session: &mut Session<'_, '_, '_>, file: &str, found: &mut usize) -> Exceptions {
    let read = session
        .context
        .packages
        .repository
        .read(file)
        .map_err(|error| vec![format!("cannot be read: {error}")])
        .and_then(|text| Exceptions::read(&text));
    match read {
        Ok(exceptions) => exceptions,
        Err(reasons) => {
            for reason in &reasons {
                session.log.error(Some(file), None, reason);
            }
            *found += reasons.len();
            Exceptions::default()
        }
    }
}

/// Every clarification of `exceptions` that names no package of the
/// workspace's `lockfile`, as a warning on `file`, the file of exceptions,
/// that names `unit`: it excepts nothing for this unit, and another unit that
/// runs the Rust check may need it. cargo-deny says so of an advisory ignored
/// and of an exception to a licence, and not of a clarification. A lockfile
/// that cannot be read is left to cargo-deny, which refuses to run without
/// it.
fn unmatched(
    session: &mut Session<'_, '_, '_>,
    exceptions: &Exceptions,
    (file, unit): (&str, &str),
    lockfile: &str,
) {
    let Ok(text) = session.context.packages.repository.read(lockfile) else {
        return;
    };
    for clarification in exceptions.unmatched_clarifications(&text) {
        session.log.warning(
            Some(file),
            None,
            &format!(
                "the clarification of the licence of {} excepts nothing for the unit at `{unit}`: \
                 no package of `{lockfile}` is {}. {}",
                clarification.package,
                clarification.package,
                unless_needed(file)
            ),
        );
    }
}

/// cargo-deny over the workspace in `dir`, with the configuration the tool
/// writes from the policy and `exceptions`, and each finding it reports one of
/// the tool's on the workspace's lockfile, the way out naming the file of
/// exceptions (`file` and `lockfile`): whether it found nothing that fails.
fn deny(
    session: &mut Session<'_, '_, '_>,
    dir: &Path,
    without: &[String],
    exceptions: &Exceptions,
    (file, lockfile): (&str, &str),
) -> bool {
    let Some(tool) = session.tool(PROGRAM, false) else {
        return false;
    };
    let policy = session.context.rust_dependencies;
    let written = configuration(policy, session.context.audience, exceptions);
    let Some(folder) =
        session.folder(|_| vec![("deny.toml".to_owned(), Some(written.into_bytes()))])
    else {
        return false;
    };
    let unit = session.unit.to_string();
    let root = session.context.root;
    let manifest = if unit == "." {
        root.join("Cargo.toml")
    } else {
        root.join(&unit).join("Cargo.toml")
    };
    let mut args: Vec<String> = ["--format", "json", "--color", "never", "--manifest-path"]
        .map(str::to_owned)
        .to_vec();
    args.push(manifest.to_string_lossy().into_owned());
    args.extend(["--workspace", "--locked", "--all-features"].map(str::to_owned));
    args.extend(without.iter().cloned());
    args.push("--config".to_owned());
    args.push(folder.join("deny.toml").to_string_lossy().into_owned());
    args.push("check".to_owned());
    args.extend(policy.levels());
    args.extend(["advisories", "licenses", "sources"].map(str::to_owned));
    session.log.line(&format!("> {PROGRAM} {}", args.join(" ")));
    let mut command = command(session, &tool.executable, dir);
    command.env("PATH", &tool.search_path).args(&args);
    let Some(output) = session.output(command, PROGRAM) else {
        return false;
    };
    session.log.lines(&String::from_utf8_lossy(&output.stdout));
    let mut errors = 0_usize;
    for line in String::from_utf8_lossy(&output.stderr).lines() {
        match reported(
            line,
            file,
            &unit,
            &policy.registries,
            &exceptions.advisories,
        ) {
            Reported::Error(text) => {
                session.log.error(Some(lockfile), None, &text);
                errors += 1;
            }
            Reported::Warning(text) => session.log.warning(Some(lockfile), None, &text),
            Reported::Pointless(text) => session.log.warning(Some(file), None, &text),
            Reported::Text(text) => session.log.line(&text),
        }
    }
    if errors > 0 {
        return false;
    }
    if !output.status.success() {
        session.log.line(&format!(
            "cargo-deny ended with {} and named no finding; what it said stands above.",
            output.status
        ));
        return false;
    }
    session.log.line(
        "Every dependency comes from an allowed registry, stands under an allowed licence and \
         carries no advisory that fails the check.",
    );
    true
}

/// The files of Cargo's configuration Cargo reads for a workspace in every
/// folder from the workspace's up to the root, and further up.
const CARGO_CONFIGURATION: [&str; 2] = [".cargo/config.toml", ".cargo/config"];

/// Every key of a Cargo configuration Cargo reads for the workspace at
/// `unit` that replaces a source, a table `[source]` or the key `paths`, as a
/// finding on its file: how many findings there are. With either Cargo takes
/// packages from elsewhere while `Cargo.lock` still names crates.io, so
/// cargo-deny would see nothing. Every such file the disk holds counts,
/// whether Git tracks it or not: Git tracks a folder `.cargo` that is a link
/// as the link alone, never as the files Cargo reads through it. The file is
/// read as data, as a plain file of the repository; one the tool cannot read
/// so, behind a link or one itself, the folder `.cargo` included, or a file
/// it may not read, is a finding on it, since Cargo would read it all the
/// same. One that is not there Cargo does not read either, and one that is no
/// TOML is left to Cargo, which refuses it itself.
fn replaced(session: &mut Session<'_, '_, '_>, unit: &str) -> usize {
    let root = session.context.root;
    let repository = &session.context.packages.repository;
    let mut found: Vec<(String, String)> = Vec::new();
    for path in folders(unit)
        .iter()
        .flat_map(|folder| CARGO_CONFIGURATION.map(|name| from_root(folder, name)))
    {
        // As Cargo looks for it: through every link, so that a file a link
        // leads to counts and one nothing leads to does not.
        if fs::metadata(root.join(&path)).is_err_and(|error| error.kind() == ErrorKind::NotFound) {
            continue;
        }
        let text = match repository.read(&path) {
            Ok(text) => text,
            Err(error) => {
                found.push((
                    path,
                    format!(
                        "Cargo reads this configuration for the workspace, and the tool cannot \
                         read it as a plain file of the repository to see whether it replaces \
                         where Cargo takes packages from: {error}"
                    ),
                ));
                continue;
            }
        };
        let Ok(table) = text.parse::<Table>() else {
            continue;
        };
        for (key, what) in [
            ("source", "a table `[source]`"),
            ("paths", "the key `paths`"),
        ] {
            if table.contains_key(key) {
                found.push((
                    path.clone(),
                    format!(
                        "{what} replaces where Cargo takes packages from, while `Cargo.lock` \
                         still names crates.io, and the policy takes the dependencies from \
                         crates.io only: remove it"
                    ),
                ));
            }
        }
    }
    for (path, text) in &found {
        session.log.error(Some(path), None, text);
    }
    found.len()
}

/// The folder of the workspace at `unit` and every folder above it, up to
/// the repository root (`.`).
fn folders(unit: &str) -> Vec<String> {
    let mut folders = vec![unit.to_owned()];
    let mut folder = unit;
    while folder != "." {
        folder = folder.rsplit_once('/').map_or(".", |(above, _)| above);
        folders.push(folder.to_owned());
    }
    folders
}

/// The path from the root of `name` in `folder`.
fn from_root(folder: &str, name: &str) -> String {
    if folder == "." {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// The files cargo-deny would read by itself for the workspace at `unit`:
/// those of `names` that lie in its folder or in a folder above it, up to
/// the repository root, each from the root.
fn read_by_itself(root: &Path, unit: &str, names: &[String]) -> Vec<RelativePath> {
    folders(unit)
        .iter()
        .flat_map(|folder| {
            names.iter().filter_map(move |name| {
                let path = from_root(folder, name);
                root.join(&path)
                    .is_file()
                    .then(|| RelativePath::new(&path).ok())
                    .flatten()
            })
        })
        .collect()
}
