//! The register, the workflow's machinery, the test cases and
//! `nebensound.yml` say the same thing.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::path::Path;

use support::{Scene, write};
use xtask::Error;
use xtask::cases::{Case, Expect, Owner};
use xtask::layout::{self, Directory, Folder};

#[test]
fn this_repository_agrees() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let found = layout::check(&root).unwrap();
    assert_eq!(found.problems, Vec::<String>::new());
    // Every check the tool runs has its cases, and so does every version
    // writer, every build and every publish target the tool carries out.
    let owners: Vec<String> = found.owners.iter().map(Owner::label).collect();
    assert_eq!(
        owners,
        [
            "check asciidoc",
            "check cpp",
            "check css",
            "check dockerfile",
            "check dotenv",
            "check html",
            "check json",
            "check markdown",
            "check node-red",
            "check platformio",
            "check python",
            "check rust",
            "check shell",
            "check toml",
            "check typst",
            "check yaml",
            "version writer asciidoc",
            "version writer cargo",
            "build asciidoctor",
            "build cargo-package",
            "build cargo-release",
            "build docker",
            "build esphome",
            "build node-red",
            "build platformio",
            "build static",
            "build typst",
            "publish target crates.io",
            "publish target ghcr",
            "publish target pages",
            "publish target release-assets",
        ]
    );
}

/// Two checks the tool runs, one on each side, and one it does not run; a
/// version writer, a build and a publish target.
const REGISTER: &str = r#"
[check.demo]
extensions = [".demo"]
kind = "reading"
[check.other]
extensions = [".other"]
kind = "executing"
[check.unwritten]
extensions = [".none"]
[version.cargo]
copy = "x"
[build.cargo-package]
produces = "crate"
[target."crates.io"]
accepts = ["crate"]
"#;

/// A case of each kind.
fn both() -> Vec<Case> {
    vec![case(Expect::Pass), case(Expect::Fail(vec!["x".to_owned()]))]
}

fn case(expect: Expect) -> Case {
    Case {
        name: "a".to_owned(),
        dir: "a".into(),
        expect,
        forbidden: Vec::new(),
        files: None,
    }
}

fn dir(name: &str, action: bool) -> Directory {
    Directory {
        name: name.to_owned(),
        action,
    }
}

/// The folder of the cases of an entry of a category.
fn folder(category: &str, name: &str, cases: Result<Vec<Case>, Error>) -> Folder {
    Folder {
        category: category.to_owned(),
        name: name.to_owned(),
        cases,
    }
}

/// The folders of the two checks the tool runs, the version writer and the
/// build, each with both kinds.
fn folders() -> Vec<Folder> {
    vec![
        folder("check", "demo", Ok(both())),
        folder("check", "other", Ok(both())),
        folder("version", "cargo", Ok(both())),
        folder("build", "cargo-package", Ok(both())),
    ]
}

/// The machinery of the workflow.
fn machinery() -> Vec<Directory> {
    vec![dir("phase0", true), dir("tool", true)]
}

/// A workflow in the shape of `nebensound.yml`, with `more` as further steps
/// of the job of the builds.
fn workflow(more: &str) -> String {
    format!(
        "jobs:\n  declare:\n    steps:\n      - uses: $/.github/actions/tool\n      - uses: actions/checkout@v7\n      - uses: $/.github/actions/phase0\n        id: phase0\n  checks:\n    steps:\n      - name: Run the entry\n        run: nebensound-repo job \"$ENTRY\"\n  builds:\n    steps:\n      - uses: $/.github/actions/tool\n      - name: Run the entry\n        run: nebensound-repo job \"$ENTRY\"\n{}",
        support::indent(more, 6)
    )
}

#[test]
fn agreeing_parts_find_nothing() {
    let found = layout::compare(REGISTER, &workflow(""), &machinery(), &folders(), &[]).unwrap();
    assert_eq!(found.problems, Vec::<String>::new());
    assert_eq!(
        found.owners,
        [
            Owner::Check("demo".to_owned()),
            Owner::Check("other".to_owned()),
            Owner::Version("cargo".to_owned()),
            Owner::Build("cargo-package".to_owned()),
        ]
    );
}

