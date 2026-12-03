//! A package that goes to crates.io can go there: phase 0 holds it to what an
//! upload needs, on the pull request already.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;

use nebensound_repo::finding::{Finding, Rule, Severity};
use nebensound_repo::path::RelativePath;
use nebensound_repo::publishable::findings;
use support::analysis;

/// A workspace at the root with the members `app`, `lib` and `tool`: `app`
/// and `lib` go to crates.io, `tool` does not.
const DECLARATION: &str = r#"[repo]
audience = "public"
pipeline = "rust-workspace"

[component.app]
path     = "app"
pipeline = "rust-library-public-package"

[component.lib]
path     = "lib"
pipeline = "rust-library-public-package"

[component.tool]
path     = "tool"
pipeline = "rust-library-package"
"#;

const ROOT: &str = r#"[workspace]
members = ["app", "lib", "tool"]

[workspace.package]
description = "Shared."
license     = "MIT"
publish     = false

[workspace.dependencies]
lib  = { path = "lib", version = "1" }
tool = { path = "tool" }
"#;

const LIB: &str = "[package]\nname = \"lib\"\ndescription = \"A lib.\"\nlicense-file = \
                   \"LICENCE\"\n";

fn reader(files: &[(&str, &str)]) -> impl Fn(&RelativePath) -> Result<String, String> {
    let contents: BTreeMap<String, String> = files
        .iter()
        .map(|(path, content)| ((*path).to_owned(), (*content).to_owned()))
        .collect();
    move |path: &RelativePath| {
        contents
            .get(&path.to_string())
            .cloned()
            .ok_or_else(|| "no such file".to_owned())
    }
}

/// The findings for these files, each as `code at path: message`.
fn found(declaration: &str, files: &[(&str, &str)]) -> Vec<String> {
    let mut paths: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
    paths.extend(["app/src/lib.rs", "lib/src/lib.rs", "tool/src/lib.rs"]);
    let analysis = analysis(declaration, &paths);
    findings(&analysis, &reader(files))
        .into_iter()
        .map(|finding: Finding| {
            assert_eq!(finding.severity, Severity::Error);
            format!("{}{}: {}", finding.rule, finding.place(), finding.message)
        })
        .collect()
}

#[test]
fn a_package_with_what_crates_io_needs_passes() {
    let app = "[package]\nname = \"app\"\ndescription = \"An app.\"\nlicense = \"MIT\"\n\
               publish = [\"crates-io\"]\n\n[dependencies]\nlib = { workspace = true }\n\
               plain = \"1\"\n\n[target.'cfg(unix)'.dev-dependencies]\nlib = { path = \
               \"../lib\" }\n";
    assert_eq!(
        found(
            DECLARATION,
            &[
                ("Cargo.toml", ROOT),
                ("app/Cargo.toml", app),
                ("lib/Cargo.toml", LIB)
            ]
        ),
        Vec::<String>::new()
    );
}

#[test]
fn a_missing_description_or_licence_is_an_error() {
    let app = "[package]\nname = \"app\"\ndescription = \"\"\n";
    assert_eq!(
        found(
            DECLARATION,
            &[
                ("Cargo.toml", ROOT),
                ("app/Cargo.toml", app),
                ("lib/Cargo.toml", LIB)
            ]
        ),
        [
            "incomplete-crate-metadata component app at app/Cargo.toml: the package app goes to \
             crates.io, and it has no description; crates.io refuses a crate without one. Write \
             `description` under [package]",
            "incomplete-crate-metadata component app at app/Cargo.toml: the package app goes to \
             crates.io, and it names neither a license nor a license file; crates.io refuses a \
             crate without one. Write `license` or `license-file` under [package]",
        ]
    );
}

#[test]
fn fields_taken_from_the_workspace_count() {
    let app = "[package]\nname = \"app\"\ndescription.workspace = true\nlicense = { workspace \
               = true }\n";
    let lib = "[package]\nname = \"lib\"\ndescription = { workspace = true }\nlicense-file = \
               { workspace = true }\n";
    let root = ROOT.replace("publish     = false\n", "");
    assert_eq!(
        found(
            DECLARATION,
            &[
                ("Cargo.toml", &root),
                ("app/Cargo.toml", app),
                ("lib/Cargo.toml", lib)
            ]
        ),
        [
            "incomplete-crate-metadata component lib at lib/Cargo.toml: the package lib goes to \
          crates.io, and it names neither a license nor a license file; crates.io refuses a \
          crate without one. Write `license` or `license-file` under [package]"
        ]
    );
}

#[test]
fn a_cargo_publish_that_excludes_crates_io_is_an_error() {
    let with = |publish: &str| {
        let app = format!(
            "[package]\nname = \"app\"\ndescription = \"An app.\"\nlicense = \"MIT\"\n{publish}\n"
        );
        found(
            DECLARATION,
            &[
                ("Cargo.toml", ROOT),
                ("app/Cargo.toml", &app),
                ("lib/Cargo.toml", LIB),
            ],
        )
    };
    let refused = |value: &str| {
        vec![format!(
            "unpublishable-crate component app at app/Cargo.toml: the package app goes to \
             crates.io, and its `publish` in Cargo.toml is {value} and excludes crates.io. \
             Remove `publish`, or name `crates-io` in it"
        )]
    };
    assert_eq!(with("publish = false"), refused("false"));
    assert_eq!(with("publish = [\"private\"]"), refused("[\"private\"]"));
    assert_eq!(with("publish = { workspace = true }"), refused("false"));
    assert_eq!(with("publish = true"), Vec::<String>::new());
    assert_eq!(with("publish = \"odd\""), Vec::<String>::new());
}

