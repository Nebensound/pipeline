//! `nebensound-repo unwritten build`: a build without a building block fails
//! by name.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use nebensound_repo::output::Output;
use nebensound_repo::unwritten;
use nebensound_repo::workflow::Log;

/// Whether it passes, and what it printed in a run.
fn said(held: impl FnOnce(&mut Log<'_>) -> bool) -> (bool, String) {
    let mut out = Vec::new();
    let mut log = Log::new(&mut out, true);
    let passed = held(&mut log);
    drop(log);
    (passed, support::printed(&String::from_utf8(out).unwrap()))
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn a_list_of_names_reads_as_json_or_not_at_all() {
    assert_eq!(
        unwritten::names(r#"["a", "b"]"#, "the list").unwrap(),
        names(&["a", "b"])
    );
    let refusal = unwritten::names("a, b", "the list").unwrap_err();
    assert!(
        refusal.starts_with("the list is no JSON list of names: "),
        "{refusal}"
    );
}

#[test]
fn a_build_without_a_block_fails_by_name() {
    let (passed, text) = said(|log| unwritten::build(".", "docker", &names(&["docker"]), log));
    assert!(passed);
    assert_eq!(text, "The build 'docker' of '.' has a building block.\n");

    let (passed, text) = said(|log| unwritten::build("a", "new", &names(&["docker"]), log));
    assert!(!passed);
    assert_eq!(
        text,
        "::error::The build 'new' has no building block yet, so 'a' is not built. It is to be \
         written under .github/actions/build-new.\n"
    );
}

#[test]
fn the_step_calls_the_tool_with_what_it_holds() {
    let call = |args: &[&str]| {
        let mut all = vec!["nebensound-repo", "unwritten"];
        all.extend(args);
        support::call_with(&all, &[], Output::Workflow)
    };
    // The step hands the unit in as `--unit=<path>`, so a path that starts
    // with `-` is read as the unit, not as a flag.
    let (text, code) = call(&[
        "build",
        "--unit=-lib",
        "--planned",
        "docker",
        "--written",
        r#"["docker"]"#,
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("of '-lib' has a building block"), "{text}");
    let (text, code) = call(&[
        "build",
        "--unit=-lib",
        "--planned",
        "new",
        "--written",
        r#"["docker"]"#,
    ]);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("The build 'new' has no building block yet, so '-lib' is not built"),
        "{text}"
    );

    // What does not read is a misuse, named.
    let (text, code) = call(&["build", "--unit", ".", "--planned", "a", "--written", "x"]);
    assert_eq!(code, 2, "{text}");
    assert!(
        text.starts_with("::error::the list of written builds is no JSON list of names: "),
        "{text}"
    );

    // The checks, the version writers and the publish targets are found by
    // the reading entry of the checks; the call knows only the build.
    for gone in ["checks", "writers", "targets"] {
        let (text, code) = call(&[gone]);
        assert_eq!(code, 2, "{gone}: {text}");
    }
}