#[test]
fn nothing_but_the_machinery_lies_under_the_actions() {
    let mut directories = machinery();
    for name in [
        "build-cargo-package",
        "check-demo",
        "publish-crates-io",
        "something",
        "version-cargo",
    ] {
        directories.push(dir(name, true));
    }
    let found = layout::compare(
        REGISTER,
        &workflow("- uses: $/.github/actions/version-cargo\n"),
        &directories,
        &folders(),
        &[],
    )
    .unwrap();
    assert_eq!(
        found.problems,
        [
            "`build-cargo-package` is a building block of the build `cargo-package`, and a build has none: it is an entry of the register and code of the tool, which the call of a job carries out",
            "`check-demo` is a building block of the check `demo`, and a check has none: it is an entry of the register and code of the tool, which the call of a job carries out",
            "`publish-crates-io` is a building block of the publish target `crates-io`, and a publish target has none: it is an entry of the register and code of the tool, which the call of a job carries out",
            "`something` is no machinery of the workflow (phase0, tool), and nothing else lies under .github/actions/",
            "`version-cargo` is a building block of the version writer `cargo`, and a version writer has none: it is an entry of the register and code of the tool, which the call of a job carries out",
        ]
    );
}

#[test]
fn the_machinery_is_there_and_called_and_nothing_else_is_called() {
    let found = layout::compare(
        REGISTER,
        "jobs:\n  a:\n    steps:\n      - uses: $/.github/actions/build-gone\n      - run: x\n  b: {}\n",
        &[dir("phase0", false), dir("tool", true)],
        &folders(),
        &[],
    )
    .unwrap();
    assert_eq!(
        found.problems,
        [
            "`phase0` has no action.yml",
            "`phase0` is never called from nebensound.yml",
            "`tool` is never called from nebensound.yml",
            "nebensound.yml calls `build-gone`, which does not exist",
        ]
    );
}

#[test]
fn every_check_the_tool_runs_has_its_cases_and_nothing_else_has_a_folder() {
    let found = layout::compare(
        REGISTER,
        &workflow(""),
        &machinery(),
        &[
            folder("check", "demo", Ok(vec![case(Expect::Pass)])),
            folder("check", "ghost", Ok(both())),
            folder("check", "unwritten", Ok(both())),
        ],
        &[],
    )
    .unwrap();
    assert_eq!(
        found.problems,
        [
            "the check `other` has no test cases: they belong under cases/check/other/pass/ and cases/check/other/fail/",
            "the check demo has no failing test case under cases/check/demo/fail/",
            "cases/check/ghost/ belongs to no check the tool runs: the register has no check of that name that names its side",
            "cases/check/unwritten/ belongs to no check the tool runs: the register has no check of that name that names its side",
        ]
    );
    // Only the cases of a check the tool runs run.
    assert_eq!(found.owners, [Owner::Check("demo".to_owned())]);

    let found = layout::compare(
        REGISTER,
        &workflow(""),
        &machinery(),
        &[
            folder(
                "check",
                "demo",
                Ok(vec![case(Expect::Fail(vec!["x".to_owned()]))]),
            ),
            folder(
                "check",
                "other",
                Err(Error::new("a broken case".to_owned())),
            ),
        ],
        &[],
    )
    .unwrap();
    assert_eq!(
        found.problems,
        [
            "the check demo has no passing test case under cases/check/demo/pass/",
            "a broken case",
        ]
    );
    assert_eq!(found.owners.len(), 2);
}

#[test]
fn a_version_writer_and_a_build_have_their_cases_and_an_entry_of_the_register() {
    let mut all = folders();
    all.extend([
        folder("version", "ghost", Ok(both())),
        folder("build", "ghost", Ok(both())),
        folder("target", "ghost", Ok(both())),
        folder("target", "crates.io", Ok(both())),
        folder("version", "cargo", Ok(vec![case(Expect::Pass)])),
        folder(
            "build",
            "cargo-package",
            Ok(vec![case(Expect::Fail(vec!["x".to_owned()]))]),
        ),
    ]);
    let found = layout::compare(REGISTER, &workflow(""), &machinery(), &all, &[]).unwrap();
    assert_eq!(
        found.problems,
        [
            "cases/version/ghost/ belongs to no version writer: the register has none of that name",
            "cases/build/ghost/ belongs to no build: the register has none of that name",
            "cases/target/ghost/ belongs to no publish target: the register has none of that name",
            "the version writer cargo has no failing test case under cases/version/cargo/fail/",
            "the build cargo-package has no passing test case under cases/build/cargo-package/pass/",
        ]
    );
}