#[test]
fn a_path_dependency_that_does_not_go_to_crates_io_is_an_error() {
    let app = "[package]\nname = \"app\"\ndescription = \"An app.\"\nlicense = \"MIT\"\n\n\
               [dependencies]\ntool = { workspace = true }\nlocal = { path = \"../local\" }\n\n\
               [build-dependencies]\nlib = { path = \"../lib\" }\n";
    assert_eq!(
        found(
            DECLARATION,
            &[
                ("Cargo.toml", ROOT),
                ("app/Cargo.toml", app),
                ("lib/Cargo.toml", LIB)
            ]
        ),
        [
            "unpublished-path-dependency component app at app/Cargo.toml: the package app goes \
             to crates.io, and it requires tool by path from tool, which does not publish to \
             crates.io itself; crates.io would refuse a crate that requires a package it does \
             not hold. Let the unit at tool publish to crates.io as well, or drop the dependency",
            "unpublished-path-dependency component app at app/Cargo.toml: the package app goes \
             to crates.io, and it requires local by path from local, which does not publish to \
             crates.io itself; crates.io would refuse a crate that requires a package it does \
             not hold. Let the unit at local publish to crates.io as well, or drop the \
             dependency",
        ]
    );
}

#[test]
fn a_manifest_that_is_missing_unreadable_or_without_a_package_is_passed_over() {
    for app in [None, Some("[package"), Some("[workspace]\n")] {
        let mut files = vec![("Cargo.toml", ROOT), ("lib/Cargo.toml", LIB)];
        if let Some(app) = app {
            files.push(("app/Cargo.toml", app));
        }
        assert_eq!(found(DECLARATION, &files), Vec::<String>::new(), "{app:?}");
    }
    // Without a manifest at the root, nothing is taken from a workspace.
    let app = "[package]\nname = \"app\"\ndescription.workspace = true\nlicense = \"MIT\"\n\
               [dependencies]\nlib = { workspace = true }\nweird = \"1\"\n";
    assert_eq!(
        found(
            DECLARATION,
            &[("app/Cargo.toml", app), ("lib/Cargo.toml", LIB)]
        ),
        [
            "incomplete-crate-metadata component app at app/Cargo.toml: the package app goes to \
          crates.io, and it has no description; crates.io refuses a crate without one. Write \
          `description` under [package]"
        ]
    );
}

#[test]
fn a_package_without_a_name_is_named_as_unnamed() {
    let app = "[package]\nlicense = \"MIT\"\n";
    let found = found(
        DECLARATION,
        &[
            ("Cargo.toml", ROOT),
            ("app/Cargo.toml", app),
            ("lib/Cargo.toml", LIB),
        ],
    );
    assert!(
        found[0].contains("the package <unnamed> goes to crates.io"),
        "{found:?}"
    );
    assert_eq!(
        Rule::IncompleteCrateMetadata.code(),
        "incomplete-crate-metadata"
    );
}

#[test]
fn a_dev_dependency_counts_only_where_it_names_a_version() {
    let root = ROOT.replace(
        "tool = { path = \"tool\" }",
        "tool = { path = \"tool\" }\nhelper = { path = \"helper\" }\nversioned = { path = \
         \"versioned\", version = \"1\" }",
    );
    let app = "[package]\nname = \"app\"\ndescription = \"An app.\"\nlicense = \"MIT\"\n\n\
               [dev-dependencies]\nlocal = { path = \"../local\" }\nhelper = { workspace = \
               true }\nversioned = { workspace = true }\npinned = { path = \"../pinned\", \
               version = \"2\" }\ntool = { path = \"../tool\" }\nlib = { path = \"../lib\" }\n";
    let found = found(
        DECLARATION,
        &[
            ("Cargo.toml", &root),
            ("app/Cargo.toml", app),
            ("lib/Cargo.toml", LIB),
        ],
    );
    let named: Vec<&str> = found
        .iter()
        .map(|finding| {
            finding
                .split("requires ")
                .nth(1)
                .unwrap()
                .split(' ')
                .next()
                .unwrap()
        })
        .collect();
    // `local` points at no unit and `helper` at none either, so Cargo leaves
    // them out; `tool` is a unit the version writer gives a version, which
    // does not publish to crates.io; `lib` publishes there itself, as in the
    // layout of a proc-macro crate.
    assert_eq!(named, ["versioned", "pinned", "tool"], "{found:?}");
}

#[test]
fn the_layout_of_a_proc_macro_crate_passes() {
    // app requires lib, and lib tests itself with app, by path alone; both
    // go to crates.io.
    let app = "[package]\nname = \"app\"\ndescription = \"An app.\"\nlicense = \"MIT\"\n\n\
               [dependencies]\nlib = { path = \"../lib\" }\n";
    let lib = format!("{LIB}\n[dev-dependencies]\napp = {{ path = \"../app\" }}\n");
    assert_eq!(
        found(
            DECLARATION,
            &[
                ("Cargo.toml", ROOT),
                ("app/Cargo.toml", app),
                ("lib/Cargo.toml", &lib)
            ]
        ),
        Vec::<String>::new()
    );
}
