//! `docs/register.md` is the page `nebensound-repo register` prints.
//!
//! The page is compared as text: it is printed the way Prettier writes it, so
//! the committed copy and the printed one are the same bytes. The page says how
//! to write it again.
//!
//! It reads a file outside the package: in the crate `cargo package` builds,
//! the page is not there to be read, so the package leaves this file out (see
//! its `Cargo.toml`).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;
use std::path::Path;

use nebensound_repo::output::Output;
use nebensound_repo::register::{BUILTIN_DEFAULTS, BUILTIN_REGISTER};
use support::call;

const COMMITTED: &str = "docs/register.md";

/// One call against a given register and given defaults.
fn call_against(register: &str, defaults: &str) -> (String, u8) {
    let mut out = Vec::new();
    let code = nebensound_repo::run_against(
        ["nebensound-repo", "register"],
        register,
        defaults,
        Output::Elsewhere,
        &mut out,
    );
    (String::from_utf8(out).expect("the output is UTF-8"), code)
}

#[test]
fn the_committed_page_is_the_generated_one() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(COMMITTED);
    let committed = fs::read_to_string(&path).expect("the committed page can be read");

    let (text, code) = call(&["nebensound-repo", "register"]);

    assert_eq!(code, 0, "{text}");
    assert!(
        text == committed,
        "{COMMITTED} is not the page the register prints; write it again from the repository root \
         with `cargo run --quiet -- register > docs/register.md`"
    );
}

#[test]
fn the_page_reads_no_repository() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let nowhere = dir.path().join("nothing here");
    let nowhere = nowhere.to_str().expect("a path in UTF-8");

    let (text, code) = call(&["nebensound-repo", "-C", nowhere, "register"]);

    assert_eq!(code, 0, "{text}");
    assert!(text.starts_with("# Register\n"), "{text}");
}

/// Every table row of the page, its cells without the padding.
fn rows(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .filter(|line| line.starts_with('|'))
        .map(|line| {
            line.trim_matches('|')
                .split(" | ")
                .map(|cell| cell.trim().to_owned())
                .collect()
        })
        .collect()
}

#[test]
fn the_page_names_what_the_register_says() {
    let (text, _) = call(&["nebensound-repo", "register"]);
    let rows = rows(&text);

    for expected in [
        &["Checks", "`markdown`, `yaml`, `json`, `toml`, `dotenv`"][..],
        &[
            "`dotenv`",
            "none",
            "`.env.example`, `.env.sample`, `.env.template`",
            "none",
            "none",
            "`reading`",
        ],
        &[
            "`.env`",
            "`dotenv`",
            "an environment file is not committed: it holds the settings and credentials of one \
             computer. Name its variables, without real values, in an example beside it, \
             .env.example, which the dotenv check covers",
        ],
        &[
            "`rust-library-public`",
            "`cargo`",
            "`rust`",
            "`cargo-package`",
            "`crates.io`",
            "`cargo`",
        ],
        &["`none`", "none", "none", "none", "nothing", "none"],
        &[
            "`prettier`",
            "`3.9.6`",
            "`node`, `14.0.0` or later",
            "one package for every platform",
        ],
        &[
            "`hadolint`",
            "`2.15.1`",
            "none",
            "`linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`",
        ],
        &[
            "`python`",
            "Python",
            "`3.14.10`",
            "`pip`",
            "`linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`, \
             `windows-aarch64`",
        ],
        &[
            "`docker`",
            "`container`",
            "none",
            "`deploy/Dockerfile`",
            "`trivy`",
            "`buildkit`",
            "none",
            "no",
        ],
        &[
            "`buildkit`",
            "`moby/buildkit`",
            "`v0.34.2`",
            "`sha256:c5f8862f52499773af85bc07695b2379ef08e8002352b0df2c4864c91d78dabe`",
        ],
        &[
            "`cargo-package`",
            "`crate`",
            "`cargo`",
            "none",
            "none",
            "none",
            "none",
            "no",
        ],
        &["`crates.io`", "`crate`", "`rust`", "yes"],
        &["`private-registry`", "`crate`", "none", "yes"],
        &["`ghcr`", "`container`", "none", "no"],
        &[
            "`cargo`",
            "the package version in the unit's Cargo.toml, written through Cargo",
        ],
        &["`github-actions`", "`github-actions`", "none", "none"],
        &[
            "`cargo`",
            "`cargo`",
            "`Cargo.lock`",
            "`Cargo.lock` of a `Cargo.toml`, in the root of the Cargo workspace",
        ],
        &["`**/LICENSE`", "legal text, taken over unchanged"],
    ] {
        assert!(
            rows.iter().any(|row| row == expected),
            "no row {expected:?}:\n{text}"
        );
    }
}

