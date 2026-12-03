//! The pruning of the Cargo cache after an entry: what a folder Cargo built
//! into keeps for the next run. It runs only after an executing entry, the
//! Rust check or the xtask, which runs code of the repository anyway, and
//! reads the repository's `Cargo.lock` as Cargo does, through any link.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use super::Cache;
use crate::workflow::Log;

/// What [`prune`] keeps in a folder Cargo builds into: the names under which
/// the dependencies the lockfile takes from a registry or from Git leave
/// their artifacts. A package leaves them under its own name in `build/` and
/// `.fingerprint/`, and under its library's name, with `-` turned into `_`
/// and with and without `lib` in front, in `deps/`. Where a library goes by
/// another name, the fingerprint of its package names it, and [`prune`]
/// keeps it under that name as well.
#[must_use]
pub fn dependencies(lockfile: &str) -> BTreeSet<String> {
    let lock: toml::Table = toml::from_str(lockfile).unwrap_or_default();
    lock.get("package")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|package| package.get("source").is_some())
        .filter_map(|package| package.get("name").and_then(toml::Value::as_str))
        .flat_map(|name| {
            let crate_name = name.replace('-', "_");
            [name.to_owned(), format!("lib{crate_name}"), crate_name]
        })
        .collect()
}

/// Takes out of every folder Cargo builds into among the cache's paths
/// ([`Cache::targets`]) what does not belong to a dependency, below `root`,
/// the root of the repository, and says in the log what it took out. The
/// cache step saves the folders after the entry, so they then hold only what
/// the dependencies built, as the lockfile of the folder's workspace names
/// them: the nearest `Cargo.lock` from the folder up to `root`. Without one,
/// nothing is a dependency, and only what Cargo downloaded stays.
///
/// In a folder Cargo builds into, each folder is either a target folder of
/// its own (it holds `CACHEDIR.TAG` or `.rustc_info.json`, as the folder of
/// the coverage run does), which is pruned the same way, or the folder of a
/// profile: of that only `build/`, `.fingerprint/` and `deps/` stay, and of
/// them only what [`dependencies`] names, as an entry is named or before its
/// last `-`, where Cargo puts the hash, and in `deps/` also the libraries the
/// fingerprints that stay name. In the layout of Cargo's newer build folder,
/// which the coverage run uses, a package's artifacts lie in `build/<package>/`
/// and stay or go with it. Every other file goes:
/// the binaries, the incremental state, the documentation and the packages
/// built for the package test. What cannot be taken out stays: it makes the
/// cache larger, never its use wrong.
pub fn prune(cache: &Cache, root: &Path, log: &mut Log<'_>) {
    log.command("::group::The Cargo cache");
    for target in cache.targets() {
        let dir = root.join(target);
        if !dir.is_dir() {
            log.line(&format!("{target}: Cargo built nothing here."));
            continue;
        }
        let keep = dependencies(&lockfile(&dir, root));
        let taken = prune_target(&dir, &keep);
        log.line(&format!(
            "{target}: took out {taken} entries that belong to no dependency of the lockfile, so \
             that the cache keeps what the dependencies built."
        ));
    }
    log.command("::endgroup::");
}

/// The text of the nearest `Cargo.lock` above the folder `dir`, up to `root`;
/// empty when there is none.
fn lockfile(dir: &Path, root: &Path) -> String {
    dir.ancestors()
        .skip(1)
        .take_while(|folder| folder.starts_with(root))
        .find_map(|folder| fs::read_to_string(folder.join("Cargo.lock")).ok())
        .unwrap_or_default()
}

/// Prunes the target folder `dir`: how many entries it took out.
fn prune_target(dir: &Path, keep: &BTreeSet<String>) -> usize {
    let mut taken = 0;
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            if entry.file_name() != "CACHEDIR.TAG" {
                taken += remove(&path);
            }
        } else if path.join("CACHEDIR.TAG").exists() || path.join(".rustc_info.json").exists() {
            taken += prune_target(&path, keep);
        } else {
            taken += prune_profile(&path, keep);
        }
    }
    taken
}

/// Prunes the folder of a profile, `dir`: how many entries it took out.
///
/// `.fingerprint/` and `build/` keep what `keep` names. `deps/` keeps that
/// and the libraries the kept fingerprints name, so that a dependency whose
/// library goes by another name than its package, such as
/// `new_debug_unreachable` with the library `debug_unreachable`, stays with
/// everything built on it.
fn prune_profile(dir: &Path, keep: &BTreeSet<String>) -> usize {
    let mut taken = 0;
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let kept = entry.file_type().is_ok_and(|kind| kind.is_dir())
            && ["build", ".fingerprint", "deps"]
                .contains(&entry.file_name().to_string_lossy().as_ref());
        if !kept {
            taken += remove(&entry.path());
        }
    }
    taken += prune_named(&dir.join(".fingerprint"), keep);
    taken += prune_named(&dir.join("build"), keep);
    let mut libraries = keep.clone();
    libraries.extend(libraries_in(&dir.join(".fingerprint")));
    taken + prune_named(&dir.join("deps"), &libraries)
}

/// Takes out of the folder `dir` every entry whose name `keep` names neither
/// as it is nor before its last `-`: how many it took out. Cargo names an
/// entry `<name>-<hash>`, and in the layout of its newer build folder a
/// package's folder in `build/` after the package alone, such as
/// `build/proc-macro2/`, with a folder per hash in it.
fn prune_named(dir: &Path, keep: &BTreeSet<String>) -> usize {
    let mut taken = 0;
    for artifact in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = artifact.file_name().to_string_lossy().into_owned();
        let stem = name
            .rsplit_once('-')
            .map_or(name.as_str(), |(stem, _)| stem);
        if !keep.contains(&name) && !keep.contains(stem) {
            taken += remove(&artifact.path());
        }
    }
    taken
}

/// The libraries the fingerprints in `dir` name: for every file `lib-<name>`
/// in a folder of it, `<name>` and `lib<name>`, the names under which Cargo
/// leaves the library's artifacts in `deps/`.
fn libraries_in(dir: &Path) -> BTreeSet<String> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|folder| fs::read_dir(folder.path()).into_iter().flatten().flatten())
        .filter_map(|file| {
            let name = file.file_name().to_string_lossy().into_owned();
            name.strip_prefix("lib-")
                .filter(|library| !library.contains('.'))
                .map(str::to_owned)
        })
        .flat_map(|library| [format!("lib{library}"), library])
        .collect()
}

/// Removes a file, a link or a folder with everything in it: 1 when it went,
/// 0 when it could not be removed.
fn remove(path: &Path) -> usize {
    let removed = if fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    usize::from(removed.is_ok())
}
