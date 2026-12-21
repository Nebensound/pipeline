//! The answers of `init`: as arguments, and as answers to the questions it
//! asks on a terminal, here with the input handed in.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;
use std::io::{BufRead, Read};
use std::path::Path;

use nebensound_repo::audience::Visibility;
use nebensound_repo::init::answers::{self, Component, Licence};
use nebensound_repo::init::{self, Answer, Answers, DECLARATION, MARKER, Terminal};
use nebensound_repo::model::Audience;
use nebensound_repo::repository::Repository;
use support::{call, central, git, repository};

/// A Rust service that a Python service fits as well, with two packages
/// below the root.
const TWO_PRESETS: &[(&str, &str)] = &[
    (
        "Cargo.toml",
        "[package]\nname = \"service\"\n\n[[bin]]\nname = \"run\"\npath = \"run.rs\"\n\n\
         [workspace]\nmembers = [\"crates/*\"]\n",
    ),
    ("Cargo.lock", "version = 4\n"),
    ("run.rs", "fn main() {}\n"),
    ("uv.lock", "version = 1\n"),
    ("deploy/Dockerfile", "FROM scratch\n"),
    (
        "crates/cli/Cargo.toml",
        "[package]\nname = \"cli\"\n\n[[bin]]\nname = \"cli\"\npath = \"main.rs\"\n",
    ),
    ("crates/cli/main.rs", "fn main() {}\n"),
    ("crates/core/Cargo.toml", "[package]\nname = \"core\"\n"),
    ("crates/core/src/lib.rs", "//! Core.\n"),
];

/// The files of a repository, each with what it holds.
type Files<'a> = &'a [(&'a str, &'a str)];

/// Every file `init` writes, by its path.
const WRITTEN: &[&str] = &[
    ".nebensound/repo.toml",
    ".github/workflows/nebensound.yml",
    ".github/dependabot.yml",
    "README.md",
    "LICENSE",
    "AGENTS.md",
    ".github/CODEOWNERS",
    ".gitignore",
    ".editorconfig",
];

/// A purpose that Markdown, Prettier, GitHub and the marker search would
/// each read as something else, were it written as it is. The allowance it
/// holds is split in two here, so that this file holds none.
const PURPOSE: &str = concat!(
    // nebensound:allow(todo) a purpose that holds a marker, which init writes escaped as text
    "# Reads *sensors* of a [workshop](x.md) & <b>more</b>: `TODO: check` ",
    "nebensound:",
    "allow(todo) https://example.org me@example.org (www. now)"
);

/// A purpose with nothing in it but the punctuation of a sentence.
const SENTENCE: &str = "Reads the sensors of a well-known workshop, and sends what they \
                        measure (once a minute) to the archive; it doesn't keep it. Why? \
                        Nobody asked (yet.) Fine!";

/// A repository with these files, its `origin` named, so that the README of
/// every copy carries the same title.
fn named(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = repository(files);
    git(
        dir.path(),
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/workshop.git",
        ],
    );
    dir
}

fn root(path: &Path) -> &str {
    path.to_str().expect("a path in UTF-8")
}

/// `init` called with these arguments, without a terminal.
fn init(path: &Path, args: &[&str]) -> (String, u8) {
    let mut all = vec!["nebensound-repo", "-C", root(path), "init"];
    all.extend(args);
    call(&all)
}

/// `init` on a terminal that types `input`: the report, or the refusals,
/// and what the terminal showed.
fn asked(
    path: &Path,
    visibility: Option<Visibility>,
    answers: Answers,
    input: &str,
) -> (Result<String, String>, String) {
    let mut typed = input.as_bytes();
    let mut shown = Vec::new();
    let mut terminal = Terminal {
        input: &mut typed,
        output: &mut shown,
    };
    let outcome = init::run(
        &Repository::at(path),
        &central(),
        visibility,
        answers,
        Some(&mut terminal),
        "0.0.84",
    )
    .map(|outcome| outcome.report)
    .map_err(|failure| failure.to_string());
    (outcome, String::from_utf8(shown).expect("text"))
}

/// The files `init` writes, as they stand.
fn files(path: &Path) -> Vec<(String, Option<String>)> {
    WRITTEN
        .iter()
        .map(|file| ((*file).to_owned(), fs::read_to_string(path.join(file)).ok()))
        .collect()
}

/// What a folder holds, every path below it but Git's own.
fn listing(path: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![path.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).expect("a folder") {
            let entry = entry.expect("an entry");
            if entry.file_name() == ".git" {
                continue;
            }
            found.push(entry.path().display().to_string());
            if entry.path().is_dir() {
                folders.push(entry.path());
            }
        }
    }
    found.sort();
    found
}

