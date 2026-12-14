//! The version writer `asciidoc`: the version of the plan written into the
//! header of the `AsciiDoc` documents of real repositories, and the header read
//! by the rules of Asciidoctor.
//!
//! That Asciidoctor.js shows the version written on the page, also where a
//! revision line states another one, is shown by the cases of the build
//! `asciidoctor`, which `cargo xtask check --all` runs through the tool.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use nebensound_repo::writer::asciidoc::{ASCIIDOC, Finding, WriteError, written};
use support::{Git, call};

/// The version the cases of [`written`] write.
const VERSION: &str = "1.2.3";

/// The text [`written`] gives for `text`, which has a title.
fn with_version(text: &str) -> String {
    written(text, VERSION).expect("a document with a title")
}

#[test]
fn a_title_alone_gets_the_version_as_the_last_line_of_its_header() {
    assert_eq!(with_version("= Title\n"), "= Title\n:revnumber: 1.2.3\n");
    assert_eq!(
        with_version("= Title\n\nBody.\n"),
        "= Title\n:revnumber: 1.2.3\n\nBody.\n"
    );
    // The title in the form of Markdown, and the closing marks of a title.
    assert_eq!(
        with_version("# Title\n\nBody.\n"),
        "# Title\n:revnumber: 1.2.3\n\nBody.\n"
    );
    assert_eq!(
        with_version("=\tTitle =\n"),
        "=\tTitle =\n:revnumber: 1.2.3\n"
    );
}

#[test]
fn a_revision_line_stays_and_the_entry_after_it_holds() {
    let text = "= Title\nJane Doe <jane@example.com>\nv9.9.9, 2020-01-01: The first\n:toc:\n\n\
                Body.\n";
    assert_eq!(
        with_version(text),
        "= Title\nJane Doe <jane@example.com>\nv9.9.9, 2020-01-01: The first\n:toc:\n\
         :revnumber: 1.2.3\n\nBody.\n"
    );
    // Entries and comments before the author line and between the lines.
    let text = "= Title\n:toc:\n// a comment\nJane Doe\n:icons:\nv9.9.9\n// another\n\nBody.\n";
    assert_eq!(
        with_version(text),
        "= Title\n:toc:\n// a comment\nJane Doe\n:icons:\nv9.9.9\n// another\n\
         :revnumber: 1.2.3\n\nBody.\n"
    );
    // A line after the revision line that is no entry starts the body.
    assert_eq!(
        with_version("= Title\nJane Doe\nv9.9.9\nBody.\n"),
        "= Title\nJane Doe\nv9.9.9\n:revnumber: 1.2.3\nBody.\n"
    );
}

#[test]
fn a_line_asciidoctor_reads_as_no_revision_line_starts_the_body() {
    // A line that starts with a colon is no revision line, unless a comma in
    // it is followed by something else than a colon.
    assert_eq!(
        with_version("= Title\nJane Doe\n:no entry\n"),
        "= Title\nJane Doe\n:revnumber: 1.2.3\n:no entry\n"
    );
    assert_eq!(
        with_version("= Title\nJane Doe\n:no,:entry\n"),
        "= Title\nJane Doe\n:revnumber: 1.2.3\n:no,:entry\n"
    );
    assert_eq!(
        with_version("= Title\nJane Doe\n:a, b\n\nBody.\n"),
        "= Title\nJane Doe\n:a, b\n:revnumber: 1.2.3\n\nBody.\n"
    );
}

#[test]
fn the_last_entry_of_revnumber_gets_the_version() {
    assert_eq!(
        with_version("= Title\n:revnumber: 0.1\n:toc:\n\nBody.\n"),
        "= Title\n:revnumber: 1.2.3\n:toc:\n\nBody.\n"
    );
    // Of two, the last; an entry before the title counts as well.
    assert_eq!(
        with_version(":revnumber: 0.1\n= Title\n:revnumber: 0.2\n"),
        ":revnumber: 0.1\n= Title\n:revnumber: 1.2.3\n"
    );
    assert_eq!(
        with_version(":revnumber: 0.1\n= Title\nv9.9.9\n"),
        ":revnumber: 1.2.3\n= Title\nv9.9.9\n"
    );
    // A name is compared the way Asciidoctor stores it.
    assert_eq!(
        with_version("= Title\n:Rev Number: 0.1\n"),
        "= Title\n:revnumber: 1.2.3\n"
    );
}

