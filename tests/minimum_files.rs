//! The minimum files `init` writes are the files of the Markdown check's case
//! `what-init-writes`, but for each line with a marker, which the case
//! answers.
//!
//! The case runs the Markdown check on its README and `AGENTS.md` with the
//! real programs, through the xtask, with Prettier's options taken from the
//! `.editorconfig` beside them. This test holds the case to the templates, so
//! that what the case shows holds for what `init` writes.
//!
//! It reads the case, a folder outside the package: in the crate
//! `cargo package` builds, it is not there to be read, so the package leaves
//! this file out (see its `Cargo.toml`).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;
use std::path::Path;

use nebensound_repo::conformance::MINIMUM_FILES;
use nebensound_repo::init::{MARKER, minimum_file};

/// The case, below the root of the repository.
const CASE: &str = "cases/check/markdown/pass/what-init-writes";

/// The name of the repository the case stands for.
const NAME: &str = "example";

#[test]
fn the_case_holds_what_init_writes_with_each_marker_answered() {
    let case = Path::new(env!("CARGO_MANIFEST_DIR")).join(CASE);
    let central = support::central();
    let mut answered = Vec::new();

    for minimum in MINIMUM_FILES {
        let written = minimum_file(minimum.template, NAME, "LICENSE", central.guidelines());
        let held = fs::read_to_string(case.join(minimum.written))
            .unwrap_or_else(|error| panic!("{}: {error}", minimum.written));
        let written_lines: Vec<&str> = written.split('\n').collect();
        let held_lines: Vec<&str> = held.split('\n').collect();

        assert_eq!(
            written_lines.len(),
            held_lines.len(),
            "{}:\n{written}\n{held}",
            minimum.written
        );
        for (number, (written, held)) in written_lines.iter().zip(&held_lines).enumerate() {
            if written.contains(MARKER) {
                assert!(
                    !held.trim().is_empty() && !held.contains("TODO"),
                    "{}:{}: {held:?} answers no marker",
                    minimum.written,
                    number + 1
                );
                answered.push(minimum.written);
            } else {
                assert_eq!(written, held, "{}:{}", minimum.written, number + 1);
            }
        }
    }
    assert_eq!(answered, ["README.md", "LICENSE", ".github/CODEOWNERS"]);
}