#[test]
fn the_same_answers_as_arguments_and_on_a_terminal_write_the_same_files() {
    let arguments = named(TWO_PRESETS);
    let terminal = named(TWO_PRESETS);

    let (report, code) = init(
        arguments.path(),
        &[
            "--audience",
            "customer",
            "--preset",
            "python-service",
            "--publish",
            "--component",
            "crates/cli",
            "--component",
            "crates/core/",
            "--purpose",
            PURPOSE,
            "--owner",
            "@example/maintainers",
            "--owner",
            "@someone",
            "--license",
            "proprietary",
        ],
    );
    assert_eq!(code, 0, "{report}");

    let (outcome, shown) = asked(
        terminal.path(),
        None,
        Answers::default(),
        &format!(
            "customer\npython-service\nyes\ncrates/cli crates/core/\n{PURPOSE}\n\
             @example/maintainers @someone\nproprietary\n"
        ),
    );
    outcome.expect("init runs");
    assert_eq!(shown.matches("? (").count(), 7, "{shown}");

    // The caller differs only in its pin: a release here, none there.
    let pinned = |files: Vec<(String, Option<String>)>| -> Vec<(String, Option<String>)> {
        files
            .into_iter()
            .filter(|(file, _)| file != ".github/workflows/nebensound.yml")
            .collect()
    };
    assert_eq!(
        pinned(files(arguments.path())),
        pinned(files(terminal.path()))
    );
    let declaration = fs::read_to_string(terminal.path().join(DECLARATION)).unwrap();
    for line in [
        "audience = \"customer\"\n",
        "# The preset python-service: uv.lock and deploy/Dockerfile stand at the root. It \
         publishes to ghcr.\npipeline = \"python-service\"\n",
        "\n[component.cli]\npath = \"crates/cli\"\n",
        "[component.cli.pipeline]\n",
        "\n[component.core]\npath = \"crates/core\"\n",
    ] {
        assert!(declaration.contains(line), "{line:?} in:\n{declaration}");
    }
    assert!(!declaration.contains(MARKER), "{declaration}");
}

#[test]
fn a_folder_or_an_owner_named_twice_is_written_once() {
    let arguments = named(TWO_PRESETS);
    let terminal = named(TWO_PRESETS);

    let (report, code) = init(
        arguments.path(),
        &[
            "--audience",
            "customer",
            "--preset",
            "rust-service",
            "--component",
            "crates/cli",
            "--component",
            "crates/cli/",
            "--owner",
            "@Example/Maintainers @someone",
            "--owner",
            "@example/maintainers",
        ],
    );
    assert_eq!(code, 0, "{report}");
    let (outcome, _) = asked(
        terminal.path(),
        None,
        Answers::default(),
        "customer\nrust-service\nno\ncrates/cli crates/cli/\n\n\
         @Example/Maintainers @someone @example/maintainers\n\n",
    );
    outcome.expect("init runs");

    for dir in [&arguments, &terminal] {
        let declaration = fs::read_to_string(dir.path().join(DECLARATION)).unwrap();
        assert_eq!(
            declaration.matches("\n[component.cli]\n").count(),
            1,
            "{declaration}"
        );
        assert!(
            toml::from_str::<toml::Table>(&declaration).is_ok(),
            "{declaration}"
        );
        let owners = fs::read_to_string(dir.path().join(".github/CODEOWNERS")).unwrap();
        assert!(
            owners.contains("\n* @Example/Maintainers @someone\n"),
            "{owners}"
        );
    }
}

#[test]
fn publishing_is_held_to_the_preset_chosen_on_a_terminal() {
    let fits = &[
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
        ("Cargo.lock", "version = 4\n"),
        ("uv.lock", "version = 1\n"),
        ("deploy/Dockerfile", "FROM scratch\n"),
    ];
    let publishing = Answers {
        publish: Answer::Is(true),
        ..Answers::default()
    };

    // Without a terminal the first preset is written, which publishes
    // nowhere.
    let dir = named(fits);
    let (report, code) = init(dir.path(), &["--visibility", "public", "--publish"]);
    assert_eq!(code, 2, "{report}");
    assert!(
        report.contains("--publish: the preset rust-workspace publishes nowhere"),
        "{report}"
    );

    // On a terminal the preset is still open: one that cannot publish is
    // asked again.
    let dir = named(fits);
    let (outcome, shown) = asked(
        dir.path(),
        Some(Visibility::Public),
        publishing.clone(),
        "rust-workspace\n\npython-service\n",
    );
    outcome.expect("init runs");
    assert_eq!(
        shown
            .matches("--publish: the preset rust-workspace publishes nowhere\n")
            .count(),
        2,
        "{shown}"
    );
    let declaration = fs::read_to_string(dir.path().join(DECLARATION)).unwrap();
    assert!(
        declaration.contains("It publishes to ghcr.\npipeline = \"python-service\"\n"),
        "{declaration}"
    );

    // Where the input ends before a preset is chosen, the first is written,
    // and the call is refused as without a terminal.
    let dir = named(fits);
    let (outcome, _) = asked(dir.path(), Some(Visibility::Public), publishing.clone(), "");
    assert_eq!(
        outcome,
        Err("--publish: the preset rust-workspace publishes nowhere".to_owned())
    );
    assert!(!dir.path().join(DECLARATION).exists());

    // Where no preset that fits publishes, the terminal changes nothing.
    let dir = named(&[
        ("Cargo.toml", "[workspace]\n"),
        ("Cargo.lock", "version = 4\n"),
    ]);
    let (outcome, shown) = asked(dir.path(), Some(Visibility::Public), publishing, "");
    assert_eq!(shown, "");
    assert_eq!(
        outcome,
        Err("--publish: the preset rust-workspace publishes nowhere".to_owned())
    );
}

