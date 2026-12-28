//! The policy for Rust dependencies, a repository's exceptions to it, the
//! configuration the Rust check hands cargo-deny, and what cargo-deny reports.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use nebensound_repo::Central;
use nebensound_repo::model::Audience;
use nebensound_repo::path::RelativePath;
use nebensound_repo::register::Register;
use nebensound_repo::rust_dependencies::{
    self, Exceptions, Policy, Reported, Severity, configuration, exceptions_file, reported,
};

fn policy() -> Policy {
    Central::builtin().unwrap().rust_dependencies().clone()
}

/// The reasons a file of exceptions does not read.
fn refused(text: &str) -> Vec<String> {
    Exceptions::read(text).expect_err("refused")
}

#[test]
fn the_compiled_in_policy_is_the_one_the_issue_states() {
    let policy = policy();
    assert_eq!(
        policy.registries,
        ["https://github.com/rust-lang/crates.io-index"]
    );
    let names: Vec<&str> = policy
        .licenses
        .iter()
        .map(|license| license.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "MIT",
            "MIT-0",
            "Apache-2.0",
            "Apache-2.0 WITH LLVM-exception",
            "BSD-2-Clause",
            "BSD-3-Clause",
            "ISC",
            "0BSD",
            "Zlib",
            "Unicode-3.0",
            "CC0-1.0",
            "Unlicense",
            "BSL-1.0",
            "CDLA-Permissive-2.0",
        ]
    );
    let internal: Vec<&str> = policy
        .internal_licenses
        .iter()
        .map(|license| license.name.as_str())
        .collect();
    assert_eq!(internal, ["MPL-2.0"]);
    assert_eq!(
        policy.levels(),
        [
            "--deny",
            "yanked",
            "--warn",
            "unmaintained",
            "--warn",
            "unsound",
            "--deny",
            "index-failure",
            "--warn",
            "advisory-ignored"
        ]
    );
    assert_eq!(Severity::Error.word(), "error");
    assert_eq!(Severity::Warning.word(), "warning");
}

#[test]
fn exceptions_with_reasons_are_read_and_named() {
    let exceptions = Exceptions::read(
        r#"
[[advisory]]
id     = "RUSTSEC-2021-0003"
reason = "insert_many is never called"

[[license]]
package = "option-ext@0.2.0"
allow   = ["MPL-2.0"]
reason  = "used unchanged, as a library"

[[clarify]]
package    = "ring"
expression = "MIT AND ISC AND OpenSSL"
files      = [{ path = "LICENSE", hash = 0xbd0eed23 }]
reason     = "its licence file holds three texts"
"#,
    )
    .expect("read");
    let listed: Vec<String> = exceptions
        .excepted("rust-dependencies.toml")
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        listed,
        [
            "rust-dependencies.toml: the advisory RUSTSEC-2021-0003 is ignored: insert_many is \
             never called",
            "rust-dependencies.toml: option-ext@0.2.0 may stand under MPL-2.0 as well: used \
             unchanged, as a library",
            "rust-dependencies.toml: ring is taken to stand under MIT AND ISC AND OpenSSL: its \
             licence file holds three texts",
        ]
    );
    assert_eq!(Exceptions::read("").unwrap(), Exceptions::default());
}

#[test]
fn an_exception_without_a_reason_fails_by_name() {
    assert_eq!(
        refused(
            "[[advisory]]\nid = \"RUSTSEC-2021-0003\"\n\n[[license]]\npackage = \"a\"\nallow = \
             [\"MPL-2.0\"]\nreason = \" \"\n\n[[clarify]]\npackage = \"b\"\nexpression = \
             \"MIT\"\nfiles = []\n"
        ),
        [
            "the exception for the advisory RUSTSEC-2021-0003 has no `reason`: an exception holds \
             only with one",
            "the clarification of the licence of b has no `reason`: an exception holds only with \
             one",
            "the exception for the licence of a: a reason must say something, and this one is \
             blank",
        ]
    );
}

#[test]
fn a_key_that_would_change_the_policy_or_is_unknown_fails_by_name() {
    let reasons = refused(
        "allow-git = []\n[licenses]\nallow = [\"GPL-3.0\"]\n[[advisory]]\nid = \"X\"\nreason = \
         \"r\"\nexpiry = \"2027-01-01\"\n[[license]]\nallow = []\nreason = \"r\"\n",
    );
    assert_eq!(
        reasons,
        [
            "`[[advisory]]` number 1: unknown field `expiry`, expected `id` or `reason`",
            "`allow-git` is not a key the Rust check knows; the file holds `[[advisory]]`, \
             `[[license]]` and `[[clarify]]`, each with a reason",
            "`[[license]]` number 1: missing field `package`",
            "`licenses` would change the policy, which the pipeline holds for every repository; \
             the file holds exceptions only: `[[advisory]]`, `[[license]]` and `[[clarify]]`, \
             each with a reason",
        ]
    );
    assert_eq!(
        refused("advisory = \"RUSTSEC-2021-0003\"\n"),
        ["`advisory` is a list of tables, written `[[advisory]]`"]
    );
    assert_eq!(refused("[[advisory]\n").len(), 1);
    assert!(refused("[[advisory]\n")[0].starts_with("is no TOML: "));
}