#[test]
fn the_page_says_which_builds_are_signed() {
    let (text, _) = call(&["nebensound-repo", "register"]);

    assert!(
        rows(&text).iter().any(|row| row
            == &[
                "`node-red`",
                "`flows`",
                "none",
                "none",
                "none",
                "none",
                "none",
                "yes",
            ]),
        "{text}"
    );
}

#[test]
fn the_page_shows_every_licence_allowed_with_its_reason() {
    let (text, _) = call(&["nebensound-repo", "register"]);
    let rows = rows(&text);
    let central = nebensound_repo::Central::builtin().expect("what is compiled in");
    let policy = central.rust_dependencies();

    assert!(!policy.licenses.is_empty());
    assert!(!policy.internal_licenses.is_empty());
    for license in policy.licenses.iter().chain(&policy.internal_licenses) {
        let expected = [format!("`{}`", license.name), license.reason.to_string()];
        assert!(
            rows.iter().any(|row| row == &expected),
            "no row {expected:?}:\n{text}"
        );
    }
    // The base stands before the addition for internal, each in a table of
    // its own after the sentence that introduces it.
    let base = text.find("Each\nlicence of the base stands").unwrap();
    let addition = text.find("Each licence of\nthe addition stands").unwrap();
    let mpl = text.find("| `MPL-2.0` ").unwrap();
    let mit = text.find("| `MIT` ").unwrap();
    assert!(base < mit && mit < addition && addition < mpl, "{text}");
}

#[test]
fn every_table_is_aligned_the_way_prettier_aligns_it() {
    let (text, _) = call(&["nebensound-repo", "register"]);

    let mut table: Vec<&str> = Vec::new();
    for line in text.lines().chain([""]) {
        if line.starts_with('|') {
            table.push(line);
            continue;
        }
        if let Some(first) = table.first() {
            let width = first.chars().count();
            for row in &table {
                assert_eq!(row.chars().count(), width, "{row:?} is out of line");
            }
            assert!(
                table[1].chars().all(|c| matches!(c, '|' | '-' | ' ')),
                "{:?} is no rule",
                table[1]
            );
        }
        table.clear();
    }
}

#[test]
fn a_bar_in_a_cell_does_not_end_it() {
    let register = BUILTIN_REGISTER.replace(
        "written through Cargo",
        "written through Cargo | not by hand",
    );

    let (text, code) = call_against(&register, BUILTIN_DEFAULTS);

    assert_eq!(code, 0, "{text}");
    // The cell ends after the escaped bar, padded to the width of its column.
    assert!(
        text.lines().any(|line| line
            .trim_end_matches('|')
            .trim_end()
            .ends_with("written through Cargo \\| not by hand")),
        "{text}"
    );
}

#[test]
fn broken_built_in_data_says_so() {
    let (text, code) = call_against("this is not a register", "[repo]\n");

    assert_eq!(code, 1, "{text}");
    assert!(text.contains("built-in register"), "{text}");
    assert!(!text.contains("# Register"), "{text}");
}

#[test]
fn the_call_says_what_it_prints() {
    let (text, code) = call(&["nebensound-repo", "register", "--help"]);

    assert_eq!(code, 0, "{text}");
    assert!(text.contains("docs/register.md"), "{text}");
}

#[test]
fn the_page_names_the_side_of_every_check() {
    let (text, _) = call(&["nebensound-repo", "register"]);
    let rows = rows(&text);

    for expected in [
        &[
            "`dockerfile`",
            "`.dockerfile`",
            "`Dockerfile`, `Containerfile`",
            "`dockerfmt`, `hadolint`",
            "none",
            "`reading`",
        ],
        &[
            "`json`",
            "`.json`, `.jsonc`, `.geojson`",
            "`composer.lock`, `flake.lock`, `Pipfile.lock`, `.prettierrc.json5`",
            "`prettier`",
            "none",
            "`reading`",
        ],
        &[
            "`rust`",
            "`.rs`",
            "none",
            "`cargo-deny`, `cargo-llvm-cov`",
            "`nightly-2026-11-14`",
            "`executing`",
        ],
    ] {
        assert!(
            rows.iter().any(|row| row == expected),
            "no row {expected:?}:\n{text}"
        );
    }
    assert!(
        rows.iter().any(|row| row[0] == "`javascript`"
            && row.last().map(String::as_str) == Some("not written yet")),
        "{text}"
    );
}
