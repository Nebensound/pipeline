//! The `AsciiDoc` check (`nebensound-repo run asciidoc`): which documents are
//! checked, and how what Asciidoctor gave for them becomes findings.
//!
//! The check as a whole, through `run`, is in `run.rs`; the cases of the
//! check show it on real documents through the tool.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::Path;

use nebensound_repo::run::asciidoc::{self, Document, Finding, Include, Message, Results};

const ROOT: &str = "/work/repo";

fn document(file: &str, includes: &[&str], messages: Vec<Message>) -> Document {
    Document {
        file: file.to_owned(),
        includes: includes
            .iter()
            .map(|name| Include {
                name: (*name).to_owned(),
                whole: true,
            })
            .collect(),
        failed: None,
        messages,
        asks: Vec::new(),
        titled: false,
        revnumber: None,
        converted: None,
    }
}

fn message(severity: &str, text: &str, at: Option<(&str, u64)>) -> Message {
    Message {
        severity: severity.to_owned(),
        text: text.to_owned(),
        file: at.map(|(file, _)| format!("{ROOT}/{file}")),
        line: at.map(|(_, line)| line),
    }
}

/// The findings, each as `file[:line]: message`.
fn found(documents: Vec<Document>) -> Vec<String> {
    asciidoc::findings(&Results { documents }, Path::new(ROOT))
        .iter()
        .map(
            |Finding {
                 file,
                 line,
                 message,
             }| match line {
                Some(line) => format!("{file}:{line}: {message}"),
                None => format!("{file}: {message}"),
            },
        )
        .collect()
}

#[test]
fn a_document_without_a_message_has_no_finding() {
    assert_eq!(
        found(vec![document("README.adoc", &[], Vec::new())]),
        Vec::<String>::new()
    );
}

#[test]
fn a_message_from_a_warning_up_is_a_finding_and_one_below_is_none() {
    let messages = ["DEBUG", "INFO", "WARN", "ERROR", "FATAL", "UNKNOWN"]
        .iter()
        .map(|severity| message(severity, severity, Some(("README.adoc", 2))))
        .collect();
    assert_eq!(
        found(vec![document("README.adoc", &[], messages)]),
        [
            "README.adoc:2: WARN",
            "README.adoc:2: ERROR",
            "README.adoc:2: FATAL",
            "README.adoc:2: UNKNOWN",
        ]
    );
}

#[test]
fn a_finding_names_the_file_and_line_of_its_message_or_else_the_document() {
    let messages = vec![
        message("WARN", "in a part", Some(("docs/part.adoc", 7))),
        message("WARN", "without a place", None),
        Message {
            severity: "WARN".to_owned(),
            text: "outside".to_owned(),
            file: Some("/elsewhere/x.adoc".to_owned()),
            line: Some(3),
        },
        Message {
            severity: "WARN".to_owned(),
            text: "at the root itself".to_owned(),
            file: Some(ROOT.to_owned()),
            line: Some(1),
        },
    ];
    assert_eq!(
        found(vec![document("README.adoc", &[], messages)]),
        [
            "docs/part.adoc:7: in a part",
            "README.adoc: without a place",
            "README.adoc: outside",
            "README.adoc: at the root itself",
        ]
    );
}

#[test]
fn a_path_below_the_root_in_a_message_is_written_from_the_root() {
    let text = format!("include file not found: {ROOT}/docs/missing.adoc");
    assert_eq!(
        found(vec![document(
            "README.adoc",
            &[],
            vec![message("ERROR", &text, Some(("README.adoc", 3)))]
        )]),
        ["README.adoc:3: include file not found: docs/missing.adoc"]
    );
}

#[test]
fn a_document_that_cannot_be_loaded_is_a_finding_at_it() {
    let mut failed = document("README.adoc", &[], Vec::new());
    failed.failed = Some(format!(
        "asciidoctor: FAILED: {ROOT}/README.adoc: Failed to load AsciiDoc document - broken"
    ));
    assert_eq!(
        found(vec![failed]),
        [
            "README.adoc: Asciidoctor cannot load it: asciidoctor: FAILED: README.adoc: Failed \
             to load AsciiDoc document - broken"
        ]
    );
}