#[test]
fn every_question_answered_leaves_only_the_markers_no_answer_resolves() {
    let dir = named(TWO_PRESETS);

    let (outcome, _) = asked(
        dir.path(),
        Some(Visibility::Private),
        Answers::default(),
        "internal\nrust-service\nno\nnone\nReads the sensors.\n@example\n\n",
    );

    let report = outcome.expect("init runs");
    assert!(!report.contains("Decisions left open"), "{report}");
    for file in WRITTEN {
        let text = fs::read_to_string(dir.path().join(file)).unwrap();
        assert!(!text.contains(MARKER), "{file}:\n{text}");
    }
    // The audience internal gives the proprietary notice by default.
    assert_eq!(
        fs::read_to_string(dir.path().join("LICENSE")).unwrap(),
        Licence::Proprietary.text()
    );
    assert!(
        report
            .contains("components: none, as answered; the Cargo packages crates/cli, crates/core"),
        "{report}"
    );

    git(dir.path(), &["add", "--all"]);
    let (checked, _) = call(&[
        "nebensound-repo",
        "-C",
        root(dir.path()),
        "check",
        "--visibility",
        "private",
    ]);
    assert!(checked.contains(" 0 errors"), "{checked}");
}

#[test]
fn without_answers_and_without_a_terminal_the_files_are_those_of_before() {
    let asked_nothing = named(TWO_PRESETS);
    let terminal_ended = named(TWO_PRESETS);

    let (report, code) = init(asked_nothing.path(), &["--visibility", "public"]);
    assert_eq!(code, 0, "{report}");
    // A terminal whose input ends at once is asked nothing, either.
    let (outcome, shown) = asked(
        terminal_ended.path(),
        Some(Visibility::Public),
        Answers::default(),
        "",
    );
    outcome.expect("init runs");
    assert_eq!(shown.matches("? (").count(), 1, "{shown}");

    let unpinned = |path: &Path| {
        files(path)
            .into_iter()
            .filter(|(file, _)| file != ".github/workflows/nebensound.yml")
            .collect::<Vec<_>>()
    };
    assert_eq!(
        unpinned(asked_nothing.path()),
        unpinned(terminal_ended.path())
    );
    let declaration = fs::read_to_string(asked_nothing.path().join(DECLARATION)).unwrap();
    // nebensound:allow(todo) the test holds the markers init writes
    assert!(declaration.contains("# TODO(init): keep the pipeline below"));
    // nebensound:allow(todo) the test holds the markers init writes
    assert!(declaration.contains("# TODO(init): declare the Cargo packages"));
    for file in ["README.md", "LICENSE", ".github/CODEOWNERS"] {
        assert!(
            fs::read_to_string(asked_nothing.path().join(file))
                .unwrap()
                .contains(MARKER),
            "{file}"
        );
    }
}

#[test]
fn a_contradicting_argument_is_a_wrong_call_and_nothing_is_written() {
    let cases: &[(Files, &[&str], &str)] = &[
        (
            &[],
            &["--visibility", "public", "--audience", "internal"],
            "the audience internal does not fit a repository that is public on GitHub",
        ),
        (
            &[],
            &["--visibility", "private", "--audience", "public"],
            "the audience public does not fit a repository that is private on GitHub",
        ),
        (
            TWO_PRESETS,
            &["--preset", "rust-library"],
            "the preset rust-library does not fit; what fits is rust-service, python-service",
        ),
        (
            &[],
            &["--preset", "rust-library"],
            "the preset rust-library does not fit: no preset fits what init recognised",
        ),
        (
            &[],
            &["--publish"],
            "--publish: no preset that fits is written, so nothing is there to publish",
        ),
        (
            &[("Cargo.toml", "[workspace]\n")],
            &["--publish"],
            "--publish: the preset rust-workspace publishes nowhere",
        ),
        (
            TWO_PRESETS,
            &["--component", "crates/web"],
            "crates/web is none of the packages init found: crates/cli, crates/core",
        ),
        (
            &[],
            &["--component", "crates/web"],
            "crates/web is none of the packages init found: it found none below the root",
        ),
        (
            &[
                ("a/x/Cargo.toml", "[package]\nname = \"a\"\n"),
                ("b/x/Cargo.toml", "[package]\nname = \"b\"\n"),
            ],
            &["--component", "a/x", "--component", "b/x"],
            "a/x and b/x would both be the component x",
        ),
        (
            &[("README.md", "# x\n\nA tool.\n")],
            &["--purpose", "A tool."],
            "--purpose answers for README.md, which init does not write: Git tracks one in the \
             repository already",
        ),
        (
            &[("docs/README.md", "# x\n\nA tool.\n")],
            &["--purpose", ""],
            "--purpose answers for README.md, which init does not write: Git tracks one in the \
             repository already",
        ),
        (
            &[("LICENSE", "All rights reserved.\n")],
            &["--license", "open"],
            "--license answers for LICENSE, which init does not write",
        ),
        (
            &[(".nebensound/repo.toml", support::QUIET)],
            &[
                "--audience",
                "public",
                "--preset",
                "none",
                "--no-components",
            ],
            "--audience answers for .nebensound/repo.toml, which init does not write: it \
             exists, and init never overwrites a file",
        ),
    ];
    for (files, args, refusal) in cases {
        let dir = named(files);
        let before = listing(dir.path());

        let (report, code) = init(dir.path(), args);

        assert_eq!(code, 2, "{args:?}: {report}");
        assert!(
            report.contains(refusal),
            "{args:?}: {refusal:?} in:\n{report}"
        );
        assert_eq!(listing(dir.path()), before, "{args:?}");
    }
}

