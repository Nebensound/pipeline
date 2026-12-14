//! clang-format's configuration, read by the tool from `.clang-format` at the
//! root: which keys are carried over, which values are refused, and which
//! files are named as not read. How the C and C++ check hands it over is
//! tested in `run_cpp.rs`; that the real clang-format formats with it, the
//! cases of the check show.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;

use nebensound_repo::Register;
use nebensound_repo::linter_config::Problem;
use nebensound_repo::linter_config::clang_format::{Handed, KEYS, NAME, read_in, style};
use nebensound_repo::path::RelativePath;

fn paths(files: &[&str]) -> Vec<RelativePath> {
    files
        .iter()
        .map(|file| RelativePath::new(file).unwrap())
        .collect()
}

/// A reader of these files, from memory.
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

/// The configuration in a repository holding these files, every one of them
/// kept, and `tracked` beside them, which cannot be read.
fn handed(register: &Register, files: &[(&str, &str)], tracked: &[&str]) -> (Handed, Vec<Problem>) {
    let mut names: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
    names.extend(tracked);
    let all = paths(&names);
    let refs: Vec<&RelativePath> = all.iter().collect();
    read_in(register, &refs, &|_| true, &reader(files))
}

fn messages(problems: &[Problem]) -> Vec<(String, String)> {
    problems
        .iter()
        .map(|problem| (problem.file.to_string(), problem.message.clone()))
        .collect()
}

#[test]
fn every_key_clang_format_names_is_carried_over_and_others_are_refused() {
    assert!(KEYS.contains(&"BasedOnStyle"));
    assert!(KEYS.contains(&"Language"));
    assert!(KEYS.contains(&"IndentWidth"));
    assert!(!KEYS.contains(&"AlwaysBreakTemplateDeclarations"));
    assert_eq!(NAME, "clang-format");
    let (written, refused) = style(
        "BasedOnStyle: Google\nIndentWidth: 4\nIndentWidthh: 2\n1: x\nDisableFormat: false\nOneLineFormatOffRegex: ''\n",
        "23.1.5",
    )
    .unwrap();
    assert_eq!(
        written.as_deref(),
        Some(
            "---\nBasedOnStyle: Google\nIndentWidth: 4\nDisableFormat: false\nOneLineFormatOffRegex: \"\"\n"
        )
    );
    assert_eq!(
        refused,
        [
            "`IndentWidthh` is not an option clang-format 23.1.5 names, so it is not handed to \
             clang-format",
            "`1` is not an option clang-format 23.1.5 names, so it is not handed to clang-format",
        ]
    );
}

#[test]
fn a_value_that_leaves_code_as_written_is_refused_by_name() {
    let (written, refused) = style(
        "BasedOnStyle: inheritparentconfig\nDisableFormat: true\nOneLineFormatOffRegex: '^//'\n",
        "23.1.5",
    )
    .unwrap();
    assert_eq!(written, None);
    let starts: Vec<&str> = refused.iter().map(|why| &why[..20]).collect();
    assert_eq!(
        starts,
        [
            "`BasedOnStyle: Inher",
            "`DisableFormat` is n",
            "`OneLineFormatOffReg",
        ]
    );
}

#[test]
fn each_document_is_judged_and_handed_over_on_its_own() {
    let (written, refused) = style(
        "---\nLanguage: Cpp\nIndentWidth: 4\n---\n---\n- a list\n---\nLanguage: Json\n",
        "23.1.5",
    )
    .unwrap();
    assert_eq!(
        written.as_deref(),
        Some("---\nLanguage: Cpp\nIndentWidth: 4\n---\nLanguage: Json\n")
    );
    assert_eq!(
        refused,
        ["a document that is no mapping of keys is not handed to clang-format"]
    );
    // A file without a key leaves clang-format's own default.
    assert_eq!(style("", "1").unwrap(), (None, Vec::new()));
    assert!(style("a: [", "1").is_err());
}

#[test]
fn the_file_at_the_root_is_read_and_every_other_named() {
    let register = Register::builtin().unwrap();
    let (handed_over, problems) = handed(
        &register,
        &[
            (".clang-format", "BasedOnStyle: LLVM\n"),
            ("src/.clang-format", "IndentWidth: 4\n"),
        ],
        &["_clang-format", "lib/.clang-format-ignore", "main.c"],
    );
    assert_eq!(
        handed_over.style.as_deref(),
        Some("---\nBasedOnStyle: LLVM\n")
    );
    let named: Vec<String> = messages(&problems)
        .into_iter()
        .map(|(file, why)| format!("{file}: {}", &why[..8]))
        .collect();
    assert_eq!(
        named,
        [
            "src/.clang-format: not read",
            "_clang-format: not read",
            "lib/.clang-format-ignore: not read",
        ]
    );
    // Without the file clang-format's own default holds.
    let (handed_over, problems) = handed(&register, &[("main.c", "")], &[]);
    assert_eq!(handed_over, Handed::default());
    assert!(problems.is_empty());
}

#[test]
fn a_file_that_does_not_read_hands_nothing_over() {
    let register = Register::builtin().unwrap();
    let (handed_over, problems) = handed(&register, &[], &[".clang-format"]);
    assert_eq!(handed_over.style, None);
    assert_eq!(
        messages(&problems),
        [(
            ".clang-format".to_owned(),
            "cannot be read, so nothing of it is handed to clang-format: no such file".to_owned()
        )]
    );
    let (_, problems) = handed(&register, &[(".clang-format", "a: [")], &[]);
    assert!(
        problems[0]
            .message
            .starts_with("cannot be read, so nothing"),
        "{problems:?}"
    );
    let (_, problems) = handed(
        &register,
        &[(".clang-format", "IndentWidth: 4\nNope: 1\n")],
        &[],
    );
    assert_eq!(problems.len(), 1, "{problems:?}");
}

#[test]
fn a_register_without_clang_format_reads_nothing() {
    let mut register = Register::builtin().unwrap();
    register
        .program
        .retain(|name, _| name.as_str() != "clang-format");
    let (handed_over, problems) = handed(&register, &[(".clang-format", "IndentWidth: 4\n")], &[]);
    assert_eq!(handed_over, Handed::default());
    assert!(problems.is_empty());
}
