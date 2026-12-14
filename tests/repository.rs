//! How the tool gets at the tree and the declaration — and what it says when
//! that does not work.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;

use nebensound_repo::path::RelativePath;
use nebensound_repo::repository::{Repository, central, central_from};
use support::{Git, QUIET, directory, repository};

#[test]
fn the_built_in_central_data_reads() {
    assert!(central().is_ok());
}

#[test]
fn broken_central_data_says_so() {
    let error = central_from("this is not a register", "[repo]\naudience = \"public\"\n")
        .expect_err("not readable");

    assert!(error.to_string().contains("built-in register"), "{error}");
}

#[test]
fn without_a_git_program_it_says_so() {
    let dir = repository(&[(".nebensound/repo.toml", QUIET)]);
    let error = Repository::at(dir.path())
        .with_git("git-that-is-not-installed-here")
        .tree()
        .expect_err("there is no such program");

    assert!(error.to_string().contains("git does not list"), "{error}");
}

#[test]
fn an_entry_that_is_not_a_path_is_reported() {
    let error = Repository::at(".")
        .tree_of(b"100644 4b82 0\tgood.md\x00100644 4b82 0\t/absolute\0", b"")
        .expect_err("an absolute path is not one inside the repository");

    assert!(error.to_string().contains("/absolute"), "{error}");
}

#[test]
fn a_listing_becomes_a_tree() {
    let tree = Repository::at(".")
        .tree_of(
            b"100644 4b82 0\tREADME.md\x00100644 4b82 0\tdoc/a.md\0",
            b"",
        )
        .expect("both are paths");

    assert_eq!(tree.files().count(), 2);
}

/// A path as the tree holds it.
fn path(value: &str) -> RelativePath {
    RelativePath::new(value).expect("a path")
}

#[test]
fn a_file_that_holds_the_empty_blob_is_empty() {
    // The empty blob under SHA-1 and under SHA-256; anything else holds
    // content. A file in conflict is listed once for each side, and is empty
    // only when every side is. An entry added with `git add -N` holds the
    // empty blob as a placeholder only, and is not empty.
    let tree = Repository::at(".")
        .tree_of(
            b"100644 e69de29bb2d1d6434b8b29ae775ad8c2e48c5391 0\ta/.gitkeep\0\
              100644 473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813 0\tb/.gitkeep\0\
              100644 4b825dc642cb6eb9a060e54bf8d69288fbee4904 0\tc/.gitkeep\0\
              100644 e69de29bb2d1d6434b8b29ae775ad8c2e48c5391 2\td/.gitkeep\0\
              100644 4b825dc642cb6eb9a060e54bf8d69288fbee4904 3\td/.gitkeep\0\
              100644 e69de29bb2d1d6434b8b29ae775ad8c2e48c5391 0\te/.gitkeep\0",
            b"e/.gitkeep\0",
        )
        .expect("all of them are paths");

    assert_eq!(tree.files().count(), 5);
    assert!(tree.is_empty_file(&path("a/.gitkeep")));
    assert!(tree.is_empty_file(&path("b/.gitkeep")));
    assert!(!tree.is_empty_file(&path("c/.gitkeep")));
    assert!(!tree.is_empty_file(&path("d/.gitkeep")));
    assert!(!tree.is_empty_file(&path("e/.gitkeep")));
}

#[test]
fn a_file_added_with_intent_does_not_count_as_empty() {
    // `git add -N` lists the file with the empty blob, whatever it holds.
    let dir = repository(&[
        (".nebensound/repo.toml", QUIET),
        ("kept/.gitkeep", ""),
        ("sub/README.md", "# x\n"),
    ]);
    fs::write(dir.path().join("sub/.gitkeep"), "content\n").expect("a file in the fixture");
    support::git(dir.path(), &["add", "--intent-to-add", "sub/.gitkeep"]);

    let tree = Repository::at(dir.path()).tree().expect("a repository");
    assert!(tree.is_empty_file(&path("kept/.gitkeep")));
    assert!(!tree.is_empty_file(&path("sub/.gitkeep")));

    // Below the root of a larger repository, the paths stay relative to it.
    let tree = Repository::at(dir.path().join("sub"))
        .tree()
        .expect("a folder of a repository");
    assert!(!tree.is_empty_file(&path(".gitkeep")));
}

#[test]
fn an_entry_without_its_object_is_reported() {
    for listing in [&b"README.md\0"[..], &b"100644\tREADME.md\0"[..]] {
        let error = Repository::at(".")
            .tree_of(listing, b"")
            .expect_err("the entry names no object");

        assert!(
            error
                .to_string()
                .contains("is not an entry of `git ls-files --stage`"),
            "{error}"
        );
    }
}