#[test]
fn every_contradiction_is_named_at_once() {
    let dir = named(&[
        (".nebensound/repo.toml", support::QUIET),
        ("README.md", "# x\n\nA tool.\n"),
    ]);
    fs::create_dir_all(dir.path().join("docs")).unwrap();
    fs::write(dir.path().join("docs/CODEOWNERS"), "* @x\n").unwrap();

    let (report, code) = init(
        dir.path(),
        &[
            "--purpose",
            "A tool.",
            "--owner",
            "@x",
            "--publish",
            "--preset",
            "none",
            "--component",
            "crates/x",
        ],
    );

    assert_eq!(code, 2, "{report}");
    for refusal in [
        "--preset answers for .nebensound/repo.toml",
        "--publish answers for .nebensound/repo.toml",
        "--component or --no-components answers for .nebensound/repo.toml",
        "--purpose answers for README.md",
        "--owner answers for .github/CODEOWNERS, which init does not write: docs/CODEOWNERS \
         counts in its place, and init writes none beside it",
        "the preset none does not fit",
        "--publish: no preset that fits is written",
        "crates/x is none of the packages init found",
    ] {
        assert!(report.contains(refusal), "{refusal:?} in:\n{report}");
    }
    assert!(!dir.path().join(".github").exists());
}

