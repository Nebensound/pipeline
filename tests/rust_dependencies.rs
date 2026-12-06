//! The policy for Rust dependencies, a repository's exceptions to it, the
//! configuration the Rust check hands cargo-deny, and what cargo-deny reports.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use nebensound_repo::Central;
use nebensound_repo::rust_dependencies::{
    Exceptions, Policy, Reported, Severity, configuration, reported,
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
    assert_eq!(
        policy.levels(),
        [
            "--deny",
            "vulnerability",
            "--deny",
            "yanked",
            "--warn",
            "unmaintained",
            "--warn",
            "unsound",
            "--deny",
            "index-failure"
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
    assert_eq!(
        exceptions.named(),
        [
            "the advisory RUSTSEC-2021-0003 is ignored: insert_many is never called",
            "option-ext@0.2.0 may stand under MPL-2.0 as well: used unchanged, as a library",
            "ring is taken to stand under MIT AND ISC AND OpenSSL: its licence file holds three \
             texts",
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
    let written: toml::Table = toml::from_str(&configuration(&policy(), &exceptions)).unwrap();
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

/// A diagnostic as cargo-deny prints it, for the package `name` `version`.
fn diagnostic(severity: &str, code: &str, name: &str, extra: &str) -> String {
    format!(
        r#"{{"type":"diagnostic","fields":{{"severity":"{severity}","code":"{code}","message":"what it says","graphs":[{{"Krate":{{"name":"{name}","version":"1.0.0"}}}}]{extra}}}}}"#
    )
}

#[test]
fn each_finding_names_the_package_and_the_way_out() {
    let registries = policy().registries;
    let read = |line: &str| reported(line, "rust-dependencies.toml", &registries);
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
        read(&diagnostic(
            "note",
            "license-exception-not-encountered",
            "y",
            ""
        )),
        Reported::Text("y 1.0.0: what it says (license-exception-not-encountered)".to_owned())
    );
    assert_eq!(
        read(
            r#"{"type":"diagnostic","fields":{"severity":"warning","code":"advisory-not-detected","message":"never seen"}}"#
        ),
        Reported::Warning("never seen (advisory-not-detected)".to_owned())
    );
}

#[test]
fn what_is_no_finding_is_text() {
    let read = |line: &str| reported(line, "rust-dependencies.toml", &[]);
    assert_eq!(read("not json"), Reported::Text("not json".to_owned()));
    assert_eq!(
        read(r#"{"type":"log","fields":{"level":"ERROR","message":"failed to fetch\n"}}"#),
        Reported::Text("failed to fetch".to_owned())
    );
    let summary = r#"{"type":"summary","fields":{"advisories":{"errors":0}}}"#;
    assert_eq!(read(summary), Reported::Text(summary.to_owned()));
}