#[test]
fn the_configuration_holds_the_policy_and_the_exceptions() {
    let exceptions = Exceptions::read(
        r#"
[[advisory]]
id     = "RUSTSEC-2021-0003"
reason = "never called"

[[license]]
package = "option-ext"
allow   = ["MPL-2.0"]
reason  = "a library"

[[clarify]]
package    = "ring"
expression = "MIT"
files      = [{ path = "LICENSE", hash = 7 }]
reason     = "one text"
"#,
    )
    .unwrap();
    let written: toml::Table = toml::from_str(&configuration(
        &policy(),
        Some(Audience::Public),
        &exceptions,
    ))
    .unwrap();
    let expected: toml::Table = toml::from_str(
        r#"
[advisories]
unmaintained = "all"
unsound = "all"
ignore = [{ id = "RUSTSEC-2021-0003", reason = "never called" }]

[licenses]
allow = ["MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause",
  "BSD-3-Clause", "ISC", "0BSD", "Zlib", "Unicode-3.0", "CC0-1.0", "Unlicense", "BSL-1.0",
  "CDLA-Permissive-2.0"]
include-dev = true
private = { ignore = true }
unused-allowed-license = "allow"
exceptions = [{ crate = "option-ext", allow = ["MPL-2.0"] }]
clarify = [{ crate = "ring", expression = "MIT", license-files = [{ path = "LICENSE", hash = 7 }] }]

[sources]
unknown-registry = "deny"
unknown-git = "deny"
allow-registry = ["https://github.com/rust-lang/crates.io-index"]
"#,
    )
    .unwrap();
    assert_eq!(written, expected);
}