#[test]
fn an_answer_that_does_not_read_is_a_wrong_call_before_the_repository_is_read() {
    for (args, refusal) in [
        (
            &["--purpose", "one\ntwo"][..],
            "the purpose is one line, and this holds a line break",
        ),
        (
            &["--purpose", "a\ttab"],
            "the purpose is a line of text, and \"a\\ttab\" holds a control character",
        ),
        (
            &["--owner", "example"],
            "\"example\" is no owner: write @user or @organization/team",
        ),
        (
            &["--audience", "everyone"],
            "\"everyone\" is no audience: write public, internal or customer",
        ),
        (
            &["--license", "mit"],
            "\"mit\" is no licence init writes: write eupl-1.2, proprietary or open",
        ),
        (&["--preset", "Rust"], "preset name"),
        (
            &["--component", "crates/My_Tool"],
            "a component is named after its folder, and \"My_Tool\" cannot be its name",
        ),
        (
            &["--component", "."],
            "the repository itself is no component of it",
        ),
        (
            &["--component", "../x"],
            "\"../x\" holds the segment \"..\"",
        ),
        (
            &["--component", "crates/x", "--no-components"],
            "cannot be used with",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();

        let (report, code) = init(dir.path(), args);

        assert_eq!(code, 2, "{args:?}: {report}");
        assert!(
            report.contains(refusal),
            "{args:?}: {refusal:?} in:\n{report}"
        );
        assert_eq!(listing(dir.path()), Vec::<String>::new());
    }
}

#[test]
fn a_purpose_that_reads_as_markdown_is_written_as_text() {
    let dir = named(&[]);

    let (report, code) = init(
        dir.path(),
        &[
            "--visibility",
            "public",
            "--purpose",
            &format!("  {PURPOSE}  "),
        ],
    );

    assert_eq!(code, 0, "{report}");
    let readme = fs::read_to_string(dir.path().join("README.md")).unwrap();
    assert!(
        readme.contains(
            "\n\n\\# Reads \\*sensors\\* of a \\[workshop\\]\\(x\\.md) \\& \\<b\\>more\\<\\/b\\>\\: \
             \\`TODO\\: check\\` nebensound\\:allow\\(todo) https\\:\\/\\/example\\.org \
             me\\@example\\.org (www\\. now)\n\n"
        ),
        "{readme}"
    );
    git(dir.path(), &["add", "--all"]);
    let (checked, _) = call(&[
        "nebensound-repo",
        "-C",
        root(dir.path()),
        "check",
        "--visibility",
        "public",
    ]);
    // The markers of the pin, the licence and the owners are left; the
    // purpose holds none, and no allowance.
    assert!(
        checked.contains(" 0 gaps, 3 errors, 0 warnings"),
        "{checked}"
    );
    assert!(!checked.contains("at README.md"), "{checked}");
}

#[test]
fn the_punctuation_of_a_sentence_stays_as_it_is() {
    let dir = named(&[]);

    let (report, code) = init(
        dir.path(),
        &["--visibility", "public", "--purpose", SENTENCE],
    );

    assert_eq!(code, 0, "{report}");
    let readme = fs::read_to_string(dir.path().join("README.md")).unwrap();
    assert!(readme.contains(&format!("\n\n{SENTENCE}\n\n")), "{readme}");
}

#[test]
fn a_run_of_spaces_in_the_purpose_becomes_one() {
    let dir = named(&[]);

    let (report, code) = init(
        dir.path(),
        &[
            "--visibility",
            "public",
            "--purpose",
            "Tools for X.  Also   Y.",
        ],
    );

    assert_eq!(code, 0, "{report}");
    let readme = fs::read_to_string(dir.path().join("README.md")).unwrap();
    assert!(readme.contains("\n\nTools for X. Also Y.\n\n"), "{readme}");
    let Ok(Answer::Is(purpose)) = answers::purpose("a \u{a0}\u{a0} b") else {
        panic!("a purpose");
    };
    assert_eq!(purpose.to_string(), "a \u{a0}\u{a0} b");
}

#[test]
fn an_answer_that_does_not_read_is_asked_again() {
    let dir = named(&[]);

    let (outcome, shown) = asked(
        dir.path(),
        None,
        Answers::default(),
        "everyone\npublic\none\ttwo\nA tool.\nexample\n@example\nmit\n\n",
    );

    outcome.expect("init runs");
    for line in [
        "\"everyone\" is no audience: write public, internal or customer\n",
        "\"one\\ttwo\" holds a control character\n",
        "\"example\" is no owner: write @user or @organization/team\n",
        "\"mit\" is no licence init writes: write eupl-1.2, proprietary or open\n",
        "Which licence does LICENSE hold? (eupl-1.2, proprietary, open) [eupl-1.2]: ",
    ] {
        assert!(shown.contains(line), "{line:?} in:\n{shown}");
    }
    assert_eq!(
        fs::read_to_string(dir.path().join("LICENSE")).unwrap(),
        Licence::Eupl.text()
    );
    assert!(
        fs::read_to_string(dir.path().join(".github/CODEOWNERS"))
            .unwrap()
            .ends_with("\n* @example\n")
    );
}

#[test]
fn a_question_rejects_what_contradicts_the_repository_as_the_argument_does() {
    let dir = named(TWO_PRESETS);

    let (outcome, shown) = asked(
        dir.path(),
        Some(Visibility::Public),
        Answers::default(),
        "rust-library\nrust-service\nmaybe\nyes\ncrates/web\na b\ncrates/core\n",
    );

    outcome.expect("init runs");
    for line in [
        "the preset rust-library does not fit; what fits is rust-service, python-service\n",
        "Publish with the preset rust-service, to ghcr? (yes, no) [no]: ",
        "\"maybe\" is no yes or no\n",
        "crates/web is none of the packages init found: crates/cli, crates/core\n",
        "a is none of the packages init found",
    ] {
        assert!(shown.contains(line), "{line:?} in:\n{shown}");
    }
    let declaration = fs::read_to_string(dir.path().join(DECLARATION)).unwrap();
    assert!(
        declaration.contains("pipeline = \"rust-service\"\n"),
        "{declaration}"
    );
    assert!(declaration.contains("[component.core]"), "{declaration}");
    assert!(!declaration.contains("[component.cli]"), "{declaration}");
}

#[test]
fn a_question_is_asked_only_where_its_file_is_written_and_its_answer_open() {
    let dir = named(&[
        ("README.md", "# x\n\nA tool.\n"),
        (".nebensound/repo.toml", "[repo]\naudience = \"internal\"\n"),
    ]);

    let given = Answers {
        owners: Answer::Open,
        ..Answers::default()
    };
    let (outcome, shown) = asked(dir.path(), None, given, "\n");

    outcome.expect("init runs");
    // The audience the declaration in place names gives the default.
    assert_eq!(
        shown,
        "Which licence does LICENSE hold? (eupl-1.2, proprietary, open) [proprietary]: "
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("LICENSE")).unwrap(),
        Licence::Proprietary.text()
    );
}

#[test]
fn the_licence_has_no_default_while_the_audience_is_open() {
    for (declaration, input) in [
        (None, "\n\n\n\n"),
        (Some("[repo]\n"), "\n\n\n"),
        (Some("not toml ["), "\n\n\n"),
    ] {
        let dir = match declaration {
            Some(text) => named(&[(".nebensound/repo.toml", text)]),
            None => named(&[]),
        };

        let (outcome, shown) = asked(dir.path(), None, Answers::default(), input);

        outcome.expect("init runs");
        assert!(
            shown.ends_with(
                "Which licence does LICENSE hold? (eupl-1.2, proprietary, open; empty leaves a \
                 marker): "
            ),
            "{shown}"
        );
        assert!(
            fs::read_to_string(dir.path().join("LICENSE"))
                .unwrap()
                .contains(MARKER)
        );
    }
}