#[test]
fn a_document_another_includes_is_checked_only_where_it_is_included() {
    let documents = vec![
        document(
            "docs/part.adoc",
            &[],
            vec![message("WARN", "on its own", Some(("docs/part.adoc", 1)))],
        ),
        document(
            "README.adoc",
            &["docs/part"],
            vec![message(
                "WARN",
                "where it is included",
                Some(("docs/part.adoc", 4)),
            )],
        ),
    ];
    assert_eq!(found(documents), ["docs/part.adoc:4: where it is included"]);
}

#[test]
fn a_finding_two_documents_share_is_reported_once() {
    let shared = || message("WARN", "in the shared part", Some(("shared.adoc", 2)));
    let documents = vec![
        document("a.adoc", &["shared"], vec![shared()]),
        document("b.adoc", &["shared"], vec![shared()]),
        document("shared.adoc", &[], Vec::new()),
    ];
    assert_eq!(found(documents), ["shared.adoc:2: in the shared part"]);
}

#[test]
fn of_documents_that_include_each_other_the_first_is_checked() {
    let documents = vec![
        document("a.adoc", &["b", "a"], vec![message("WARN", "from a", None)]),
        document("b.adoc", &["a", "b"], vec![message("WARN", "from b", None)]),
        document("c.adoc", &["c"], vec![message("WARN", "from c", None)]),
    ];
    // c includes only itself, which is no other document's include.
    assert_eq!(found(documents), ["c.adoc: from c", "a.adoc: from a"]);
}

#[test]
fn an_include_is_matched_by_the_path_without_its_extension() {
    let documents = vec![
        document("docs/a.b.adoc", &[], vec![message("WARN", "a.b", None)]),
        document(".hidden", &[], vec![message("WARN", "hidden", None)]),
        document("NOTES", &[], vec![message("WARN", "notes", None)]),
        document("README.adoc", &["docs/a.b", ".hidden", "NOTES"], Vec::new()),
    ];
    assert!(found(documents).is_empty());
}

#[test]
fn an_include_of_a_document_in_a_folder_is_read_from_that_folder() {
    // Asciidoctor records what a document includes from the document's own
    // folder, its base directory.
    let documents = vec![
        document(
            "docs/guide.adoc",
            &["tools", "parts/soil"],
            vec![message(
                "WARN",
                "in the soil part",
                Some(("docs/parts/soil.adoc", 2)),
            )],
        ),
        document(
            "docs/tools.adoc",
            &[],
            vec![message("WARN", "tools on their own", None)],
        ),
        document(
            "docs/parts/soil.adoc",
            &[],
            vec![message("WARN", "soil on its own", None)],
        ),
        document(
            "tools.adoc",
            &[],
            vec![message("WARN", "the root's tools", None)],
        ),
    ];
    assert_eq!(
        found(documents),
        [
            "docs/parts/soil.adoc:2: in the soil part",
            "tools.adoc: the root's tools",
        ]
    );
}

#[test]
fn a_document_included_only_in_part_is_checked_on_its_own_as_well() {
    // Asciidoctor marks an include of a part (`tag=`, `tags=`, `lines=`);
    // only an include of the whole file covers it.
    let mut guide = document(
        "guide.adoc",
        &[],
        vec![message("WARN", "in the guide", Some(("guide.adoc", 2)))],
    );
    guide.includes = vec![
        Include {
            name: "parts/intro".to_owned(),
            whole: false,
        },
        Include {
            name: "parts/whole".to_owned(),
            whole: true,
        },
    ];
    let documents = vec![
        guide,
        document(
            "parts/intro.adoc",
            &[],
            vec![message(
                "WARN",
                "outside the tag",
                Some(("parts/intro.adoc", 9)),
            )],
        ),
        document(
            "parts/whole.adoc",
            &[],
            vec![message("WARN", "whole on its own", None)],
        ),
    ];
    assert_eq!(
        found(documents),
        [
            "guide.adoc:2: in the guide",
            "parts/intro.adoc:9: outside the tag",
        ]
    );
}