#[test]
fn an_entry_that_unsets_revnumber_counts_as_an_entry_of_it() {
    assert_eq!(
        with_version("= Title\n:revnumber!:\n\nBody.\n"),
        "= Title\n:revnumber: 1.2.3\n\nBody.\n"
    );
    assert_eq!(
        with_version("= Title\n:!revnumber:\n"),
        "= Title\n:revnumber: 1.2.3\n"
    );
    // One that unsets it with the version as its value still changes.
    assert_eq!(
        with_version("= Title\n:revnumber!: 1.2.3\n"),
        "= Title\n:revnumber: 1.2.3\n"
    );
}

#[test]
fn a_continued_value_is_replaced_with_its_lines() {
    assert_eq!(
        with_version("= Title\n:revnumber: 1.2 \\\n  .3\n:toc:\n"),
        "= Title\n:revnumber: 1.2.3\n:toc:\n"
    );
    assert_eq!(
        with_version("= Title\n:revnumber: 1 + \n 2 +\n 3\n\nBody.\n"),
        "= Title\n:revnumber: 1.2.3\n\nBody.\n"
    );
    // The value of another entry, continued and closed: the new line comes
    // after its last line.
    assert_eq!(
        with_version("= Title\n:description: one \\\n  two\n\nBody.\n"),
        "= Title\n:description: one \\\n  two\n:revnumber: 1.2.3\n\nBody.\n"
    );
}

#[test]
fn a_value_still_continued_at_the_end_of_the_header_keeps_the_new_line_out() {
    assert_eq!(
        with_version("= Title\n:toc:\n:description: one \\\n\nBody.\n"),
        "= Title\n:toc:\n:revnumber: 1.2.3\n:description: one \\\n\nBody.\n"
    );
    assert_eq!(
        with_version("= Title\n:description: one \\\n  two \\"),
        "= Title\n:revnumber: 1.2.3\n:description: one \\\n  two \\"
    );
    // A value continued before the title is closed by the title.
    assert_eq!(
        with_version(":description: one \\\n\n= Title\n"),
        ":description: one \\\n\n= Title\n:revnumber: 1.2.3\n"
    );
}

#[test]
fn blank_lines_comments_and_entries_may_stand_before_the_title() {
    let text = "\n\n// a comment\n////\nA block\n\nof comments\n////\n:toc:\n\n= Title\n\nBody.\n";
    assert_eq!(
        with_version(text),
        "\n\n// a comment\n////\nA block\n\nof comments\n////\n:toc:\n\n= Title\n\
         :revnumber: 1.2.3\n\nBody.\n"
    );
}

#[test]
fn a_comment_block_in_the_header_may_hold_blank_lines() {
    assert_eq!(
        with_version("= Title\n//////\n\nNot yet.\n\n//////\n:toc:\n\nBody.\n"),
        "= Title\n//////\n\nNot yet.\n\n//////\n:toc:\n:revnumber: 1.2.3\n\nBody.\n"
    );
    // One that is never closed takes the rest of the document, so the new
    // line goes above it.
    assert_eq!(
        with_version("= Title\n:toc:\n////\nThe rest.\n"),
        "= Title\n:toc:\n:revnumber: 1.2.3\n////\nThe rest.\n"
    );
}

#[test]
fn a_preprocessor_directive_is_passed_over() {
    let text = "= Title\n:toc:\nifdef::env-github[]\n:tip-caption: :bulb:\nendif::[]\n\
                include::attributes.adoc[]\n\nBody.\n";
    assert_eq!(
        with_version(text),
        "= Title\n:toc:\nifdef::env-github[]\n:tip-caption: :bulb:\nendif::[]\n\
         include::attributes.adoc[]\n:revnumber: 1.2.3\n\nBody.\n"
    );
    // A line that only starts like one is none, and here the author line.
    assert_eq!(
        with_version("= Title\ninclude::nothing\n"),
        "= Title\ninclude::nothing\n:revnumber: 1.2.3\n"
    );
}