/// The licences the configuration for a repository of `audience` allows.
fn allowed(audience: Option<Audience>) -> Vec<String> {
    let written: toml::Table =
        toml::from_str(&configuration(&policy(), audience, &Exceptions::default())).unwrap();
    written["licenses"]["allow"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_licences_allowed_come_in_layers_by_the_audience() {
    let policy = policy();
    let base: Vec<String> = policy
        .licenses
        .iter()
        .map(|license| license.name.clone())
        .collect();
    // `public` and `customer` get the base alone, and so does a repository
    // that declares no audience.
    for audience in [Some(Audience::Public), Some(Audience::Customer), None] {
        assert_eq!(allowed(audience), base, "{audience:?}");
    }
    // `internal` gets the addition beside the base.
    let mut internal = base.clone();
    internal.push("MPL-2.0".to_owned());
    assert_eq!(allowed(Some(Audience::Internal)), internal);
    // Every entry of every layer carries its reason.
    for license in policy.licenses.iter().chain(&policy.internal_licenses) {
        assert!(
            !license.reason.as_str().trim().is_empty(),
            "{}",
            license.name
        );
    }
}

/// A diagnostic as cargo-deny prints it, for the package `name` `version`.
fn diagnostic(severity: &str, code: &str, name: &str, extra: &str) -> String {
    format!(
        r#"{{"type":"diagnostic","fields":{{"severity":"{severity}","code":"{code}","message":"what it says","graphs":[{{"Krate":{{"name":"{name}","version":"1.0.0"}}}}]{extra}}}}}"#
    )
}

#[test]
fn an_ignored_advisory_is_text_whatever_its_severity() {
    let exceptions =
        Exceptions::read("[[advisory]]\nid = \"RUSTSEC-2021-0003\"\nreason = \"never called\"\n")
            .unwrap();
    let read = |severity: &str, code: &str, id: &str| {
        let advisory = format!(r#","advisory":{{"id":"{id}"}}"#);
        reported(
            &diagnostic(severity, code, "smallvec", &advisory),
            "rust-dependencies.toml",
            ".",
            &[],
            &exceptions.advisories,
        )
    };
    for (severity, code) in [("warning", "unmaintained"), ("warning", "unsound")] {
        assert_eq!(
            read(severity, code, "RUSTSEC-2021-0003"),
            Reported::Text(format!(
                "smallvec 1.0.0: the advisory RUSTSEC-2021-0003, what it says ({code}), is \
                 ignored in `rust-dependencies.toml`"
            ))
        );
    }
    // cargo-deny names a vulnerability it ignores by this code alone.
    let label = r#","labels":[{"message":"advisory ignored here","span":"RUSTSEC-2021-0003"}]"#;
    let named = |code: &str| {
        reported(
            &diagnostic("warning", code, "smallvec", label),
            "rust-dependencies.toml",
            ".",
            &[],
            &exceptions.advisories,
        )
    };
    assert_eq!(
        named("advisory-ignored"),
        Reported::Text(
            "smallvec 1.0.0: the advisory RUSTSEC-2021-0003 is ignored in \
             `rust-dependencies.toml`"
                .to_owned()
        )
    );
    // An exception a newer version makes needless is worth a warning.
    assert_eq!(
        named("patched"),
        Reported::Warning(
            "smallvec 1.0.0: the advisory RUSTSEC-2021-0003, ignored in \
             `rust-dependencies.toml`, is fixed in a version the requirements allow: update the \
             package and remove the exception"
                .to_owned()
        )
    );
    // Another advisory of the same package stays a finding.
    assert!(matches!(
        read("error", "vulnerability", "RUSTSEC-2018-0003"),
        Reported::Error(_)
    ));
}

#[test]
fn each_finding_names_the_package_and_the_way_out() {
    let registries = policy().registries;
    let read = |line: &str| reported(line, "rust-dependencies.toml", ".", &registries, &[]);
    let advisory = r#","advisory":{"id":"RUSTSEC-2021-0003"}"#;
    assert_eq!(
        read(&diagnostic("error", "vulnerability", "smallvec", advisory)),
        Reported::Error(
            "smallvec 1.0.0: the advisory RUSTSEC-2021-0003, what it says (vulnerability): raise \
             or replace the package, or ignore the advisory in `rust-dependencies.toml` with a \
             reason"
                .to_owned()
        )
    );
    assert_eq!(
        read(&diagnostic("warning", "unmaintained", "old", advisory)),
        Reported::Warning(
            "old 1.0.0: the advisory RUSTSEC-2021-0003, what it says (unmaintained): raise or \
             replace the package, or ignore the advisory in `rust-dependencies.toml` with a reason"
                .to_owned()
        )
    );
    assert_eq!(
        read(&diagnostic("error", "yanked", "cfg-if", "")),
        Reported::Error(
            "cfg-if 1.0.0 is yanked from its registry: raise the package to a version that is not \
             yanked"
                .to_owned()
        )
    );
    // An index cargo-deny cannot read fails the check by name, as the call
    // makes it an error; by itself cargo-deny would only warn.
    assert_eq!(
        read(&diagnostic("error", "index-failure", "cfg-if", "")),
        Reported::Error(
            "cfg-if 1.0.0: the index of its registry could not be read, so whether the version \
             is yanked is not checked (what it says): run the check again once the registry can \
             be reached"
                .to_owned()
        )
    );
    let labels = r#","labels":[{"message":"","span":"MPL-2.0"},{"message":"rejected: license is not explicitly allowed","span":"MPL-2.0"},{"message":"rejected: license is not explicitly allowed","span":"GPL-3.0"}]"#;
    assert_eq!(
        read(&diagnostic("error", "rejected", "option-ext", labels)),
        Reported::Error(
            "option-ext 1.0.0 stands under MPL-2.0, GPL-3.0, which the policy does not allow: \
             raise or replace the package, or except its licence in `rust-dependencies.toml` \
             with a reason"
                .to_owned()
        )
    );
    let source = r#","labels":[{"message":"source","span":"git+https://example.org/x"}]"#;
    assert_eq!(
        read(&diagnostic("error", "source-not-allowed", "x", source)),
        Reported::Error(
            "x 1.0.0 comes from git+https://example.org/x, and the policy allows only \
             https://github.com/rust-lang/crates.io-index: take the package from there"
                .to_owned()
        )
    );
    assert_eq!(
        read(&diagnostic("note", "license-not-encountered", "y", "")),
        Reported::Text("y 1.0.0: what it says (license-not-encountered)".to_owned())
    );
    assert_eq!(
        read(
            r#"{"type":"diagnostic","fields":{"severity":"warning","code":"duplicate","message":"twice"}}"#
        ),
        Reported::Warning("twice (duplicate)".to_owned())
    );
}

#[test]
fn an_exception_that_excepts_nothing_is_a_finding_on_the_file_of_exceptions() {
    // The file serves every unit that runs the Rust check, and the job of one
    // unit knows only its own: the finding names the unit and removes the
    // entry only where no other unit needs it.
    let read = |line: &str| reported(line, "rust-dependencies.toml", "tools", &[], &[]);
    // As cargo-deny 0.21 prints them, for the configuration the tool wrote.
    assert_eq!(
        read(
            r#"{"fields":{"code":"advisory-not-detected","graphs":[],"labels":[{"column":19,"line":4,"message":"no crate matched advisory criteria","span":"RUSTSEC-2021-0003"},{"column":49,"line":4,"message":"ignore reason","span":"x"}],"message":"advisory was not encountered","severity":"warning"},"type":"diagnostic"}"#
        ),
        Reported::Pointless(
            "the advisory RUSTSEC-2021-0003 is ignored, and no package of the unit at `tools` \
             carries it, so the exception excepts nothing there. Remove it from \
             `rust-dependencies.toml` if no other unit that runs the Rust check needs it"
                .to_owned()
        )
    );
    assert_eq!(
        read(
            r#"{"fields":{"code":"license-exception-not-encountered","graphs":[],"labels":[{"column":79,"line":11,"message":"unmatched license exception","span":"smallvec"}],"message":"license exception was not encountered","severity":"warning"},"type":"diagnostic"}"#
        ),
        Reported::Pointless(
            "the exception for the licence of smallvec excepts nothing for the unit at `tools`: \
             no package it names there stands under a licence that only the exception allows. \
             Remove it from `rust-dependencies.toml` if no other unit that runs the Rust check \
             needs it"
                .to_owned()
        )
    );
}

// Versions and requirements are read with the program's reader of them.
#[cfg(feature = "program")]
#[test]
fn a_clarification_that_names_no_package_of_the_lockfile_excepts_nothing() {
    let exceptions = Exceptions::read(
        r#"
[[clarify]]
package    = "ring"
expression = "MIT"
files      = []
reason     = "every version"

[[clarify]]
package    = "ring@0.17.8"
expression = "MIT"
files      = []
reason     = "this version"

[[clarify]]
package    = "ring@0.16.0"
expression = "MIT"
files      = []
reason     = "a version the lockfile does not hold"

[[clarify]]
package    = "ring:^0.17"
expression = "MIT"
files      = []
reason     = "a requirement"

[[clarify]]
package    = "ring:^0.18"
expression = "MIT"
files      = []
reason     = "a requirement the lockfile does not meet"

[[clarify]]
package    = "other"
expression = "MIT"
files      = []
reason     = "a name the lockfile holds with a version that does not read"

[[clarify]]
package    = "ring@x"
expression = "MIT"
files      = []
reason     = "a version that does not read is left to cargo-deny"

[[clarify]]
package    = "other@1.0.0"
expression = "MIT"
files      = []
reason     = "a version in the lockfile that does not read is left to cargo-deny"

[[clarify]]
package    = "absent"
expression = "MIT"
files      = []
reason     = "a name the lockfile does not hold"
"#,
    )
    .expect("read");
    let lockfile = "version = 4\n\n[[package]]\nname = \"ring\"\nversion = \"0.17.8\"\n\n\
                    [[package]]\nname = \"broken\"\n\n[[package]]\nversion = \"1.0.0\"\n\n\
                    [[package]]\nname = 1\nversion = \"1.0.0\"\n\n[[package]]\nname = \"other\"\n\
                    version = 1\n\n[[package]]\nname = \"other\"\nversion = \"x\"\n";
    let unmatched: Vec<&str> = exceptions
        .unmatched_clarifications(lockfile)
        .iter()
        .map(|clarification| clarification.package.as_str())
        .collect();
    assert_eq!(unmatched, ["ring@0.16.0", "ring:^0.18", "absent"]);
    assert!(
        exceptions
            .unmatched_clarifications("not = [toml")
            .is_empty()
    );
    assert_eq!(
        exceptions.unmatched_clarifications("version = 4\n").len(),
        exceptions.clarifications.len()
    );
}

#[test]
fn what_is_no_finding_is_text() {
    let read = |line: &str| reported(line, "rust-dependencies.toml", ".", &[], &[]);
    assert_eq!(read("not json"), Reported::Text("not json".to_owned()));
    assert_eq!(
        read(r#"{"type":"log","fields":{"level":"ERROR","message":"failed to fetch\n"}}"#),
        Reported::Text("failed to fetch".to_owned())
    );
    let summary = r#"{"type":"summary","fields":{"advisories":{"errors":0}}}"#;
    assert_eq!(read(summary), Reported::Text(summary.to_owned()));
}

#[test]
fn the_file_of_exceptions_is_the_one_the_register_names_at_the_root() {
    let at_root = RelativePath::new("rust-dependencies.toml").unwrap();
    let below = RelativePath::new("sub/rust-dependencies.toml").unwrap();
    let mut register = Register::builtin().unwrap();
    assert_eq!(
        exceptions_file(&[&below, &at_root], &register),
        Some(&at_root)
    );
    assert_eq!(exceptions_file(&[&below], &register), None);
    // A register that does not know the program names no file.
    register
        .program
        .retain(|name, _| name.as_str() != rust_dependencies::PROGRAM);
    assert_eq!(exceptions_file(&[&at_root], &register), None);
}
