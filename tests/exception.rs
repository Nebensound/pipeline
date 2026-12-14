//! Exceptions: the three forms hold to the same rules, and phase 0 lists
//! every exception that takes effect, with its reason, in one list.
//!
//! The allowances of markers are built from [`TODO_WORD`] and [`ALLOW`], so
//! that this file holds no marker and no allowance of its own: the search
//! runs over it as over every file of the repository.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use nebensound_repo::exception::{self, Exception};
use nebensound_repo::marker::ALLOWANCE as ALLOW;
use nebensound_repo::model::Exclusion;
use nebensound_repo::names::Reason;
use nebensound_repo::path::RelativePath;
use nebensound_repo::pattern::Pattern;
use support::{QUIET, call, repository};

const TODO_WORD: &str = "TODO";

/// The lines of the list of exceptions in what `check` prints.
fn listed(root: &std::path::Path) -> Vec<String> {
    let (output, _) = call(&["nebensound-repo", "-C", root.to_str().unwrap(), "check"]);
    let after = output
        .split_once("\nExceptions\n\n")
        .unwrap_or_else(|| panic!("no list of exceptions in {output}"))
        .1;
    after
        .lines()
        .take_while(|line| !line.is_empty())
        .map(|line| line.trim().to_owned())
        .collect()
}

fn path(text: &str) -> RelativePath {
    RelativePath::new(text).unwrap()
}

fn exclusion(at: &str, reason: &str) -> Exclusion {
    Exclusion {
        path: Pattern::Path(path(at)),
        reason: Reason::new(reason).unwrap(),
        only_if_empty: false,
    }
}

#[test]
fn every_exception_that_takes_effect_stands_in_one_list_with_its_reason() {
    let declaration = "[repo]\naudience = \"public\"\npipeline = { check = [\"rust\"] }\n\n\
                       [[exclude]]\npath = \"vendor\"\nreason = \"code of others\"\n\n\
                       [[exclude]]\npath = \"gone\"\nreason = \"takes out nothing\"\n";
    let notes = format!(
        "<!-- {ALLOW} the line below shows one -->\n{TODO_WORD}: x\n\n// {ALLOW} allows nothing\n"
    );
    let dir = repository(&[
        (".nebensound/repo.toml", declaration),
        ("vendor/notes.md", "# Notes\n"),
        ("notes.md", &notes),
        (
            ".env.example",
            "# nebensound:allow(R0017) an older client\nold=1\n# nebensound:allow(R0017)\nolder=1\n",
        ),
        (
            "rust-dependencies.toml",
            "[[advisory]]\nid = \"RUSTSEC-2021-0003\"\nreason = \"never called\"\n",
        ),
    ]);
    let mut expected = vec![
        ".nebensound/repo.toml: [[exclude]] vendor: code of others".to_owned(),
        format!("notes.md:1: {ALLOW}: the line below shows one"),
        "rust-dependencies.toml: the advisory RUSTSEC-2021-0003 is ignored: never called"
            .to_owned(),
    ];
    // The check of the example of an environment file is the program's.
    if cfg!(feature = "program") {
        expected.insert(
            0,
            ".env.example:1: nebensound:allow(R0017) for the name \"old\": an older client"
                .to_owned(),
        );
    }
    assert_eq!(listed(dir.path()), expected);
}

#[cfg(unix)]
#[test]
fn a_stretch_clang_format_leaves_as_written_is_listed_with_its_reason() {
    let declaration = "[repo]\naudience = \"public\"\npipeline = { check = [\"cpp\"] }\n";
    let dir = repository(&[
        (".nebensound/repo.toml", declaration),
        (
            "src/table.c",
            "// nebensound:allow(format) rows of four\n// clang-format off\nint a;\n// clang-format on\n",
        ),
    ]);
    std::fs::write(dir.path().join("src/latin.c"), b"int \xe4;\n").unwrap();
    std::os::unix::fs::symlink("table.c", dir.path().join("src/linked.c")).unwrap();
    support::git(dir.path(), &["add", "--all"]);
    let expected: Vec<String> = if cfg!(feature = "program") {
        vec![
            "src/table.c:1: nebensound:allow(format) for a stretch clang-format leaves as \
             written: rows of four"
                .to_owned(),
        ]
    } else {
        vec!["none".to_owned()]
    };
    assert_eq!(listed(dir.path()), expected);
}