#[test]
fn an_entry_inside_a_condition_is_not_the_writers() {
    // Whichever way the condition falls, the line after it holds.
    assert_eq!(
        with_version(
            "= Title\nJane Doe\nv9.9.9\nifdef::env-github[]\n:revnumber: 0.1\nendif::[]\n"
        ),
        "= Title\nJane Doe\nv9.9.9\nifdef::env-github[]\n:revnumber: 0.1\nendif::[]\n\
         :revnumber: 1.2.3\n"
    );
    assert_eq!(
        with_version("= Title\nifeval::[{x} > 1]\n:revnumber: 0.1\nendif::[]\n\nBody.\n"),
        "= Title\nifeval::[{x} > 1]\n:revnumber: 0.1\nendif::[]\n:revnumber: 1.2.3\n\nBody.\n"
    );
    // A condition on one line is a line of the condition itself.
    assert_eq!(
        with_version("= Title\nifdef::env-github[:revnumber: 0.1]\n"),
        "= Title\nifdef::env-github[:revnumber: 0.1]\n:revnumber: 1.2.3\n"
    );
    // An `endif` with no condition open closes nothing.
    assert_eq!(
        with_version("= Title\nendif::[]\n"),
        "= Title\nendif::[]\n:revnumber: 1.2.3\n"
    );
}

#[test]
fn a_header_that_ends_inside_a_condition_gets_the_line_above_it() {
    assert_eq!(
        with_version("= Title\nv9.9.9\nifdef::env-github[]\n:toc:\n\nendif::[]\n"),
        "= Title\nv9.9.9\n:revnumber: 1.2.3\nifdef::env-github[]\n:toc:\n\nendif::[]\n"
    );
    // Above the outermost condition open there.
    assert_eq!(
        with_version("= Title\n:toc:\nifdef::a[]\nifndef::b[]\n:icons:\n\nendif::[]\nendif::[]\n"),
        "= Title\n:toc:\n:revnumber: 1.2.3\nifdef::a[]\nifndef::b[]\n:icons:\n\nendif::[]\n\
         endif::[]\n"
    );
}

#[test]
fn an_entry_after_a_condition_that_holds_a_blank_line_is_not_seen() {
    // A limit the text cannot settle: the writer's header ends at the blank
    // line, so it replaces the entry before the condition, and where the
    // condition does not hold, Asciidoctor reads on and the later entry
    // holds.
    assert_eq!(
        with_version(
            "= Title\n:revnumber: 0.1\nifdef::env-github[]\n:toc:\n\nendif::[]\n:revnumber: 0.2\n"
        ),
        "= Title\n:revnumber: 1.2.3\nifdef::env-github[]\n:toc:\n\nendif::[]\n:revnumber: 0.2\n"
    );
}

#[test]
fn a_line_that_only_looks_like_an_entry_is_none() {
    // No space after the name, a name that starts with no letter, digit or
    // `_`, three slashes, and a line in brackets that is no directive: each
    // is the author line.
    for line in [":revnumber:1.0", ":-x: y", "///", ":no-end", "[[top]]"] {
        assert_eq!(
            with_version(&format!("= Title\n{line}\n")),
            format!("= Title\n{line}\n:revnumber: 1.2.3\n"),
            "{line}"
        );
    }
    // A tab after the name, and the version already there.
    assert_eq!(
        with_version("= Title\n:revnumber:\t1.2.3\n"),
        "= Title\n:revnumber:\t1.2.3\n"
    );
}

#[test]
fn a_document_that_holds_the_version_already_stays_as_it_is() {
    let once = with_version("= Title\nJane Doe\nv9.9.9\n\nBody.\n");
    assert_eq!(with_version(&once), once);
    let once = with_version("= Title");
    assert_eq!(with_version(&once), once);
}

#[test]
fn the_line_endings_stay_the_ones_the_file_has() {
    assert_eq!(
        with_version("= Title\r\n\r\nBody.\r\n"),
        "= Title\r\n:revnumber: 1.2.3\r\n\r\nBody.\r\n"
    );
    assert_eq!(
        with_version("= Title\r\n:revnumber: 0.1\r\n"),
        "= Title\r\n:revnumber: 1.2.3\r\n"
    );
    // Without a final line break, the file keeps ending without one.
    assert_eq!(with_version("= Title"), "= Title\n:revnumber: 1.2.3");
    assert_eq!(
        with_version("= Title\r\nJane Doe"),
        "= Title\r\nJane Doe\r\n:revnumber: 1.2.3"
    );
    assert_eq!(
        with_version("= Title\nJane Doe  "),
        "= Title\nJane Doe  \n:revnumber: 1.2.3"
    );
}