#[test]
fn nothing_but_the_categories_stands_under_the_cases() {
    let found = layout::compare(
        REGISTER,
        &workflow(""),
        &machinery(),
        &folders(),
        &["publish".to_owned(), "a file".to_owned()],
    )
    .unwrap();
    assert_eq!(
        found.problems,
        [
            "cases/publish is no folder of a category whose entries bring test cases: under cases/ stand only check/, version/, build/, target/",
            "cases/a file is no folder of a category whose entries bring test cases: under cases/ stand only check/, version/, build/, target/",
        ]
    );
}

#[test]
fn parts_that_cannot_be_read_are_errors() {
    for (register, workflow, message) in [
        ("not = = toml", "jobs: {}\n", "the register is no TOML"),
        (REGISTER, "jobs: [unclosed", "nebensound.yml is no YAML"),
        (REGISTER, "name: no jobs\n", "nebensound.yml has no jobs"),
        (REGISTER, "", "nebensound.yml has no jobs"),
    ] {
        let error = layout::compare(register, workflow, &[], &[], &[]).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }

    let scene = Scene::new();
    let root = scene.path();
    let missing = |root: &Path| layout::check(root).unwrap_err().to_string();
    assert!(missing(root).contains("register.toml"));
    write(root, &[(layout::REGISTER, REGISTER)]);
    assert!(missing(root).contains("nebensound.yml"));
    write(root, &[(layout::WORKFLOW, &workflow(""))]);
    assert!(missing(root).contains("cannot list"));

    // Without a folder of cases every check the tool runs misses its cases;
    // a folder that cannot be listed is an error.
    write(root, &[(".github/actions/tool/action.yml", "")]);
    let found = layout::check(root).unwrap();
    assert!(
        found
            .problems
            .contains(&"the check `demo` has no test cases: they belong under cases/check/demo/pass/ and cases/check/demo/fail/".to_owned()),
        "{:?}",
        found.problems
    );
    write(root, &[("cases/check", "")]);
    let error = missing(root);
    assert!(
        error.contains("cannot list") && error.contains("check"),
        "{error}"
    );
}

#[test]
fn every_directory_is_listed_with_whether_it_has_its_action() {
    let scene = Scene::new();
    let actions = scene.path().join("actions");
    write(
        &actions,
        &[
            ("tool/action.yml", ""),
            ("phase0/README.md", ""),
            ("a file", ""),
        ],
    );
    let found: Vec<(String, bool)> = layout::directories(&actions)
        .unwrap()
        .into_iter()
        .map(|dir| (dir.name, dir.action))
        .collect();
    assert_eq!(
        found,
        [("phase0".to_owned(), false), ("tool".to_owned(), true)]
    );
}

#[test]
fn every_folder_of_cases_is_listed_with_its_cases() {
    let scene = Scene::new();
    let cases = scene.path().join("cases");
    // No folder, no cases.
    let (found, strays) = layout::folders(&cases).unwrap();
    assert!(found.is_empty() && strays.is_empty());
    write(
        &cases,
        &[
            ("check/b/pass/one/file", ""),
            ("check/b/fail/two/file", ""),
            ("check/b/fail/two/expected-finding", "x\n"),
            ("check/a/README.md", ""),
            ("check/c/pass/stray", ""),
            ("check/a file", ""),
            ("check/.DS_Store", ""),
            ("build/docker/pass/one/file", ""),
            ("target/crates.io/fail/one/file", ""),
            ("target/crates.io/fail/one/expected-finding", "x\n"),
            ("publish/x", ""),
            ("notes.md", ""),
            (".DS_Store", ""),
        ],
    );
    let (found, strays) = layout::folders(&cases).unwrap();
    let names: Vec<(&str, &str, Result<usize, String>)> = found
        .iter()
        .map(|folder| {
            (
                folder.category.as_str(),
                folder.name.as_str(),
                folder
                    .cases
                    .as_ref()
                    .map(Vec::len)
                    .map_err(ToString::to_string),
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            ("check", "a", Ok(0)),
            ("check", "b", Ok(2)),
            (
                "check",
                "c",
                Err(format!(
                    "{} is no case: a case is a directory",
                    cases.join("check/c/pass/stray").display()
                ))
            ),
            ("build", "docker", Ok(1)),
            ("target", "crates.io", Ok(1)),
        ]
    );
    // What a desktop leaves behind is passed over.
    assert_eq!(strays, ["notes.md", "publish"]);
    // A folder of the cases that is a file cannot be listed.
    let error = layout::folders(&cases.join("notes.md")).unwrap_err();
    assert!(error.to_string().contains("cannot list"), "{error}");
}