#[test]
fn the_file_of_exceptions_counts_only_where_the_rust_check_reads_it() {
    let advisory = "[[advisory]]\nid = \"RUSTSEC-2021-0003\"\nreason = \"never called\"\n";
    // No unit runs the Rust check.
    let dir = repository(&[
        (".nebensound/repo.toml", QUIET),
        ("rust-dependencies.toml", advisory),
    ]);
    assert_eq!(listed(dir.path()), ["none"]);
    // A file that does not read is the Rust check's to report.
    let rust = "[repo]\naudience = \"public\"\npipeline = { check = [\"rust\"] }\n";
    let dir = repository(&[
        (".nebensound/repo.toml", rust),
        ("rust-dependencies.toml", "[[advisory]]\nid = \"X\"\n"),
    ]);
    assert_eq!(listed(dir.path()), ["none"]);
    // Nor is a file outside the root the file of exceptions.
    let dir = repository(&[
        (".nebensound/repo.toml", rust),
        ("sub/rust-dependencies.toml", advisory),
    ]);
    assert_eq!(listed(dir.path()), ["none"]);
}

#[test]
fn an_exclusion_without_a_reason_does_not_read() {
    let dir = repository(&[(
        ".nebensound/repo.toml",
        &format!("{QUIET}\n[[exclude]]\npath = \"vendor\"\n"),
    )]);
    let (output, code) = call(&[
        "nebensound-repo",
        "-C",
        dir.path().to_str().unwrap(),
        "check",
    ]);
    assert_ne!(code, 0, "{output}");
    assert!(output.contains("missing field `reason`"), "{output}");
}

#[test]
fn an_exclusion_counts_when_it_takes_out_a_file() {
    let files = [path("vendor/a.rs"), path("src/lib.rs")];
    let files: Vec<&RelativePath> = files.iter().collect();
    let kept = exclusion("vendor", "code of others");
    let gone = exclusion("gone", "nothing there");
    assert!(exception::takes_out(&kept, files.iter().copied()));
    assert!(!exception::takes_out(&gone, files.iter().copied()));
    assert_eq!(
        exception::excluded(&[kept, gone], &files),
        [Exception {
            file: ".nebensound/repo.toml".to_owned(),
            line: None,
            what: "[[exclude]] vendor".to_owned(),
            reason: "code of others".to_owned(),
        }]
    );
}

#[test]
fn the_list_stands_in_the_order_of_files_and_lines() {
    let at = |file: &str, line: Option<usize>, reason: &str| Exception {
        file: file.to_owned(),
        line,
        what: "it".to_owned(),
        reason: reason.to_owned(),
    };
    let list = [
        at("b", Some(12), "twelve"),
        at("b", Some(3), "three"),
        at("a", None, "whole\nfile"),
    ];
    assert_eq!(
        exception::report(&list),
        "Exceptions\n\n  a: it: whole\\nfile\n  b:3: it: three\n  b:12: it: twelve"
    );
    assert_eq!(exception::report(&[]), "Exceptions\n\n  none");
}

#[test]
fn the_list_shows_a_reason_up_to_the_end_of_its_comment() {
    assert_eq!(
        exception::listed_reason("a draft --> | a cell |"),
        "a draft"
    );
    assert_eq!(exception::listed_reason("a draft */ x */"), "a draft");
    assert_eq!(exception::listed_reason("a --> b */ c"), "a");
    assert_eq!(exception::listed_reason("--> after"), "--> after");
    assert_eq!(exception::listed_reason("no comment"), "no comment");
}

#[test]
fn the_one_reader_finds_an_allowance_of_any_rule_and_its_reason() {
    let directive = exception::directive("R0017");
    assert_eq!(directive, "nebensound:allow(R0017)");
    assert_eq!(
        exception::allowances("# nebensound:allow(R0017) an older name", &directive),
        [(2, Some("an older name"))]
    );
    assert_eq!(
        exception::allowances("# nebensound:allow(R0017) -->", &directive),
        [(2, None)]
    );
    assert!(exception::allowances("xnebensound:allow(R0017) a", &directive).is_empty());
    assert!(exception::allowances("nebensound:allow(R0017): a", &directive).is_empty());
    assert_eq!(
        exception::without_reason(&directive, "the name may stay"),
        "nebensound:allow(R0017) gives no reason why the name may stay. Write the reason \
         behind it, on the same line"
    );
}