#[test]
fn a_byte_order_mark_stays_before_the_title() {
    assert_eq!(
        with_version("\u{feff}= Title\n"),
        "\u{feff}= Title\n:revnumber: 1.2.3\n"
    );
}

#[test]
fn a_document_without_a_title_gets_nothing() {
    for text in [
        "",
        "\n\n",
        "// a comment\n",
        "Just a paragraph.\n",
        "== A section\n",
        "=Title\n",
        "= \n",
        "Title\n=====\n",
        "[[top]]\n= Title\n",
        ".A block title\n= Title\n",
        "////\nNever closed.\n= Title\n",
        ":toc:\n",
        "ifdef::env-github[]\n= Title\nendif::[]\n",
        "include::attributes.adoc[]\n= Title\n",
    ] {
        assert_eq!(written(text, VERSION), None, "{text:?}");
    }
}

/// A repository whose root selects the writer and the check `asciidoc`, with
/// these files beside its declaration, in one commit.
fn documents(files: &[(&str, &str)]) -> Git {
    let git = Git::new();
    git.write(&[(
        ".nebensound/repo.toml",
        "[repo]\naudience = \"public\"\npipeline = { version = [\"asciidoc\"], check = \
         [\"asciidoc\"] }\n",
    )]);
    git.write(files);
    git.commit("feat: start");
    git
}

/// A file of the fixture as it stands.
fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).expect("a file in the fixture")
}

/// `write-versions` on the fixture: what it printed and its exit code.
fn write_versions(git: &Git) -> (String, u8) {
    call(&["nebensound-repo", "-C", git.root(), "write-versions"])
}

#[test]
fn every_document_with_a_title_gets_the_version_of_the_commit() {
    let git = documents(&[
        ("index.adoc", "= Index\n\nBody.\n"),
        ("guide/setup.adoc", "= Setup\nJane Doe\nv9.9.9\n\nBody.\n"),
        ("guide/notes.adoc", "= Notes\n:revnumber: 0.1\n"),
        ("guide/part.adoc", "A part the index includes.\n"),
    ]);

    let (text, code) = write_versions(&git);

    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("the repository: its documents get 0.0.1."),
        "{text}"
    );
    assert!(
        text.contains(
            "guide/part.adoc has no title the writer reads, so it gets no version: it is a part \
             other documents include, or a document with no place where a version is shown."
        ),
        "{text}"
    );
    // Only the writer asciidoc is selected, so the writer cargo says nothing.
    assert!(!text.contains("Cargo"), "{text}");
    assert_eq!(
        read(git.path(), "index.adoc"),
        "= Index\n:revnumber: 0.0.1\n\nBody.\n"
    );
    assert_eq!(
        read(git.path(), "guide/setup.adoc"),
        "= Setup\nJane Doe\nv9.9.9\n:revnumber: 0.0.1\n\nBody.\n"
    );
    assert_eq!(
        read(git.path(), "guide/notes.adoc"),
        "= Notes\n:revnumber: 0.0.1\n"
    );
    assert_eq!(
        read(git.path(), "guide/part.adoc"),
        "A part the index includes.\n"
    );
    let status = git.run(&["status", "--porcelain=v1", "--untracked-files=all"]);
    let changed: Vec<&str> = status.lines().map(|line| &line[3..]).collect();
    assert_eq!(
        changed,
        ["guide/notes.adoc", "guide/setup.adoc", "index.adoc"],
        "{status}"
    );

    // A second call changes nothing.
    let (text, code) = write_versions(&git);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("Nothing to write: every document already holds its version."),
        "{text}"
    );
    assert!(!text.contains("Wrote"), "{text}");
}

#[test]
fn a_document_the_check_does_not_check_is_no_document() {
    let git = Git::new();
    git.write(&[
        (
            ".nebensound/repo.toml",
            "[repo]\naudience = \"public\"\npipeline = { version = [\"asciidoc\"], check = \
             [\"asciidoc\"] }\n\n[[exclude]]\npath   = \"draft.adoc\"\nreason = \"a draft, not \
             yet a document\"\n",
        ),
        ("index.adoc", "= Index\n"),
        ("draft.adoc", "= Draft\n"),
    ]);
    git.commit("feat: start");
    std::os::unix::fs::symlink("index.adoc", git.path().join("linked.adoc")).unwrap();
    git.run(&["add", "linked.adoc"]);
    git.commit("feat: link the index");

    let (text, code) = write_versions(&git);

    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("linked.adoc is left out: it is a symbolic link"),
        "{text}"
    );
    assert!(text.contains("Wrote index.adoc."), "{text}");
    assert_eq!(read(git.path(), "draft.adoc"), "= Draft\n");
}