#[test]
fn open_leaves_the_licence_open_where_there_is_a_default() {
    let dir = named(&[]);

    let (outcome, _) = asked(
        dir.path(),
        Some(Visibility::Public),
        Answers::default(),
        "\n\nopen\n",
    );

    outcome.expect("init runs");
    assert!(
        fs::read_to_string(dir.path().join("LICENSE"))
            .unwrap()
            .contains(MARKER)
    );
}

#[test]
fn the_end_of_the_input_leaves_the_rest_unasked() {
    let dir = named(TWO_PRESETS);

    let (outcome, shown) = asked(
        dir.path(),
        Some(Visibility::Internal),
        Answers::default(),
        "customer\n",
    );

    let report = outcome.expect("init runs");
    assert!(
        shown.starts_with(
            "For whom is the repository meant? (internal, customer; empty leaves a marker): "
        ),
        "{shown}"
    );
    assert!(shown.ends_with('\n'), "{shown:?}");
    assert!(
        report.contains("audience customer: as answered"),
        "{report}"
    );
    let declaration = fs::read_to_string(dir.path().join(DECLARATION)).unwrap();
    assert!(
        declaration.contains("audience = \"customer\"\n"),
        "{declaration}"
    );
    // nebensound:allow(todo) the test holds the marker init writes
    assert!(declaration.contains("# TODO(init): keep the pipeline below"));
}

#[test]
fn the_input_can_end_at_every_question() {
    for (input, asked_last, questions) in [
        ("rust-service\n", "Publish with the preset rust-service", 2),
        ("\nno\n", "Which packages are components?", 3),
        ("\nno\n\nA tool.\n", "Who owns the repository?", 5),
        ("\nno\n\n\n@a\n", "Which licence does LICENSE hold?", 6),
    ] {
        let dir = named(TWO_PRESETS);

        let (outcome, shown) = asked(
            dir.path(),
            Some(Visibility::Public),
            Answers::default(),
            input,
        );

        outcome.expect("init runs");
        assert!(shown.contains(asked_last), "{input:?}: {shown}");
        assert_eq!(
            shown.matches("? (").count(),
            questions,
            "{input:?}: {shown}"
        );
    }
}

#[test]
fn a_question_reads_and_checks_as_its_argument_does() {
    let dir = named(TWO_PRESETS);

    let (outcome, shown) = asked(
        dir.path(),
        Some(Visibility::Private),
        Answers::default(),
        "public\n\nRust\n\nno\n../x\n\n",
    );

    outcome.expect("init runs");
    for line in [
        "the audience public does not fit a repository that is private on GitHub",
        "preset name",
        "\"../x\" holds the segment \"..\"",
    ] {
        assert!(shown.contains(line), "{line:?} in:\n{shown}");
    }
    let declaration = fs::read_to_string(dir.path().join(DECLARATION)).unwrap();
    // Each question answered empty: every marker stays.
    for marker in [
        // nebensound:allow(todo) the test holds the markers init writes
        "# TODO(init): write audience",
        // nebensound:allow(todo) the test holds the markers init writes
        "# TODO(init): keep the pipeline below",
        // nebensound:allow(todo) the test holds the markers init writes
        "# TODO(init): declare the Cargo packages",
    ] {
        assert!(
            declaration.contains(marker),
            "{marker:?} in:\n{declaration}"
        );
    }
}

#[test]
fn no_question_is_asked_for_a_licence_that_is_there() {
    let dir = named(&[("LICENSE", "All rights reserved.\n")]);

    let (outcome, shown) = asked(
        dir.path(),
        Some(Visibility::Public),
        Answers::default(),
        "\n\n",
    );

    outcome.expect("init runs");
    assert_eq!(shown.matches("? (").count(), 2, "{shown}");
    assert!(!shown.contains("licence"), "{shown}");
}

#[test]
fn an_input_that_cannot_be_read_ends_the_questions() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("gone"))
        }
    }
    impl BufRead for Broken {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            Err(std::io::Error::other("gone"))
        }
        fn consume(&mut self, _: usize) {}
    }
    let dir = named(&[]);
    let mut input = Broken;
    let mut output = Vec::new();
    let mut terminal = Terminal {
        input: &mut input,
        output: &mut output,
    };

    let outcome = init::run(
        &Repository::at(dir.path()),
        &central(),
        None,
        Answers::default(),
        Some(&mut terminal),
        "0.0.84",
    );

    assert!(!outcome.expect("init runs").failed);
    assert_eq!(String::from_utf8(output).unwrap().matches("? (").count(), 1);
}

