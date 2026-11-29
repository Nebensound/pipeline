//! The Cargo cache of an entry keeps what the dependencies built: the call
//! prunes the folders Cargo builds into before the cache step saves them.

#![cfg(feature = "program")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use nebensound_repo::entry::{self, Cache};
use nebensound_repo::workflow::Log;

/// A lockfile with three dependencies from outside, one of them from Git and
/// one whose library goes by another name, and two packages of the
/// workspace, which come from no source.
const LOCKFILE: &str = r#"version = 4

[[package]]
name = "app"
version = "0.1.0"
dependencies = ["proc-macro2", "serde"]

[[package]]
name = "new_debug_unreachable"
version = "1.0.6"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "proc-macro2"
version = "1.0.0"
source = "git+https://example.com/proc-macro2#0123"

[[package]]
name = "serde"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "xtask"
version = "0.1.0"
"#;

fn names(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

/// Writes every file, with the folders it needs.
fn write(root: &Path, files: &[&str]) {
    for file in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
}

/// Every file below `root`, from it, in order.
fn files(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if fs::symlink_metadata(&path).unwrap().is_dir() {
                folders.push(path);
            } else {
                let relative = path.strip_prefix(root).unwrap();
                found.push(relative.to_string_lossy().into_owned());
            }
        }
    }
    found.sort();
    found
}

/// What `prune` says in a run.
fn pruned(cache: &Cache, root: &Path) -> String {
    let mut out = Vec::new();
    let mut log = Log::new(&mut out, true);
    entry::prune(cache, root, &mut log);
    drop(log);
    support::printed(&String::from_utf8(out).unwrap())
}

fn cache(paths: &[&str]) -> Cache {
    Cache {
        key: "key".to_owned(),
        restore: "key-".to_owned(),
        paths: paths.iter().map(|path| (*path).to_owned()).collect(),
    }
}

#[test]
fn a_dependency_is_kept_under_every_name_cargo_gives_its_artifacts() {
    assert_eq!(
        entry::dependencies(LOCKFILE),
        names(&[
            "libnew_debug_unreachable",
            "libproc_macro2",
            "libserde",
            "new_debug_unreachable",
            "proc-macro2",
            "proc_macro2",
            "serde"
        ])
    );
    // A lockfile that does not read names no dependency.
    assert!(entry::dependencies("not = = toml").is_empty());
    assert!(entry::dependencies("").is_empty());
}

#[test]
fn the_folders_cargo_builds_into_are_the_paths_outside_its_home() {
    let cache = cache(&[
        "~/.cargo/registry/index/",
        "~/.cargo/git/db/",
        "target/",
        "xtask/target/",
    ]);
    assert_eq!(
        cache.targets().collect::<Vec<_>>(),
        ["target/", "xtask/target/"]
    );
}