#[test]
fn a_unit_the_commit_does_not_touch_gets_nothing() {
    let git = Git::new();
    git.write(&[
        (
            ".nebensound/repo.toml",
            "[repo]\naudience = \"public\"\npipeline = { check = [\"asciidoc\"] }\n\n\
             [component.guide]\npath     = \"guide\"\npipeline = { version = [\"asciidoc\"] }\n\n\
             [component.manual]\npath     = \"manual\"\npipeline = { version = [\"asciidoc\"] }\n",
        ),
        ("guide/index.adoc", "= Guide\n"),
        ("manual/index.adoc", "= Manual\n"),
    ]);
    git.commit("feat: start");
    git.write(&[("guide/index.adoc", "= The guide\n")]);
    git.commit("fix: name the guide");

    let (text, code) = write_versions(&git);

    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains(
            "component manual is not touched by this commit, so nothing is written for it."
        ),
        "{text}"
    );
    assert!(
        text.contains("component guide: its documents get 0.0.2."),
        "{text}"
    );
    assert_eq!(
        read(git.path(), "guide/index.adoc"),
        "= The guide\n:revnumber: 0.0.2\n"
    );
    assert_eq!(read(git.path(), "manual/index.adoc"), "= Manual\n");
}

#[test]
fn a_document_below_two_units_gets_the_version_of_the_innermost() {
    let git = Git::new();
    git.write(&[
        (
            ".nebensound/repo.toml",
            "[repo]\naudience = \"public\"\nminimum-version = \"2.0.0\"\npipeline = { version = \
             [\"asciidoc\"], check = [\"asciidoc\"] }\n\n[component.guide]\npath     = \
             \"guide\"\npipeline = { version = [\"asciidoc\"] }\n",
        ),
        ("index.adoc", "= Index\n"),
        ("guide/index.adoc", "= Guide\n"),
    ]);
    git.commit("feat: start");

    let (text, code) = write_versions(&git);

    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains(
            "guide/index.adoc belongs to component guide, which lies inside and gets a version \
             of its own."
        ),
        "{text}"
    );
    assert_eq!(
        read(git.path(), "index.adoc"),
        "= Index\n:revnumber: 2.0.0\n"
    );
    assert_eq!(
        read(git.path(), "guide/index.adoc"),
        "= Guide\n:revnumber: 0.0.1\n"
    );
}

#[test]
fn a_document_that_is_not_utf8_fails_by_name_and_nothing_is_written() {
    let git = documents(&[("index.adoc", "= Index\n")]);
    fs::write(git.path().join("latin.adoc"), b"= Caf\xe9\n").unwrap();
    git.run(&["add", "latin.adoc"]);
    git.commit("feat: add a document");

    let (text, code) = write_versions(&git);

    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("latin.adoc: not valid AsciiDoc: it is not UTF-8 (invalid utf-8 sequence"),
        "{text}"
    );
    // No unit fails for want of a title while a document of it is not read.
    assert!(!text.contains("selects the version writer"), "{text}");
    assert_eq!(read(git.path(), "index.adoc"), "= Index\n");
}

/// The finding of the repository when it holds no document of its own in
/// which the writer reads a title.
const NO_TITLE: &str = "the repository selects the version writer asciidoc, and holds no \
                        AsciiDoc document of its own in which the writer reads a title, `= \
                        Title` or `# Title` as the first line after blank lines, comments and \
                        attribute entries: there is no document to give the version to";

#[test]
fn a_unit_without_a_document_with_a_title_fails_by_its_name() {
    let git = documents(&[("part.adoc", "A part.\n")]);

    let (text, code) = write_versions(&git);

    assert_eq!(code, 1, "{text}");
    assert!(text.contains(NO_TITLE), "{text}");
}