#[test]
fn a_component_whose_folder_name_holds_a_dot_is_written_as_one_key() {
    let dir = named(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"libs/*\"]\n"),
        ("Cargo.lock", "version = 4\n"),
        ("libs/foo.rs/Cargo.toml", "[package]\nname = \"foo\"\n"),
        ("libs/foo.rs/src/lib.rs", "//! Foo.\n"),
    ]);

    let (report, code) = init(
        dir.path(),
        &["--visibility", "public", "--component", "libs/foo.rs"],
    );

    assert_eq!(code, 0, "{report}");
    let declaration = fs::read_to_string(dir.path().join(DECLARATION)).unwrap();
    let table: toml::Table = toml::from_str(&declaration).expect("the declaration reads");
    let component = &table["component"]["foo.rs"];
    assert_eq!(
        component["path"].as_str(),
        Some("libs/foo.rs"),
        "{declaration}"
    );
    assert!(component.get("pipeline").is_some(), "{declaration}");
    assert!(
        declaration.contains(" in [component.\"foo.rs\"] in place of this table.\n"),
        "{declaration}"
    );
    git(dir.path(), &["add", "--all"]);
    let (checked, _) = call(&["nebensound-repo", "-C", root(dir.path()), "check"]);
    assert!(!checked.contains("not readable"), "{checked}");
}

#[test]
fn a_package_folder_reaches_the_terminal_escaped() {
    let files = &[
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
        ("Cargo.lock", "version = 4\n"),
        ("crates/a/Cargo.toml", "[package]\nname = \"a\"\n"),
        ("crates/x\u{1b}[2J/Cargo.toml", "[package]\nname = \"x\"\n"),
    ];

    let dir = named(files);
    let (report, code) = init(dir.path(), &["--component", "crates/zz"]);
    assert_eq!(code, 2, "{report}");
    assert!(!report.contains('\u{1b}'), "{report:?}");
    assert!(report.contains("crates/a, crates/x\\u{1b}[2J"), "{report}");

    let dir = named(files);
    let (_, shown) = asked(dir.path(), None, Answers::default(), "\n");
    assert!(!shown.contains('\u{1b}'), "{shown:?}");
    assert!(
        shown.contains("(crates/a, crates/x\\u{1b}[2J, or none;"),
        "{shown}"
    );
}

#[test]
fn an_answer_that_is_no_utf8_text_is_asked_again() {
    let dir = named(&[]);
    let mut input: &[u8] = b"Gr\xfc\xdfe aus K\xf6ln\nA tool.\n@example\n\n";
    let mut output = Vec::new();
    let mut terminal = Terminal {
        input: &mut input,
        output: &mut output,
    };

    let outcome = init::run(
        &Repository::at(dir.path()),
        &central(),
        Some(Visibility::Public),
        Answers::default(),
        Some(&mut terminal),
        "0.0.84",
    );

    assert!(!outcome.expect("init runs").failed);
    let shown = String::from_utf8(output).unwrap();
    assert_eq!(
        shown.matches("What is the repository for").count(),
        2,
        "{shown}"
    );
    assert!(shown.contains("the answer is not UTF-8 text\n"), "{shown}");
    let readme = fs::read_to_string(dir.path().join("README.md")).unwrap();
    assert!(readme.contains("\n\nA tool.\n\n"), "{readme}");
    let owners = fs::read_to_string(dir.path().join(".github/CODEOWNERS")).unwrap();
    assert!(owners.contains("\n* @example\n"), "{owners}");
}

#[test]
fn a_component_takes_the_preset_its_manifest_fits_with_publish_false() {
    let dir = named(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
        ("Cargo.lock", "version = 4\n"),
        ("crates/web/Cargo.toml", "[package]\nname = \"web\"\n"),
        ("crates/web/src/main.rs", "fn main() {}\n"),
        ("crates/web/deploy/Dockerfile", "FROM scratch\n"),
        ("crates/broken/Cargo.toml", "[package\n"),
        ("crates/hub/Cargo.toml", "[workspace]\n"),
    ]);

    let (report, code) = init(
        dir.path(),
        &[
            "--visibility",
            "public",
            "--component",
            "crates/web",
            "--component",
            "crates/broken",
            "--component",
            "crates/hub",
        ],
    );

    assert_eq!(code, 0, "{report}");
    let declaration = fs::read_to_string(dir.path().join(DECLARATION)).unwrap();
    for line in [
        "\n[component.web]\npath = \"crates/web\"\n\n# The preset rust-service, written out \
         with publish = false: nothing is published\n",
        "# write pipeline = \"rust-service\" in [component.web] in place of this table.\n\
         [component.web.pipeline]\n",
        "\n[component.broken]\npath = \"crates/broken\"\n\n[component.hub]\n",
        "\n[component.hub]\npath = \"crates/hub\"\n# The preset rust-workspace: Cargo.toml in \
         crates/hub holds no package of its own.\npipeline = \"rust-workspace\"\n",
    ] {
        assert!(declaration.contains(line), "{line:?} in:\n{declaration}");
    }
    for line in [
        "publication of component web: none. The preset rust-service publishes to ghcr",
        "component broken: crates/broken, as answered, without a preset: \
         crates/broken/Cargo.toml does not read",
    ] {
        assert!(report.contains(line), "{line:?} in:\n{report}");
    }
}