#[test]
fn only_what_the_dependencies_built_stays() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("Cargo.lock"), LOCKFILE).unwrap();
    write(
        root,
        &[
            "target/CACHEDIR.TAG",
            "target/.rustc_info.json",
            "target/debug/.cargo-lock",
            "target/debug/app",
            "target/debug/app.d",
            "target/debug/.fingerprint/serde-1a/lib-serde",
            "target/debug/.fingerprint/serde-1a/dep-lib-serde",
            "target/debug/.fingerprint/serde-1a/invoked.timestamp",
            "target/debug/.fingerprint/proc-macro2-2b/lib-proc-macro2",
            "target/debug/.fingerprint/app-3c/lib-app",
            "target/debug/.fingerprint/new_debug_unreachable-5a/lib-debug_unreachable",
            "target/debug/.fingerprint/new_debug_unreachable-5a/lib-debug_unreachable.json",
            "target/debug/deps/libdebug_unreachable-5a.rlib",
            "target/debug/deps/debug_unreachable-5a.d",
            "target/debug/build/serde-4d/build-script-build",
            "target/debug/build/app-5e/out/generated.rs",
            "target/debug/deps/libserde-1a.rlib",
            "target/debug/deps/libserde-1a.rmeta",
            "target/debug/deps/serde-1a.d",
            "target/debug/deps/libproc_macro2-2b.rlib",
            "target/debug/deps/libapp-3c.rlib",
            "target/debug/deps/app-3c",
            "target/debug/deps/job-6f",
            "target/debug/deps/stray",
            "target/debug/examples/demo-7a",
            "target/debug/incremental/app-8b/s-1/work",
            "target/doc/app/index.html",
            "target/package/app-0.1.0/Cargo.toml",
            "target/llvm-cov-target/CACHEDIR.TAG",
            "target/llvm-cov-target/app.profraw",
            "target/llvm-cov-target/debug/deps/libserde-9c.rlib",
            "target/llvm-cov-target/debug/deps/app-0d",
            "target/llvm-cov-target/debug/build/proc-macro2/1b/out/libproc_macro2-1b.rlib",
            "target/llvm-cov-target/debug/build/serde/2c/fingerprint/lib-serde",
            "target/llvm-cov-target/debug/build/app/3d/out/app-3d",
            "target/llvm-cov-target/debug/app/app",
            "target/release/.rustc_info.json/inside",
            "crates/x/target/debug/deps/libserde-1e.rlib",
            "crates/x/target/debug/deps/x-2f",
        ],
    );
    // A link is taken out as itself, and what it points to stays.
    write(root, &["elsewhere/file"]);
    std::os::unix::fs::symlink(
        root.join("elsewhere"),
        root.join("target/debug/deps/link-3a"),
    )
    .unwrap();

    let text = pruned(
        &cache(&[
            "~/.cargo/registry/index/",
            "target/",
            "crates/x/target/",
            "gone/target/",
        ]),
        root,
    );
    assert_eq!(
        text,
        "::group::The Cargo cache\n\
         target/: took out 20 entries that belong to no dependency of the lockfile, so that the \
         cache keeps what the dependencies built.\n\
         crates/x/target/: took out 1 entries that belong to no dependency of the lockfile, so \
         that the cache keeps what the dependencies built.\n\
         gone/target/: Cargo built nothing here.\n\
         ::endgroup::\n"
    );
    // The lockfile of a unit below the root is the nearest one above its
    // folder.
    assert_eq!(
        files(root),
        [
            "Cargo.lock",
            "crates/x/target/debug/deps/libserde-1e.rlib",
            "elsewhere/file",
            "target/CACHEDIR.TAG",
            "target/debug/.fingerprint/new_debug_unreachable-5a/lib-debug_unreachable",
            "target/debug/.fingerprint/new_debug_unreachable-5a/lib-debug_unreachable.json",
            "target/debug/.fingerprint/proc-macro2-2b/lib-proc-macro2",
            "target/debug/.fingerprint/serde-1a/dep-lib-serde",
            "target/debug/.fingerprint/serde-1a/invoked.timestamp",
            "target/debug/.fingerprint/serde-1a/lib-serde",
            "target/debug/build/serde-4d/build-script-build",
            "target/debug/deps/debug_unreachable-5a.d",
            "target/debug/deps/libdebug_unreachable-5a.rlib",
            "target/debug/deps/libproc_macro2-2b.rlib",
            "target/debug/deps/libserde-1a.rlib",
            "target/debug/deps/libserde-1a.rmeta",
            "target/debug/deps/serde-1a.d",
            "target/llvm-cov-target/CACHEDIR.TAG",
            "target/llvm-cov-target/debug/build/proc-macro2/1b/out/libproc_macro2-1b.rlib",
            "target/llvm-cov-target/debug/build/serde/2c/fingerprint/lib-serde",
            "target/llvm-cov-target/debug/deps/libserde-9c.rlib",
        ]
    );
}

#[test]
fn without_a_lockfile_nothing_is_a_dependency() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repository");
    // A lockfile above the repository is no lockfile of its workspace.
    fs::create_dir_all(&root).unwrap();
    fs::write(dir.path().join("Cargo.lock"), LOCKFILE).unwrap();
    write(
        &root,
        &[
            "target/debug/deps/libserde-1a.rlib",
            "target/debug/deps/app-3c",
        ],
    );
    let text = pruned(&cache(&["target/"]), &root);
    assert!(text.contains("target/: took out 2 entries"), "{text}");
    assert!(files(&root).is_empty(), "{:?}", files(&root));
}

#[test]
fn what_cannot_be_taken_out_stays() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        &["target/debug/deps/app-3c", "target/debug/deps/x-4d"],
    );
    let deps = root.join("target/debug/deps");
    fs::set_permissions(&deps, fs::Permissions::from_mode(0o555)).unwrap();
    let text = pruned(&cache(&["target/"]), root);
    fs::set_permissions(&deps, fs::Permissions::from_mode(0o755)).unwrap();
    // As root everything can be removed; anywhere else the folder that
    // cannot be written keeps what is in it.
    let left = files(root).len();
    assert!(
        text.contains(&format!("target/: took out {} entries", 2 - left)),
        "{text}"
    );
}
