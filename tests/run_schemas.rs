//! The schema a YAML or a JSON file names: how a reference resolves without
//! the network, and what holding a file against its schema finds. How the
//! YAML and the JSON check use it is tested in `run.rs`.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::fs;
use std::io::ErrorKind;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nebensound_repo::Register;
use nebensound_repo::run::Finding;
use nebensound_repo::run::schemas::{
    BACKTRACK_LIMIT, Document, Held, Schemas, assigned, carried, is_configuration, json_document,
    may_name, uncarried, yaml_reference,
};
use serde_json::json;
use tempfile::TempDir;

/// A repository below a folder of its own, so that a path can leave it.
struct Repo {
    _dir: TempDir,
    outer: PathBuf,
}

impl Repo {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let outer = fs::canonicalize(dir.path()).unwrap();
        let repo = Self { _dir: dir, outer };
        fs::create_dir_all(repo.root()).unwrap();
        for (path, content) in files {
            let file = repo.root().join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, content).unwrap();
        }
        repo
    }

    fn root(&self) -> PathBuf {
        self.outer.join("repo")
    }

    /// The schema files of every file of the repository.
    fn schemas(&self) -> Arc<Schemas> {
        let mut files = Vec::new();
        collect(&self.root(), &self.root(), &mut files);
        // Backwards, so that no finding depends on the order of the files.
        files.sort();
        files.reverse();
        Arc::new(Schemas::collect(
            &self.root(),
            files.iter().map(String::as_str),
        ))
    }

    /// What `file`, holding the JSON `text`, makes of the schema
    /// `reference` names.
    fn hold(&self, file: &str, reference: &str, text: &str) -> Held {
        self.schemas().hold(file, reference, &[json_document(text)])
    }

    /// The messages of what holding finds, each with its place where it has
    /// one.
    fn found(&self, file: &str, reference: &str, text: &str) -> Vec<String> {
        match self.hold(file, reference, text) {
            Held::Findings(found) => found.iter().map(shown).collect(),
            Held::NotHeld(warning) => panic!("not held: {warning}"),
        }
    }
}

fn collect(root: &Path, folder: &Path, files: &mut Vec<String>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        // Git tracks nothing under `.git` and no file it was not given.
        if relative == ".git" || relative.contains("untracked") {
            continue;
        }
        files.push(relative);
        if path.is_dir() && !path.is_symlink() {
            collect(root, &path, files);
        }
    }
}

fn shown(finding: &Finding) -> String {
    match finding.position {
        Some((line, column)) => format!("{line}:{column} {}", finding.message),
        None => finding.message.clone(),
    }
}

/// A schema of draft 2020-12 with each kind of rule a file can break.
const RULE: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "required": ["name"],
  "additionalProperties": false,
  "properties": {
    "name": { "type": "string" },
    "id": { "type": "string", "pattern": "^R(?:[0-9]+)(?![\\s\\S])" },
    "kind": { "enum": ["rule", "note"] },
    "level": { "type": "integer" }
  },
  "if": { "properties": { "kind": { "const": "rule" } }, "required": ["kind"] },
  "then": { "required": ["level"] }
}
"#;

#[test]
fn each_kind_of_failure_names_the_path_its_place_and_the_message() {
    let repo = Repo::new(&[("schemas/rule.json", RULE)]);
    let valid = "{\"name\": \"a\", \"id\": \"R12\", \"kind\": \"rule\", \"level\": 1}";
    assert_eq!(
        repo.found("items/a.json", "../schemas/rule.json", valid),
        Vec::<String>::new()
    );
    let broken = "{\n  \"id\": \"R12x\",\n  \"kind\": \"rule\",\n  \"extra\": true\n}";
    assert_eq!(
        repo.found("items/a.json", "../schemas/rule.json", broken),
        [
            "1:1 $: \"name\" is a required property",
            "2:9 $.id: \"R12x\" does not match \"^R(?:[0-9]+)(?![\\s\\S])\"",
            "1:1 $: Additional properties are not allowed ('extra' was unexpected)",
            "1:1 $: \"level\" is a required property",
        ]
    );
}