#[test]
fn publishing_writes_the_preset_by_its_name() {
    let dir = named(&[
        ("Cargo.toml", "[package]\nname = \"tool\"\n"),
        ("Cargo.lock", "version = 4\n"),
        ("src/main.rs", "fn main() {}\n"),
    ]);

    let (report, code) = init(dir.path(), &["--visibility", "public", "--publish"]);

    assert_eq!(code, 0, "{report}");
    let declaration = fs::read_to_string(dir.path().join(DECLARATION)).unwrap();
    assert!(
        declaration.contains(
            "# The preset rust-binary: Cargo.toml at the root holds a package with a binary. It \
             publishes to release-assets.\npipeline = \"rust-binary\"\n"
        ),
        "{declaration}"
    );
    assert!(
        report.contains(
            "publication: to release-assets, as answered, as the preset rust-binary publishes"
        ),
        "{report}"
    );
}

#[test]
fn no_components_is_said_only_where_there_are_packages() {
    let dir = named(&[]);

    let (report, code) = init(dir.path(), &["--no-components", "--visibility", "public"]);

    assert_eq!(code, 0, "{report}");
    assert!(!report.contains("components"), "{report}");
}

#[test]
fn each_answer_reads_as_its_parser_says() {
    assert_eq!(answers::audience(" "), Ok(Answer::Open));
    assert_eq!(
        answers::audience("internal\n"),
        Ok(Answer::Is(Audience::Internal))
    );
    assert_eq!(answers::purpose(""), Ok(Answer::Open));
    assert_eq!(answers::owners(" "), Ok(Answer::Open));
    assert_eq!(answers::licence(""), Ok(Answer::Open));
    assert_eq!(answers::preset(""), Ok(Answer::Open));
    assert_eq!(answers::publish(""), Ok(Answer::Open));
    assert_eq!(answers::publish("N"), Ok(Answer::Is(false)));
    assert_eq!(answers::components(""), Ok(Answer::Open));
    assert_eq!(answers::components("none"), Ok(Answer::Is(Vec::new())));
    for owner in ["@a", "@a-b/c_d", "@A1/Team-2"] {
        assert!(answers::owners(owner).is_ok(), "{owner}");
    }
    for owner in [
        "a",
        "@",
        "@-a",
        "@a-",
        "@a--b",
        "@a/",
        "@a/-b",
        "@a/b c",
        "@a/b/c",
        &format!("@{}", "a".repeat(40)),
        "@a.b",
    ] {
        assert!(answers::owners(owner).is_err(), "{owner}");
    }
    let owners = |text: &str| answers::owners(text).expect("owners");
    assert_eq!(
        Answer::joined(vec![
            Answer::Open,
            owners("@a"),
            Answer::Unasked,
            owners("@b @c"),
        ]),
        owners("@a @b @c")
    );
    for (parts, joined) in [
        (vec![Answer::Unasked, Answer::Open], Answer::Open),
        (vec![Answer::Open, Answer::Unasked], Answer::Open),
        (Vec::new(), Answer::Unasked),
    ] {
        assert_eq!(Answer::joined(parts), joined);
    }
    assert_eq!(Licence::Eupl.to_string(), "eupl-1.2");
    assert_eq!(
        Licence::default_for(Audience::Customer),
        Licence::Proprietary
    );
    let Ok(Answer::Is(purpose)) = answers::purpose("a.b") else {
        panic!("a purpose");
    };
    assert_eq!(purpose.markdown(), "a\\.b");
    assert_eq!(purpose.to_string(), "a.b");
    for (text, markdown) in [
        ("End.", "End."),
        ("End?!", "End?!"),
        ("x.) y", "x.) y"),
        ("x.)y", "x\\.\\)y"),
        ("1. x", "1\\. x"),
        (". x", "\\. x"),
        ("www. x", "www\\. x"),
        ("Awww.", "Awww\\."),
        ("x (y", "x (y"),
        ("(y", "\\(y"),
        ("x ( y", "x \\( y"),
        ("x(y", "x\\(y"),
        ("a-b, c; d's", "a-b, c; d's"),
        ("-a ,b", "\\-a \\,b"),
        ("Grüße.", "Grüße."),
    ] {
        let Ok(Answer::Is(purpose)) = answers::purpose(text) else {
            panic!("a purpose");
        };
        assert_eq!(purpose.markdown(), markdown, "{text}");
    }
    assert_eq!(answers::once(vec![1, 2, 1, 3, 2]), vec![1, 2, 3]);
    let Ok(Component { path, name }) = answers::component("crates/x/") else {
        panic!("a component");
    };
    assert_eq!(
        (path.to_string(), name.as_str()),
        ("crates/x".to_owned(), "x")
    );
}
