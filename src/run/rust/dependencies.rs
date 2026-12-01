//! The step of the Rust check that holds the dependencies of the workspace to
//! the policy of the defaults ([`crate::rust_dependencies`]): where they come
//! from, which licences they stand under, and the advisories against them.
//!
//! Before cargo-deny starts, the tool judges what it can see itself: a local
//! package outside the repository, a dependency by path cargo-deny would let
//! pass, is a finding; so is every file cargo-deny would read by itself in the
//! workspace's folder or a folder above it, up to the repository root, and
//! every reason the repository's file of exceptions does not read. Any of them
//! ends the step before cargo-deny starts, so that nothing reaches it past the
//! tool. Then cargo-deny checks the sources, the licences and the advisories
//! of the workspace with all features, its excluded members left out, with the
//! configuration the tool wrote, and each finding it reports is one of the
//! tool's, on the workspace's `Cargo.lock`.
//!
//! cargo-deny fetches the advisory database itself, in every run, so the
//! result depends on the day: an advisory published since the last run fails
//! a pull request that changed nothing. On a computer the register has no
//! build of cargo-deny for, and that has none of its own, the step says that
//! it did not check the dependencies and passes: the gate checks them on
//! Linux.

use std::path::Path;

use super::{Local, command};
use crate::linter_config;
use crate::names::ProgramName;
use crate::path::RelativePath;
use crate::run::Session;
use crate::rust_dependencies::{Exceptions, Reported, configuration, reported};
use crate::setup::find;

/// The program the step runs.
const PROGRAM: &str = "cargo-deny";

/// Holds the dependencies of the workspace in `dir` to the policy, with the
/// members in `without` (`--exclude=<name>`) left out: whether they hold.
pub(super) fn dependencies(
    session: &mut Session<'_, '_, '_>,
    dir: &Path,
    locals: &[Local],
    without: &[String],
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
    let beside = read_by_itself(session.context.root, &unit, &program.configuration_not_read);
    let beside: Vec<&RelativePath> = beside.iter().collect();
    for unread in linter_config::locate(&beside, &|_| true, name, program).unread {
        session
            .log
            .error(Some(&unread.file.to_string()), None, &unread.why);
        found += 1;
    }
    let tracked: Vec<&RelativePath> = session.context.packages.tracked.iter().collect();
    let file = linter_config::locate(&tracked, &|_| true, name, program)
        .file
        .map(ToString::to_string);
    let exceptions = match &file {
        None => Exceptions::default(),
        Some(file) => exceptions(session, file, &mut found),
    };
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
    deny(session, dir, without, &exceptions, (&file, &lockfile))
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

/// The repository's exceptions, read from `file`, each named in the log; or
/// none, with every reason the file does not read a finding on it, counted in
/// `found`.
fn exceptions(session: &mut Session<'_, '_, '_>, file: &str, found: &mut usize) -> Exceptions {
    let read = session
        .context
        .packages
        .repository
        .read(file)
        .map_err(|error| vec![format!("cannot be read: {error}")])
        .and_then(|text| Exceptions::read(&text));
    match read {
        Ok(exceptions) => {
            for named in exceptions.named() {
                session.log.line(&format!("Excepted in {file}: {named}"));
            }
            exceptions
        }
        Err(reasons) => {
            for reason in &reasons {
                session.log.error(Some(file), None, reason);
            }
            *found += reasons.len();
            Exceptions::default()
        }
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
    let written = configuration(policy, exceptions);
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
        match reported(line, file, &policy.registries) {
            Reported::Error(text) => {
                session.log.error(Some(lockfile), None, &text);
                errors += 1;
            }
            Reported::Warning(text) => session.log.warning(Some(lockfile), None, &text),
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

/// The files cargo-deny would read by itself for the workspace at `unit`:
/// those of `names` that lie in its folder or in a folder above it, up to
/// the repository root, each from the root.
fn read_by_itself(root: &Path, unit: &str, names: &[String]) -> Vec<RelativePath> {
    let mut folders = vec![unit.to_owned()];
    let mut folder = unit;
    while folder != "." {
        folder = folder.rsplit_once('/').map_or(".", |(above, _)| above);
        folders.push(folder.to_owned());
    }
    folders
        .iter()
        .flat_map(|folder| {
            names.iter().filter_map(move |name| {
                let path = if folder == "." {
                    name.clone()
                } else {
                    format!("{folder}/{name}")
                };
                root.join(&path)
                    .is_file()
                    .then(|| RelativePath::new(&path).ok())
                    .flatten()
            })
        })
        .collect()
}