#[test]
fn a_ref_by_id_resolves_to_a_sibling_schema_file_and_a_relative_one_to_a_file() {
    let repo = Repo::new(&[
        (
            "schemas/item.json",
            r#"{"$id": "https://example.org/schemas/item.json#", "$ref": "id.json"}"#,
        ),
        (
            "schemas/id.json",
            r#"{"$id": "https://example.org/schemas/id.json", "type": "object",
                "properties": {"id": {"pattern": "^R[0-9]+$"}}}"#,
        ),
        (
            "my schemas/local.json",
            r#"{"$ref": "sub%20folder/pattern.json"}"#,
        ),
        (
            "my schemas/sub folder/pattern.json",
            r#"{"properties": {"id": {"pattern": "^R[0-9]+$"}}}"#,
        ),
    ]);
    let address = "https://example.org/schemas/item.json";
    assert_eq!(
        repo.found("a.json", address, r#"{"id": "R1"}"#),
        Vec::<String>::new()
    );
    assert_eq!(
        repo.found("a.json", address, r#"{"id": "X"}"#),
        ["1:8 $.id: \"X\" does not match \"^R[0-9]+$\""]
    );
    assert_eq!(
        repo.found("a.json", "my%20schemas/local.json", r#"{"id": "X"}"#),
        ["1:8 $.id: \"X\" does not match \"^R[0-9]+$\""]
    );
    // A file whose path holds what a URI escapes names its schema all the
    // same.
    assert_eq!(
        repo.found(
            "my items/ä.json",
            "../my%20schemas/local.json",
            r#"{"id": "X"}"#
        ),
        ["1:8 $.id: \"X\" does not match \"^R[0-9]+$\""]
    );
    // An empty fragment names the whole file.
    assert_eq!(
        repo.found(
            "a.json",
            "https://example.org/schemas/item.json#",
            r#"{"id": "R1"}"#
        ),
        Vec::<String>::new()
    );
}

#[test]
fn a_ref_that_resolves_to_nothing_is_a_finding() {
    let repo = Repo::new(&[
        (
            "unknown.json",
            r#"{"$ref": "https://example.org/nothing.json"}"#,
        ),
        ("missing.json", r#"{"$ref": "gone.json"}"#),
    ]);
    assert_eq!(
        repo.found("a.json", "unknown.json", "{}"),
        [
            "the schema unknown.json cannot be used: Resource 'https://example.org/nothing.json' \
             is not present in a registry and retrieving it failed: no file of the repository \
             carries https://example.org/nothing.json as its `$id`, and the tool fetches nothing"
        ]
    );
    let found = repo.found("a.json", "missing.json", "{}");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("the schema missing.json cannot be used: ")
            && found[0].contains(
                "the schema file gone.json is not a file of the repository, and is not read"
            ),
        "{found:?}"
    );
}

#[test]
fn a_schema_file_that_cannot_be_used_is_a_finding() {
    let repo = Repo::new(&[
        ("folder.json/inside", ""),
        ("text.json", "not json"),
        ("wrong.json", r#"{"type": 1}"#),
        ("in/a.json", "{}"),
    ]);
    let one = |reference: &str| {
        let found = repo.found("in/a.json", reference, "{}");
        assert_eq!(found.len(), 1, "{found:?}");
        found[0].clone()
    };
    assert_eq!(
        one("../missing.json"),
        "the schema file missing.json is not a file of the repository, and is not read"
    );
    assert!(one("../folder.json").starts_with("the schema file folder.json cannot be read: "));
    assert!(one("../text.json").starts_with("the schema file text.json is no JSON: "));
    assert!(one("../wrong.json").starts_with("the schema wrong.json cannot be used: "));
    assert_eq!(
        one("../a.json#/$defs/x"),
        "the schema it names, ../a.json#/$defs/x, is a part of a schema file: a file names a \
         whole schema file"
    );
    assert!(
        one("a b").starts_with("the schema it names, a b, is no reference: "),
        "{}",
        one("a b")
    );
}

#[test]
fn a_path_that_leaves_the_repository_is_refused_in_every_spelling() {
    let repo = Repo::new(&[("in/a.json", "{}")]);
    fs::write(repo.outer.join("outside.json"), "{}").unwrap();
    let one = |reference: &str| {
        let found = repo.found("in/a.json", reference, "{}");
        assert_eq!(found.len(), 1, "{found:?}");
        found[0].clone()
    };
    let outside = format!(
        "the schema file://{} lies outside the repository and is not read",
        repo.outer.join("outside.json").display()
    );
    assert_eq!(one("../../outside.json"), outside);
    assert_eq!(
        one(&repo.outer.join("outside.json").display().to_string()),
        outside
    );
    assert_eq!(
        one(&format!(
            "file://{}",
            repo.outer.join("outside.json").display()
        )),
        outside
    );
    // `..` written as `..%2F` stays one segment of the address, and is a
    // part of the path once decoded: refused before anything is looked up.
    assert_eq!(
        one("..%2F..%2Foutside.json"),
        "the schema in/..%2F..%2Foutside.json lies outside the repository and is not read"
    );
}

#[test]
fn links_are_not_followed_inside_the_repository_or_out_of_it() {
    let repo = Repo::new(&[
        ("in/a.json", "{}"),
        ("schemas/main.json", r#"{"$ref": "defs.json"}"#),
        ("schemas/defs.json", "{}"),
        ("refers.json", r#"{"$ref": "inner.json"}"#),
    ]);
    fs::write(repo.outer.join("outside.json"), "{}").unwrap();
    let link = |target: PathBuf, at: &str| {
        std::os::unix::fs::symlink(target, repo.root().join(at)).unwrap();
    };
    link(repo.outer.join("outside.json"), "out.json");
    link(repo.root().join("schemas/main.json"), "inner.json");
    link(repo.root().join("schemas"), "linked");
    let one = |reference: &str| {
        let found = repo.found("in/a.json", reference, "{}");
        assert_eq!(found.len(), 1, "{found:?}");
        found[0].clone()
    };
    assert_eq!(
        one("../out.json"),
        "the schema file out.json goes through the link out.json, and links are not followed"
    );
    assert_eq!(
        one("../inner.json"),
        "the schema file inner.json goes through the link inner.json, and links are not followed"
    );
    // Git tracks the link, not the files behind it.
    assert_eq!(
        one("../linked/main.json"),
        "the schema file linked/main.json is not a file of the repository, and is not read"
    );
    // A `$ref` that reaches a link is refused the same way.
    assert!(
        one("../refers.json").ends_with(
            "the schema file inner.json goes through the link inner.json, and links are not \
             followed"
        ),
        "{}",
        one("../refers.json")
    );
    // A `$ref` inside a schema is seen from the schema file it stands in.
    assert_eq!(
        repo.found("in/a.json", "../schemas/main.json", "{}"),
        Vec::<String>::new()
    );
}

#[test]
fn a_url_nothing_resolves_is_not_held_and_not_fetched() {
    // A server that would see a request: nothing may connect to it.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/schema.json", listener.local_addr().unwrap());
    let repo = Repo::new(&[("refers.json", &format!(r#"{{"$ref": "{address}"}}"#))]);
    assert_eq!(
        repo.hold("a.yaml", &address, "{}"),
        Held::NotHeld(format!(
            "not held against its schema {address}: no file of the repository carries it as its \
             `$id`, and the tool fetches nothing; a copy of the schema in the repository, a \
             `.json` file with the `$id` {address}, holds the file against it"
        ))
    );
    let found = repo.found("a.yaml", "refers.json", "{}");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].ends_with("and the tool fetches nothing"),
        "{found:?}"
    );
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().map(|_| ()).unwrap_err().kind(),
        ErrorKind::WouldBlock,
        "a request reached the server"
    );
}

#[test]
fn a_file_that_names_a_draft_is_held_against_its_meta_schema() {
    let repo = Repo::new(&[]);
    for draft in [
        "http://json-schema.org/draft-04/schema#",
        "http://json-schema.org/draft-07/schema#",
        "https://json-schema.org/draft/2020-12/schema",
    ] {
        let valid = format!(r#"{{"$schema": "{draft}", "type": "object"}}"#);
        assert_eq!(
            repo.found("s.json", draft, &valid),
            Vec::<String>::new(),
            "{draft}"
        );
        let broken = format!("{{\"$schema\": \"{draft}\",\n \"type\": 1}}");
        let found = repo.found("s.json", draft, &broken);
        assert!(!found.is_empty(), "{draft}");
        assert!(
            found.iter().all(|found| found.starts_with("2:10 $.type: ")),
            "{found:?}"
        );
    }
}

#[test]
fn an_id_carried_by_two_files_is_a_finding_where_a_file_names_it() {
    let id = r#"{"$id": "https://example.org/same.json"}"#;
    let repo = Repo::new(&[
        ("a.json", id),
        ("b.json", id),
        ("c.json", r#"{"$id": 1}"#),
        ("d.json", r#"{"$id": "a b"}"#),
        ("e.json", r#"{"$id": "https://example.org/escaped.json"}"#),
        ("f.json", r#"{"$schema": "x", "nested": {"key": "$id"}}"#),
    ]);
    fs::write(
        repo.outer.join("outside.json"),
        r#"{"$id": "https://example.org/linked.json"}"#,
    )
    .unwrap();
    std::os::unix::fs::symlink(repo.outer.join("outside.json"), repo.root().join("g.json"))
        .unwrap();
    // A link is no source of a `$id`, and an escaped key is the same key.
    assert_eq!(repo.schemas().ids(), 2);
    assert_eq!(
        repo.found("h.json", "https://example.org/same.json", "{}"),
        [
            "the `$id` https://example.org/same.json is carried by more than one file, a.json, \
             b.json: a schema is found by its `$id`, so none of them is"
        ]
    );
    assert_eq!(
        repo.found("h.json", "https://example.org/escaped.json", "{}"),
        Vec::<String>::new()
    );
    assert!(matches!(
        repo.hold("h.json", "https://example.org/linked.json", "{}"),
        Held::NotHeld(_)
    ));
}

#[test]
fn a_file_with_a_key_or_an_escape_may_name_a_schema() {
    assert!(may_name(r#"{"$schema": "s.json"}"#));
    assert!(may_name(r#"{"$id": "https://example.org/s.json"}"#));
    assert!(may_name(r#"{"$schema": "s.json"}"#));
    assert!(!may_name(r#"{"schema": "a $schema or $id"}"#));
}

#[test]
fn a_pattern_the_engine_gives_up_on_is_a_finding_that_names_it() {
    let repo = Repo::new(&[
        (
            "costly.json",
            r#"{"properties": {"a": {"pattern": "^(a|a)*\\1b"}}}"#,
        ),
        (
            "elsewhere.json",
            r#"{"properties": {"a": {"$ref": "costly.json#/properties/a"}}}"#,
        ),
        (
            "by-id.json",
            r#"{"properties": {"a": {"$ref": "https://example.org/costly-a.json"}}}"#,
        ),
        (
            "costly-a.json",
            r#"{"$id": "https://example.org/costly-a.json", "pattern": "^(a|a)*\\1b"}"#,
        ),
    ]);
    let costly = format!(r#"{{"a": "{}!"}}"#, "a".repeat(40));
    assert_eq!(
        repo.found("v.json", "costly.json", &costly),
        [format!(
            "1:7 $.a: the pattern ^(a|a)*\\1b at /properties/a/pattern of its schema is not \
             decided: the pattern engine gave up after {BACKTRACK_LIMIT} steps of backtracking"
        )]
    );
    assert_eq!(
        repo.found("v.json", "elsewhere.json", &costly),
        [format!(
            "1:7 $.a: a pattern at /properties/a/$ref/pattern of its schema is not decided: the \
             pattern engine gave up after {BACKTRACK_LIMIT} steps of backtracking"
        )]
    );
}

#[test]
fn each_document_of_several_is_held_and_named() {
    let repo = Repo::new(&[("s.json", r#"{"type": "object"}"#)]);
    let documents = [json_document("{}"), json_document("[]")];
    assert_eq!(
        repo.schemas().hold("a.yaml", "s.json", &documents),
        Held::Findings(vec![Finding {
            position: Some((1, 1)),
            message: "document 2, $: [] is not of type \"object\"".to_owned(),
        }])
    );
}

#[test]
fn a_yaml_file_names_its_schema_in_a_comment_before_its_first_key() {
    assert_eq!(
        yaml_reference("# yaml-language-server: $schema=../s.json\na: 1\n"),
        Some("../s.json")
    );
    assert_eq!(
        yaml_reference("\n  # a comment\n#yaml-language-server:$schema=s.json  \n---\n"),
        Some("s.json")
    );
    assert_eq!(
        yaml_reference("a: 1\n# yaml-language-server: $schema=s.json\n"),
        None
    );
    // Past a document marker, directives, a byte order mark and CRLF.
    assert_eq!(
        yaml_reference("---\n# yaml-language-server: $schema=s.json\n"),
        Some("s.json")
    );
    assert_eq!(
        yaml_reference("%YAML 1.2\n---\n# yaml-language-server: $schema=s.json\nid: 1\n"),
        Some("s.json")
    );
    assert_eq!(
        yaml_reference("\u{feff}# yaml-language-server: $schema=s.json\r\na: 1\r\n"),
        Some("s.json")
    );
    assert_eq!(
        yaml_reference("--- # the first document\n# yaml-language-server: $schema=s.json\n"),
        Some("s.json")
    );
    assert_eq!(
        yaml_reference("--- a\n# yaml-language-server: $schema=s.json\n"),
        None
    );
    assert_eq!(
        yaml_reference("---#x\n# yaml-language-server: $schema=s.json\n"),
        None
    );
    assert_eq!(yaml_reference("# yaml-language-server: other\n"), None);
    assert_eq!(yaml_reference(""), None);
}

#[test]
fn a_json_document_is_read_with_the_place_of_each_value() {
    let document = json_document(
        "// a comment\n{\"a\": [1, 2.5, true, null],\n \"b\": {\"c\": \"ü\"}, \"d\": [], \"e\": \
         1e2,}",
    );
    assert_eq!(
        document.value,
        json!({"a": [1, 2.5, true, null], "b": {"c": "ü"}, "d": [], "e": 100.0})
    );
    assert!(document.uncarried.is_empty());
    let places: Vec<(&str, (usize, usize))> = document
        .places
        .iter()
        .map(|(path, place)| (path.as_str(), *place))
        .collect();
    assert_eq!(
        places,
        [
            ("", (2, 1)),
            ("/a", (2, 7)),
            ("/a/0", (2, 8)),
            ("/a/1", (2, 11)),
            ("/a/2", (2, 16)),
            ("/a/3", (2, 22)),
            ("/b", (3, 7)),
            ("/b/c", (3, 13)),
            ("/d", (3, 24)),
            ("/e", (3, 33)),
        ]
    );
    assert_eq!(json_document("not json"), Document::default());
    // A long line costs one pass: the places of 100,000 values.
    let long = format!("[{}0]", "0,".repeat(100_000));
    assert_eq!(json_document(&long).places["/100000"], (1, 200_002));
}

#[test]
fn a_value_the_tool_cannot_carry_is_a_finding_and_the_file_is_not_held() {
    let repo = Repo::new(&[("s.json", r#"{"properties": {"a": {"type": "null"}}}"#)]);
    let carried =
        |text: &str| -> Vec<String> { json_document(text).uncarried.iter().map(shown).collect() };
    assert_eq!(
        carried(r#"{"a": 1e999}"#),
        [format!("1:7 $.a: {}", uncarried("1e999"))]
    );
    assert_eq!(
        carried(r#"{"a": 123456789012345678901234567890}"#),
        [format!(
            "1:7 $.a: {}",
            uncarried("123456789012345678901234567890")
        )]
    );
    // It is not held with `null` in its stead, which the schema would take.
    assert_eq!(
        repo.found("v.json", "s.json", r#"{"a": 1e999}"#),
        [format!("1:7 $.a: {}", uncarried("1e999"))]
    );
    assert_eq!(
        uncarried("1e999"),
        "the number 1e999 lies outside what the tool can carry, so the file is not held against \
         its schema with another value in its stead"
    );
}

#[test]
fn a_linter_configuration_is_judged_by_its_reader() {
    let register = Register::builtin().unwrap();
    for file in [
        ".markdownlint.json",
        "docs/.prettierrc",
        ".config/stylelintrc.json",
    ] {
        assert!(is_configuration(&register, file), "{file}");
    }
    for file in ["data.json", "markdownlint.json", "a.prettierrc"] {
        assert!(!is_configuration(&register, file), "{file}");
    }
}

#[test]
fn a_schema_is_a_file_git_tracks() {
    let repo = Repo::new(&[
        (".git/config", "[core]\n"),
        ("untracked.json", "{}"),
        ("in/a.json", "{}"),
    ]);
    for (reference, path) in [
        ("../.git/config", ".git/config"),
        ("../untracked.json", "untracked.json"),
    ] {
        assert_eq!(
            repo.found("in/a.json", reference, "{}"),
            [format!(
                "the schema file {path} is not a file of the repository, and is not read"
            )]
        );
    }
}

#[test]
fn a_file_address_is_a_path_and_never_an_id() {
    let repo = Repo::new(&[("schemas/item.json", r#"{"type": "object"}"#)]);
    let address = format!("file://{}/schemas/item.json", repo.root().display());
    // A file that carries the address of another file as its `$id` does not
    // stand in for it, and one outside the repository stays outside.
    let outside = format!("file://{}/outside.json", repo.outer.display());
    fs::write(
        repo.root().join("impostor.json"),
        format!(r#"{{"$id": "{address}", "type": "string"}}"#),
    )
    .unwrap();
    fs::write(
        repo.root().join("door.json"),
        format!(r#"{{"$id": "{outside}"}}"#),
    )
    .unwrap();
    assert_eq!(repo.schemas().ids(), 0);
    assert_eq!(
        repo.found("a.json", "schemas/item.json", "[]"),
        ["1:1 $: [] is not of type \"object\""]
    );
    assert_eq!(
        repo.found("a.json", &outside, "{}"),
        [format!(
            "the schema {outside} lies outside the repository and is not read"
        )]
    );
}

#[test]
fn a_whole_number_is_carried_exactly_and_a_float_as_the_nearest_double() {
    assert_eq!(
        carried("18446744073709551615"),
        Some(json!(18_446_744_073_709_551_615_u64))
    );
    assert_eq!(carried("-9223372036854775808"), Some(json!(i64::MIN)));
    assert_eq!(carried("+12"), Some(json!(12)));
    assert_eq!(carried("-0"), Some(json!(0)));
    assert_eq!(json_document(r#"{"a": -0}"#).value, json!({"a": 0}));
    assert_eq!(carried("18446744073709551616"), None);
    assert_eq!(carried("-9223372036854775809"), None);
    // Written with a fraction or an exponent, a number is a float, and a
    // finding only where it is not finite.
    assert_eq!(
        carried("18446744073709551617.0"),
        Some(json!(18_446_744_073_709_551_616.0))
    );
    assert_eq!(carried("1e2"), Some(json!(100.0)));
    assert_eq!(carried("1e999"), None);
    assert_eq!(carried(".inf"), None);
}

#[test]
fn a_schema_many_files_name_is_prepared_once() {
    let repo = Repo::new(&[
        ("s.json", r#"{"type": "object"}"#),
        ("wrong.json", r#"{"type": 1}"#),
    ]);
    let schemas = repo.schemas();
    for file in ["a.json", "b.json", "c.json"] {
        for reference in ["s.json", "wrong.json", "https://example.org/nowhere.json"] {
            let _ = schemas.hold(file, reference, &[json_document("{}")]);
        }
    }
    assert_eq!(schemas.preparations(), 3);
}

#[test]
fn the_place_of_a_value_is_found_by_its_exact_path() {
    let repo = Repo::new(&[(
        "s.json",
        r#"{"properties": {"a.b": {"type": "integer"}, "a/c": {"type": "integer"}}}"#,
    )]);
    assert_eq!(
        repo.found(
            "v.json",
            "s.json",
            r#"{"a": {"b": 1}, "a.b": "bad", "a/c": "x"}"#
        ),
        [
            "1:24 $.a.b: \"bad\" is not of type \"integer\"",
            "1:38 $.a/c: \"x\" is not of type \"integer\"",
        ]
    );
}

#[test]
fn an_assigned_schema_is_held_as_a_named_one_and_each_finding_names_it() {
    let repo = Repo::new(&[
        ("schemas/rule.json", RULE),
        ("schemas/wrapper.json", r#"{"$ref": "rule.json"}"#),
    ]);
    let schemas = repo.schemas();
    let found = |schema: &str, text: &str| match schemas.hold_assigned(
        "items/a.json",
        schema,
        &[json_document(text)],
    ) {
        Held::Findings(found) => found.iter().map(shown).collect::<Vec<_>>(),
        Held::NotHeld(warning) => panic!("not held: {warning}"),
    };
    assert!(found("schemas/rule.json", "{\"name\": \"a\"}").is_empty());
    assert_eq!(
        found("schemas/rule.json", "{\"name\": 1}"),
        [
            "1:10 against schemas/rule.json, which the declaration assigns: $.name: 1 is not of \
          type \"string\""
        ]
    );
    // A `$ref` in an assigned schema resolves from the schema file, as in
    // one a file names.
    assert_eq!(
        found("schemas/wrapper.json", "{}"),
        [
            "1:1 against schemas/wrapper.json, which the declaration assigns: $: \"name\" is a \
          required property"
        ]
    );
    // A schema that cannot be used is a finding that names it too.
    assert_eq!(
        found("schemas/missing.json", "{}"),
        [
            "against schemas/missing.json, which the declaration assigns: the schema file \
          schemas/missing.json is not a file of the repository, and is not read"
        ]
    );
}

#[test]
fn the_schemas_assigned_to_a_file_are_those_of_every_entry_that_covers_it_each_once() {
    let declaration = nebensound_repo::Declaration::parse(
        "[repo]\n\n[[schema]]\npath = \"rules\"\nschema = \"z.json\"\n\n\
         [[schema]]\npath = \"rules/a.yaml\"\nschema = \"a.json\"\n\n\
         [[schema]]\npath = \"rules/a.yaml\"\nschema = \"z.json\"\n\n\
         [[schema]]\npath = \"rules/sub\"\nschema = \"s.json\"\n\n\
         [[schema]]\npath = \"rule\"\nschema = \"r.json\"\n",
    )
    .unwrap();
    let entries = &declaration.schema;
    let register = Register::builtin().unwrap();
    let assigned = |file: &str| assigned(entries, &register, file);
    assert_eq!(assigned("rules/a.yaml"), ["a.json", "z.json"]);
    assert_eq!(assigned("rules/sub/b.json"), ["s.json", "z.json"]);
    assert_eq!(assigned("rules"), ["z.json"]);
    // A folder holds what lies below it, not what shares its name's start.
    assert!(assigned("rulesx/a.yaml").is_empty());
    assert!(assigned("other.yaml").is_empty());
    // A name that is no path of the repository is assigned nothing.
    assert!(assigned("rules//a.yaml").is_empty());
    // A file whose schema or reader is fixed is assigned nothing, whatever
    // an entry for its folder assigns.
    let root = nebensound_repo::Declaration::parse(
        "[repo]\n\n[[schema]]\npath = \".\"\nschema = \"z.json\"\n",
    )
    .unwrap();
    for file in [
        ".github/dependabot.yml",
        ".github/dependabot.yaml",
        ".markdownlint.yaml",
        "docs/.markdownlint.json",
    ] {
        assert!(
            nebensound_repo::run::schemas::assigned(&root.schema, &register, file).is_empty(),
            "{file}"
        );
    }
    assert_eq!(
        nebensound_repo::run::schemas::assigned(&root.schema, &register, "a.yaml"),
        ["z.json"]
    );
}
