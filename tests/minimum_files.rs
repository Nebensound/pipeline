//! The minimum files `init` writes, with every marker answered, are the files
//! of the Markdown check's case `what-init-writes`.
//!
//! The case runs the Markdown check on its README and `AGENTS.md` with the
//! real programs, through the xtask, with Prettier's options taken from the
//! `.editorconfig` beside them. This test holds the case to what `init`
//! writes, so that what the case shows holds for `init`: its README carries
//! a purpose that Markdown would read as something else, were it not escaped.
//!
//! It reads the case, a folder outside the package: in the crate
//! `cargo package` builds, it is not there to be read, so the package leaves
//! this file out (see its `Cargo.toml`).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;
use std::path::Path;

use nebensound_repo::conformance::MINIMUM_FILES;
use support::{call, git, repository};

/// The case, below the root of the repository.
const CASE: &str = "cases/check/markdown/pass/what-init-writes";

/// The purpose the case answers, with what Markdown, Prettier and the marker
/// search would read as their own.
// nebensound:allow(todo) a purpose that holds a marker, which init writes escaped as text
const PURPOSE: &str = "# Reads *sensors* of a [workshop](x.md) & <b>more</b>: TODO: check, \
                       https://example.org or me@example.org.";

#[test]
fn the_case_holds_what_init_writes_with_each_marker_answered() {
    let case = Path::new(env!("CARGO_MANIFEST_DIR")).join(CASE);
    let dir = repository(&[]);
    git(
        dir.path(),
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/example.git",
        ],
    );

    let (report, code) = call(&[
        "nebensound-repo",
        "-C",
        dir.path().to_str().expect("a path in UTF-8"),
        "init",
        "--visibility",
        "public",
        "--purpose",
        PURPOSE,
        "--owner",
        "@example/maintainers",
        "--license",
        "proprietary",
    ]);

    assert_eq!(code, 0, "{report}");
    for minimum in MINIMUM_FILES {
        let written = fs::read_to_string(dir.path().join(minimum.written))
            .unwrap_or_else(|error| panic!("{}: {error}", minimum.written));
        let held = fs::read_to_string(case.join(minimum.written))
            .unwrap_or_else(|error| panic!("{}: {error}", minimum.written));
        assert_eq!(written, held, "{}", minimum.written);
    }
}