#[test]
fn an_entry_that_is_not_text_is_reported() {
    // git hands out the path as it stands on disk. Replacing what is not UTF-8
    // would rename the file quietly, and two different names could collapse
    // into one.
    let error = Repository::at(".")
        .tree_of(
            b"100644 4b82 0\tgood.md\x00100644 4b82 0\tbad\xff.md\0",
            b"",
        )
        .expect_err("that is not text");

    assert!(error.to_string().contains("not UTF-8"), "{error}");
}

#[test]
fn a_declaration_that_is_not_a_regular_file() {
    let dir = directory(&[("README.md", "# x\n")]);
    fs::create_dir_all(dir.path().join(".nebensound/repo.toml")).expect("a folder");

    let error = Repository::at(dir.path())
        .declaration()
        .expect_err("a folder is not a declaration");

    assert!(error.to_string().contains("no regular file"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_declaration_that_points_somewhere_else_is_refused() {
    // A pull request could aim the declaration out of the checkout, or at a
    // device that never ends. What is read is what stands in the repository.
    let dir = directory(&[("elsewhere.toml", "[repo]\naudience = \"public\"\n")]);
    fs::create_dir_all(dir.path().join(".nebensound")).expect("a folder");
    std::os::unix::fs::symlink(
        "../elsewhere.toml",
        dir.path().join(".nebensound/repo.toml"),
    )
    .expect("a link");

    let error = Repository::at(dir.path())
        .declaration()
        .expect_err("a link is not a declaration");

    assert!(
        error
            .to_string()
            .contains("is a symbolic link or lies behind one"),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn a_declaration_in_a_linked_folder_is_refused() {
    // A link before the file aims the read just as far out of the checkout
    // as one at the file itself.
    let outside = directory(&[("repo.toml", QUIET)]);
    let dir = directory(&[("README.md", "# x\n")]);
    std::os::unix::fs::symlink(outside.path(), dir.path().join(".nebensound")).expect("a link");

    let error = Repository::at(dir.path())
        .declaration()
        .expect_err("a linked folder holds no declaration of this repository");

    assert!(
        error
            .to_string()
            .contains("is a symbolic link or lies behind one"),
        "{error}"
    );
}

#[test]
fn a_declaration_below_something_that_is_not_a_folder() {
    let dir = directory(&[(".nebensound", "this is a file\n")]);

    let error = Repository::at(dir.path())
        .declaration()
        .expect_err(".nebensound is not a folder here");

    assert!(error.to_string().contains("not readable"), "{error}");
}

#[test]
fn a_declaration_that_does_not_match_the_shape() {
    let dir = directory(&[(
        ".nebensound/repo.toml",
        "[repo]\naudience = \"public\"\nversioning = \"yearly\"\n",
    )]);

    let error = Repository::at(dir.path())
        .declaration()
        .expect_err("that is not a value for versioning");

    assert!(
        error.to_string().contains(".nebensound/repo.toml"),
        "{error}"
    );
}

#[test]
fn a_repository_knows_where_it_lies() {
    let dir = directory(&[]);

    assert_eq!(Repository::at(dir.path()).root(), dir.path());
}

#[test]
fn without_a_git_program_there_is_no_history_either() {
    let git = Git::new();
    git.write(&[(".nebensound/repo.toml", QUIET)])
        .commit("chore: start");

    let error = Repository::at(git.path())
        .with_git("git-that-is-not-installed-here")
        .history()
        .expect_err("there is no such program");

    assert!(error.to_string().contains("git does not list"), "{error}");
}

#[test]
fn the_commit_at_hand_is_known_with_the_time_it_was_committed() {
    let git = Git::new();
    git.write(&[(".nebensound/repo.toml", QUIET)]);
    let commit = git.commit("chore: start");
    let repository = Repository::at(git.path());

    assert_eq!(repository.head().expect("a commit"), commit);
    // The fixture commits at 2026-01-01T00:00:00Z.
    assert_eq!(repository.committed().expect("a commit"), 1_767_225_600);

    let error = Repository::at(git.path())
        .with_git("git-that-is-not-installed-here")
        .committed()
        .expect_err("there is no such program");
    assert!(error.to_string().contains("git does not list"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_time_git_does_not_print_as_a_number_is_reported() {
    let git = Git::new();
    git.write(&[(".nebensound/repo.toml", QUIET)]);
    git.commit("chore: start");
    let tools = tempfile::tempdir().expect("a directory");
    let path = tools.path().join("git-answering-soon");
    support::program::executable(
        &path,
        "#!/bin/sh\nfor argument in \"$@\"; do\n  if [ \"$argument\" = '--format=%ct' ]; then\n    \
         echo soon\n    exit 0\n  fi\ndone\nexec git \"$@\"\n",
    );

    let error = Repository::at(git.path())
        .with_git(&path)
        .committed()
        .expect_err("soon is no time");
    assert!(
        error
            .to_string()
            .contains("\"soon\" is not the time of a commit"),
        "{error}"
    );
}

/// A git that refuses every call naming `word` and passes every other one on.
#[cfg(unix)]
fn refusing(dir: &std::path::Path, word: &str) -> std::path::PathBuf {
    let path = dir.join(format!("git-refusing-{}", word.len()));
    support::program::executable(
        &path,
        format!(
            "#!/bin/sh\nfor argument in \"$@\"; do\n  if [ \"$argument\" = '{word}' ]; then\n    \
             echo 'refused {word}' >&2\n    exit 3\n  fi\ndone\nexec git \"$@\"\n"
        ),
    );
    path
}

#[cfg(unix)]
#[test]
fn a_git_that_does_not_answer_about_the_history_is_reported() {
    let git = Git::new();
    git.write(&[(".nebensound/repo.toml", QUIET), ("README.md", "# x\n")]);
    let first = git.commit("chore: start");
    git.tag("v0.0.1", &first);
    let tools = tempfile::tempdir().expect("a directory");

    for word in [
        "--is-shallow-repository",
        "for-each-ref",
        "rev-list",
        "log",
        "ls-tree",
        "cat-file",
    ] {
        let error = Repository::at(git.path())
            .with_git(refusing(tools.path(), word))
            .history()
            .expect_err(word);
        assert!(
            error.to_string().contains(&format!("refused {word}")),
            "{word}: {error}"
        );
    }

    let error = Repository::at(git.path())
        .with_git(refusing(tools.path(), "log"))
        .analyse(&central().expect("what is compiled into the tool"))
        .expect_err("the history is part of phase 0");
    assert!(error.to_string().contains("refused log"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_git_that_does_not_hand_out_the_manifests_of_the_history_is_reported() {
    // The manifests are read only for a commit that changes a Cargo
    // manifest or lockfile, all in one call.
    let git = Git::new();
    git.write(&[
        (".nebensound/repo.toml", QUIET),
        ("Cargo.toml", "[workspace]\n"),
    ]);
    git.commit("chore: start");
    let tools = tempfile::tempdir().expect("a directory");

    let error = Repository::at(git.path())
        .with_git(refusing(tools.path(), "--batch"))
        .history()
        .expect_err("the manifests are part of the history");
    assert!(error.to_string().contains("refused --batch"), "{error}");

    let history = Repository::at(git.path()).history().expect("git answers");
    assert_eq!(
        history.line[0].manifests.keys().collect::<Vec<_>>(),
        ["Cargo.toml"]
    );
    assert_eq!(
        history.manifests.values().collect::<Vec<_>>(),
        ["[workspace]\n"]
    );
}

/// A git that answers `cat-file --batch` with this line for every object it
/// is asked for (`$object` names the object), and is git for anything else.
#[cfg(unix)]
fn batch_answering(dir: &std::path::Path, name: &str, answer: &str) -> std::path::PathBuf {
    let path = dir.join(format!("git-batch-{name}"));
    support::program::executable(
        &path,
        format!(
            "#!/bin/sh\nfor argument in \"$@\"; do\n  if [ \"$argument\" = '--batch' ]; then\n    \
             while read -r object; do\n      {answer}\n    done\n    exit 0\n  fi\ndone\nexec git \"$@\"\n"
        ),
    );
    path
}

#[cfg(unix)]
#[test]
fn a_manifest_git_does_not_hand_out_whole_stops_the_reading_of_the_history() {
    // No empty manifest stands in for one that is missing or cut short: it
    // would quietly decide which units a commit touches.
    let git = Git::new();
    git.write(&[
        (".nebensound/repo.toml", QUIET),
        ("Cargo.toml", "[workspace]\n"),
    ]);
    git.commit("chore: start");
    let tools = tempfile::tempdir().expect("a directory");

    for (name, answer, expected) in [
        (
            "missing",
            "echo \"$object missing\"",
            "missing\" for the object",
        ),
        (
            "other",
            "echo \"0123 blob 3\"; echo abc",
            "\"0123 blob 3\" for the object",
        ),
        (
            "short",
            "echo \"$object blob 999\"; echo short",
            "ends before its 999 bytes",
        ),
    ] {
        let error = Repository::at(git.path())
            .with_git(batch_answering(tools.path(), name, answer))
            .history()
            .expect_err(name);
        let message = error.to_string();
        assert!(
            message.contains("did not hand out a Cargo manifest of the history"),
            "{name}: {message}"
        );
        assert!(message.contains(expected), "{name}: {message}");
    }
}

#[cfg(unix)]
#[test]
fn a_git_that_does_not_name_the_files_added_with_intent_is_reported() {
    let dir = repository(&[(".nebensound/repo.toml", QUIET)]);
    let tools = tempfile::tempdir().expect("a directory");

    let error = Repository::at(dir.path())
        .with_git(refusing(tools.path(), "--diff-filter=A"))
        .tree()
        .expect_err("the files added with intent are part of the tree");

    assert!(
        error.to_string().contains("refused --diff-filter=A"),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn a_git_that_does_not_answer_about_origin_is_reported() {
    let dir = repository(&[(".nebensound/repo.toml", QUIET)]);
    let tools = tempfile::tempdir().expect("a directory");

    for word in ["remote.origin.url", "refs/remotes/origin/HEAD"] {
        let error = Repository::at(dir.path())
            .with_git(refusing(tools.path(), word))
            .identity(None, None)
            .expect_err(word);
        assert!(
            error.to_string().contains(&format!("refused {word}")),
            "{word}: {error}"
        );
    }

    let error = Repository::at(dir.path())
        .with_git("git-that-is-not-installed-here")
        .identity(None, Some("main"))
        .expect_err("there is no such program");
    assert!(error.to_string().contains("git does not list"), "{error}");

    // What the call names is not asked of Git.
    let identity = Repository::at(dir.path())
        .with_git("git-that-is-not-installed-here")
        .identity(Some("pipeline"), Some("main"))
        .expect("nothing is asked");
    assert_eq!(
        identity.name,
        nebensound_repo::conformance::Told::Known("pipeline".to_owned())
    );
}

#[cfg(unix)]
#[test]
fn a_schema_entry_whose_schema_lies_behind_a_link_fails_phase_0() {
    // The check follows no link, so phase 0 names an entry that would make it
    // read a schema through one: a link that is the file, and a folder on the
    // way that a step turned into a link after Git listed the file in it.
    let dir = repository(&[
        (
            ".nebensound/repo.toml",
            "[repo]\naudience = \"public\"\npipeline = \"none\"\n\n\
             [[schema]]\npath = \"rules\"\nschema = \"real/rule.json\"\n\n\
             [[schema]]\npath = \"rules\"\nschema = \"linked/rule.json\"\n\n\
             [[schema]]\npath = \"rules\"\nschema = \"link.json\"\n",
        ),
        ("rules/a.json", "{}\n"),
        ("real/rule.json", "{}\n"),
        ("linked/rule.json", "{}\n"),
    ]);
    std::os::unix::fs::symlink("real/rule.json", dir.path().join("link.json")).expect("a link");
    support::git(dir.path(), &["add", "link.json"]);
    fs::remove_dir_all(dir.path().join("linked")).expect("the folder goes");
    std::os::unix::fs::symlink("real", dir.path().join("linked")).expect("a link");

    let analysis = Repository::at(dir.path())
        .analyse_files(&central().expect("the central data"))
        .expect("the repository reads");
    let found: Vec<String> = analysis
        .findings()
        .into_iter()
        .filter(|finding| finding.rule.code() == "missing-schema")
        .map(ToString::to_string)
        .collect();
    let through = |schema: &str, link: &str| {
        format!(
            "error[missing-schema]: the [[schema]] entry with the path rules and the schema \
             {schema} names a schema that goes through the link {link}, and links are not \
             followed, so no file can be held against it; name the file the link points to"
        )
    };
    assert_eq!(
        found,
        [
            through("link.json", "link.json"),
            through("linked/rule.json", "linked")
        ]
    );
}

/// The one place every reading of a file of the repository goes through: it
/// opens a regular file, and refuses a link, a path behind one, and a folder,
/// naming the first part that is a link.
#[cfg(unix)]
#[test]
fn a_file_is_read_only_as_it_stands_in_the_repository() {
    use nebensound_repo::repository::{NotRead, open_plain, plain_file, read_plain};

    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret"), "outside\n").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("plain.txt"), "inside\n").unwrap();
    fs::create_dir(root.join("folder")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("secret"), root.join("file")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("linked")).unwrap();

    assert_eq!(read_plain(root, "plain.txt").unwrap(), b"inside\n");
    assert!(open_plain(root, "plain.txt").is_ok());
    for (path, link) in [("file", "file"), ("linked/secret", "linked")] {
        for refused in [
            plain_file(root, path).map(|_| ()),
            read_plain(root, path).map(|_| ()),
            open_plain(root, path).map(|_| ()),
        ] {
            let Err(NotRead::Link(found)) = refused else {
                panic!("{path} is read through a link");
            };
            assert_eq!(found, link);
        }
    }
    let folder = open_plain(root, "folder").unwrap_err();
    assert!(matches!(folder, NotRead::NotRegular), "{folder}");
    assert!(folder.refused());
    let missing = open_plain(root, "missing").unwrap_err();
    assert!(!missing.refused(), "{missing}");
    assert_eq!(missing.into_io().kind(), std::io::ErrorKind::NotFound);
}
