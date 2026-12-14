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
use nebensound_repo::linter_config::clang_format::{
    Handed, KEYS, NAME, UNFORMATTED, read_in, style,
};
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
    // Keys clang-format prints only where they hold something are read too.
    for key in [
        "TypenameMacros",
        "Macros",
        "RawStringFormats",
        "Cpp11BracedListStyle",
    ] {
        assert!(KEYS.contains(&key), "{key}");
    }
    assert_eq!(KEYS.len(), 196);
    assert_eq!(NAME, "clang-format");
    let (written, refused) = style(
        "BasedOnStyle: Google\nIndentWidth: 4\nIndentWidthh: 2\n1: x\nDisableFormat: false\nOneLineFormatOffRegex: ''\nSkipMacroDefinitionBody: false\nWhitespaceSensitiveMacros: []\n",
        "23.1.5",
    )
    .unwrap();
    assert_eq!(
        written.as_deref(),
        Some(
            "---\nBasedOnStyle: Google\nIndentWidth: 4\nDisableFormat: false\nOneLineFormatOffRegex: \"\"\nSkipMacroDefinitionBody: false\nWhitespaceSensitiveMacros: []\n"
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
        "BasedOnStyle: inheritparentconfig\nDisableFormat: true\nOneLineFormatOffRegex: '^//'\n\
         SkipMacroDefinitionBody: true\nWhitespaceSensitiveMacros: [STR]\n---\nBasedOnStyle: None\n\
         ---\nBasedOnStyle: 4\n---\nWhitespaceSensitiveMacros: x\n",
        "23.1.5",
    )
    .unwrap();
    assert_eq!(written, None);
    assert_eq!(
        refused[0],
        "`BasedOnStyle: InheritParentConfig` is not handed to clang-format: it takes the base of \
         the style from a file in a folder above, and the tool reads one file"
    );
    let named: Vec<&str> = refused[1..]
        .iter()
        .map(|why| why.split_once(" is not handed").unwrap().0)
        .collect();
    assert_eq!(
        named,
        [
            "`DisableFormat`",
            "`OneLineFormatOffRegex`",
            "`SkipMacroDefinitionBody`",
            "`WhitespaceSensitiveMacros`",
            "`BasedOnStyle`",
            "`BasedOnStyle`",
            "`WhitespaceSensitiveMacros`",
        ]
    );
    assert_eq!(
        refused[1],
        "`DisableFormat` is not handed to clang-format: at any value but `false`, it leaves every \
         file as it is written, and only a stretch switched off in the file, with its allowance \
         and its reason, stays as written"
    );
    // Each setting names the value that switches it off.
    let words: Vec<&str> = UNFORMATTED.iter().map(|(_, _, off)| off.words()).collect();
    assert_eq!(
        words,
        [
            "`false`",
            "a style other than `none`",
            "empty text",
            "`false`",
            "an empty list"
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

#[test]
fn a_file_whose_aliases_expand_to_too_many_values_is_not_read() {
    let register = Register::builtin().unwrap();
    let laughs = support::laughs(5);
    let (handed_over, problems) = handed(&register, &[(".clang-format", &laughs)], &[]);
    assert_eq!(handed_over, Handed::default());
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].message.starts_with(
            "cannot be read, so nothing of it is handed to clang-format: aliases expand to more \
             than 100000 values, which the tool does not read; write the values out instead of \
             using aliases."
        ),
        "{problems:?}"
    );
}