#[test]
fn a_title_below_block_metadata_is_none_the_writer_reads() {
    // Asciidoctor reads the title below an anchor; the writer does not, and
    // the finding says which title it reads.
    let git = documents(&[("index.adoc", "[[top]]\n= Index\n\nBody.\n")]);

    let (text, code) = write_versions(&git);

    assert_eq!(code, 1, "{text}");
    assert!(text.contains(NO_TITLE), "{text}");
    assert_eq!(
        read(git.path(), "index.adoc"),
        "[[top]]\n= Index\n\nBody.\n"
    );
}

#[test]
fn the_documents_of_a_unit_inside_count_for_it_alone() {
    // The repository holds no titled document of its own: the one with a
    // title belongs to the component inside it, which gets its own version.
    let git = Git::new();
    git.write(&[
        (
            ".nebensound/repo.toml",
            "[repo]\naudience = \"public\"\npipeline = { version = [\"asciidoc\"], check = \
             [\"asciidoc\"] }\n\n[component.guide]\npath     = \"guide\"\npipeline = { version \
             = [\"asciidoc\"] }\n",
        ),
        ("part.adoc", "A part.\n"),
        ("guide/index.adoc", "= Guide\n"),
    ]);
    git.commit("feat: start");

    let (text, code) = write_versions(&git);

    assert_eq!(code, 1, "{text}");
    assert!(text.contains(NO_TITLE), "{text}");
    assert!(!text.contains("component guide selects"), "{text}");
    assert_eq!(read(git.path(), "guide/index.adoc"), "= Guide\n");
}

#[test]
fn a_document_of_a_unit_inside_is_read_and_reported_once() {
    let git = Git::new();
    git.write(&[
        (
            ".nebensound/repo.toml",
            "[repo]\naudience = \"public\"\npipeline = { version = [\"asciidoc\"], check = \
             [\"asciidoc\"] }\n\n[component.guide]\npath     = \"guide\"\npipeline = { version \
             = [\"asciidoc\"] }\n",
        ),
        ("index.adoc", "= Index\n"),
    ]);
    fs::create_dir_all(git.path().join("guide")).unwrap();
    fs::write(git.path().join("guide/latin.adoc"), b"= Caf\xe9\n").unwrap();
    git.run(&["add", "--all"]);
    git.commit("feat: start");

    let (text, code) = write_versions(&git);

    assert_eq!(code, 1, "{text}");
    assert_eq!(
        text.matches("guide/latin.adoc: not valid AsciiDoc").count(),
        1,
        "{text}"
    );
}

#[test]
fn a_document_that_cannot_be_written_back_fails_by_name() {
    let git = documents(&[("index.adoc", "= Index\n")]);
    let file = git.path().join("index.adoc");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();

    let (text, code) = write_versions(&git);

    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("index.adoc: could not be written: "),
        "{text}"
    );
}

#[test]
fn the_writers_cargo_and_asciidoc_write_side_by_side() {
    let git = Git::new();
    git.write(&[
        (
            ".nebensound/repo.toml",
            "[repo]\naudience = \"public\"\npipeline = { check = [\"asciidoc\"] }\n\n\
             [component.lib]\npath     = \"lib\"\npipeline = { version = [\"cargo\"] }\n\n\
             [component.guide]\npath     = \"guide\"\npipeline = { version = [\"asciidoc\"] }\n",
        ),
        (
            "lib/Cargo.toml",
            "[package]\nname    = \"lib\"\nedition = \"2024\"\n",
        ),
        ("guide/index.adoc", "= Guide\n"),
    ]);
    git.commit("feat: start");

    let (text, code) = write_versions(&git);

    assert_eq!(code, 0, "{text}");
    assert!(text.contains("Wrote lib/Cargo.toml."), "{text}");
    assert!(text.contains("Wrote guide/index.adoc."), "{text}");
}

#[test]
fn the_findings_read_one_per_line() {
    let error = WriteError(vec![
        Finding {
            document: Some("a\nb.adoc".to_owned()),
            message: "cannot be read: gone".to_owned(),
        },
        Finding {
            document: None,
            message: "the repository holds nothing".to_owned(),
        },
    ]);
    assert_eq!(
        error.to_string(),
        "a\\nb.adoc: cannot be read: gone\nthe repository holds nothing"
    );
    assert_eq!(ASCIIDOC, "asciidoc");
}
