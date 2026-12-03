//! The `.crate` file of a build, read as data for the publish target
//! `crates.io`: what it holds, the header of the publish call written from
//! its manifest, and every hostile form it may take, each refused by name.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::GzEncoder;
use nebensound_repo::build::cargo_package::sha256;
use nebensound_repo::release::crate_file::{self, Limits};
use serde_json::json;
use tar::{EntryType, Header};
use tempfile::TempDir;

/// The manifest of a crate as Cargo packages it, with every field the header
/// takes.
const MANIFEST: &str = r#"[package]
edition = "2024"
rust-version = "1.98"
name = "case-lib"
version = "1.2.3"
authors = ["A. Author"]
description = "A crate."
documentation = "https://docs.example/case-lib"
homepage = "https://example.org"
readme = "README.md"
keywords = ["one", "two"]
categories = ["development-tools"]
license-file = "LICENCE"
repository = "https://github.example/case-lib"
links = "native"

[features]
default = ["fast"]
fast = []

[badges.maintenance]
status = "actively-developed"

[dependencies]
plain = "1"

[dependencies.renamed]
version = "^2.1"
package = "original"
features = ["x"]
optional = true
default-features = false

[dependencies.elsewhere]
version = "3"
registry-index = "https://other.example/index"

[dev-dependencies.tested]
version = "0.4"
default_features = false

[build-dependencies]
builder = "5"

[target."cfg(unix)".dependencies]
unixy = "6"

[target."cfg(unix)".dev-dependencies]
strange = 7
"#;

/// A tar entry: its path written into the header as it is, its kind and its
/// data.
fn entry(path: &[u8], kind: EntryType, data: &[u8]) -> (Header, Vec<u8>) {
    let mut header = Header::new_gnu();
    header.as_mut_bytes()[..path.len()].copy_from_slice(path);
    header.set_size(data.len() as u64);
    header.set_entry_type(kind);
    header.set_mode(0o644);
    if kind.is_symlink() || kind.is_hard_link() {
        header.set_link_name("case-lib-1.2.3/Cargo.toml").unwrap();
    }
    header.set_cksum();
    (header, data.to_vec())
}

/// A plain file.
fn file(path: &str, data: &str) -> (Header, Vec<u8>) {
    entry(path.as_bytes(), EntryType::Regular, data.as_bytes())
}

/// The gzip-compressed tar of these entries.
fn packed(entries: &[(Header, Vec<u8>)]) -> Vec<u8> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (header, data) in entries {
        builder.append(header, data.as_slice()).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

/// A folder with a file of these bytes named `name`.
fn written(name: &str, bytes: &[u8]) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    fs::write(&path, bytes).unwrap();
    (dir, path)
}

/// The entries of a good crate.
fn good() -> Vec<(Header, Vec<u8>)> {
    vec![
        file("case-lib-1.2.3/Cargo.toml", MANIFEST),
        file("case-lib-1.2.3/README.md", "# case-lib\n"),
        file("case-lib-1.2.3/src/lib.rs", "//! x\n"),
    ]
}

/// What reading the crate of these entries says, named as a build names it.
fn refused(entries: &[(Header, Vec<u8>)]) -> String {
    let (_dir, path) = written("case-lib-1.2.3.crate", &packed(entries));
    let problem = crate_file::read(&path, "1.2.3").expect_err("refused");
    let shown = format!("the crate {} ", path.display());
    problem.replace(&shown, "the crate ")
}

#[test]
fn a_crate_is_read_with_its_manifest_and_readme() {
    let bytes = packed(&good());
    let (_dir, path) = written("case-lib-1.2.3.crate", &bytes);

    let found = crate_file::read(&path, "1.2.3").unwrap();

    assert_eq!(found.name, "case-lib");
    assert_eq!(found.version, "1.2.3");
    assert_eq!(found.sha256, sha256(&bytes));
    assert_eq!(found.bytes, bytes);
    assert_eq!(
        found.readme,
        Some(("README.md".to_owned(), "# case-lib\n".to_owned()))
    );
    assert_eq!(found.manifest["package"]["links"].as_str(), Some("native"));
}

#[test]
fn the_header_holds_every_field_of_the_reference_filled_from_the_manifest() {
    let (_dir, path) = written("case-lib-1.2.3.crate", &packed(&good()));
    let found = crate_file::read(&path, "1.2.3").unwrap();
    let mut found = found;
    found.manifest["target"]["cfg(unix)"]
        .as_table_mut()
        .unwrap()
        .remove("dev-dependencies");

    let header = crate_file::metadata(&found).unwrap();

    let dependency = |name: &str, req: &str, kind: &str| {
        json!({
            "name": name, "version_req": req, "features": [], "optional": false,
            "default_features": true, "target": null, "kind": kind, "registry": null,
            "explicit_name_in_toml": null,
        })
    };
    let mut renamed = dependency("original", "^2.1", "normal");
    renamed["features"] = json!(["x"]);
    renamed["optional"] = json!(true);
    renamed["default_features"] = json!(false);
    renamed["explicit_name_in_toml"] = json!("renamed");
    let mut elsewhere = dependency("elsewhere", "3", "normal");
    elsewhere["registry"] = json!("https://other.example/index");
    let mut tested = dependency("tested", "0.4", "dev");
    tested["default_features"] = json!(false);
    let mut unixy = dependency("unixy", "6", "normal");
    unixy["target"] = json!("cfg(unix)");
    assert_eq!(
        header,
        json!({
            "name": "case-lib",
            "vers": "1.2.3",
            "deps": [
                elsewhere,
                dependency("plain", "1", "normal"),
                renamed,
                tested,
                dependency("builder", "5", "build"),
                unixy,
            ],
            "features": { "default": ["fast"], "fast": [] },
            "authors": ["A. Author"],
            "description": "A crate.",
            "documentation": "https://docs.example/case-lib",
            "homepage": "https://example.org",
            "readme": "# case-lib\n",
            "readme_file": "README.md",
            "keywords": ["one", "two"],
            "categories": ["development-tools"],
            "license": null,
            "license_file": "LICENCE",
            "repository": "https://github.example/case-lib",
            "badges": { "maintenance": { "status": "actively-developed" } },
            "links": "native",
            "rust_version": "1.98",
        })
    );
}

#[test]
fn a_bare_manifest_gives_empty_fields() {
    let manifest = "[package]\nname = \"case-lib\"\nversion = \"1.2.3\"\n";
    let (_dir, path) = written(
        "case-lib-1.2.3.crate",
        &packed(&[file("case-lib-1.2.3/Cargo.toml", manifest)]),
    );
    let found = crate_file::read(&path, "1.2.3").unwrap();
    assert_eq!(found.readme, None);

    let header = crate_file::metadata(&found).unwrap();

    assert_eq!(header["deps"], json!([]));
    assert_eq!(header["features"], json!({}));
    assert_eq!(header["badges"], json!({}));
    assert_eq!(header["readme"], json!(null));
    assert_eq!(header["readme_file"], json!(null));
    assert_eq!(header["authors"], json!([]));
    assert_eq!(header["license"], json!(null));
}

#[test]
fn a_dependency_without_a_version_requirement_is_named() {
    let (_dir, path) = written("case-lib-1.2.3.crate", &packed(&good()));
    let found = crate_file::read(&path, "1.2.3").unwrap();

    assert_eq!(
        crate_file::metadata(&found).unwrap_err(),
        "the dependency strange names no version requirement, and a published crate needs one"
    );
    let mut found = found;
    found.manifest["dependencies"]["plain"] = toml::Value::Table(toml::Table::new());
    assert_eq!(
        crate_file::dependencies(&found.manifest).unwrap_err(),
        "the dependency plain names no version requirement, and a published crate needs one"
    );
}

#[test]
fn the_body_carries_both_lengths_little_endian() {
    let header = json!({ "name": "x" });
    let body = crate_file::body(&header, b"crate");
    let text = header.to_string();
    let mut wanted = u32::try_from(text.len()).unwrap().to_le_bytes().to_vec();
    wanted.extend_from_slice(text.as_bytes());
    wanted.extend_from_slice(&5_u32.to_le_bytes());
    wanted.extend_from_slice(b"crate");
    assert_eq!(body, wanted);
}

#[test]
fn a_file_not_named_for_the_version_is_refused() {
    for name in [
        "case-lib-1.2.4.crate",
        "case-lib-1.2.3.tar.gz",
        "-1.2.3.crate",
        "a b%2F..-1.2.3.crate",
        "1lib-1.2.3.crate",
        "x.y-1.2.3.crate",
    ] {
        let (_dir, path) = written(name, b"");
        assert_eq!(
            crate_file::read(&path, "1.2.3").unwrap_err(),
            format!(
                "the artifact holds {name}, and a crate of 1.2.3 is named <name>-1.2.3.crate, its \
                 name an ASCII letter and then at most 63 ASCII letters, digits, `-` and `_`"
            )
        );
    }
    assert!(crate_file::valid_name(&"a".repeat(64)));
    assert!(!crate_file::valid_name(&"a".repeat(65)));
    assert!(crate_file::valid_name("A_b-9"));
}

#[test]
fn a_file_that_cannot_be_read_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("case-lib-1.2.3.crate");
    let problem = crate_file::read(&path, "1.2.3").unwrap_err();
    assert!(
        problem.starts_with(&format!("the crate {} cannot be read: ", path.display())),
        "{problem}"
    );
    fs::create_dir(&path).unwrap();
    let problem = crate_file::read(&path, "1.2.3").unwrap_err();
    assert!(problem.contains("cannot be read: "), "{problem}");
}

/// Small limits, so that a test can pass them.
const SMALL: Limits = Limits {
    file: 4096,
    unpacked: 8192,
    text: 100,
};

#[test]
fn an_absurd_size_is_refused_without_reading_on() {
    let (_dir, path) = written("case-lib-1.2.3.crate", &vec![0; 5000]);
    let problem = crate_file::read_within(&path, "1.2.3", SMALL).unwrap_err();
    assert!(
        problem.ends_with("cannot be read: it is larger than 4096 bytes"),
        "{problem}"
    );

    // Compressed small, unpacked far beyond the limit.
    let zeros = vec![0_u8; 20_000];
    let bomb = packed(&[entry(b"case-lib-1.2.3/zeros", EntryType::Regular, &zeros)]);
    assert!(bomb.len() < 4096);
    let (_dir, path) = written("case-lib-1.2.3.crate", &bomb);
    let problem = crate_file::read_within(&path, "1.2.3", SMALL).unwrap_err();
    assert!(
        problem.contains("cannot be read as a gzip-compressed tar: it is larger than 8192 bytes"),
        "{problem}"
    );

    // A manifest beyond what is read into memory.
    let long = format!("{MANIFEST}# {}\n", "x".repeat(200));
    let (_dir, path) = written(
        "case-lib-1.2.3.crate",
        &packed(&[file("case-lib-1.2.3/Cargo.toml", &long)]),
    );
    let problem = crate_file::read_within(&path, "1.2.3", SMALL).unwrap_err();
    assert!(
        problem.ends_with(
            "holds \"case-lib-1.2.3/Cargo.toml\", which cannot be read: it is larger than 100 \
             bytes"
        ),
        "{problem}"
    );
}

#[test]
fn what_is_no_gzip_compressed_tar_is_refused() {
    let (_dir, path) = written("case-lib-1.2.3.crate", b"no gzip at all");
    let problem = crate_file::read(&path, "1.2.3").unwrap_err();
    assert!(
        problem.contains("cannot be read as a gzip-compressed tar: "),
        "{problem}"
    );

    // An entry that claims more bytes than follow.
    let mut tar = Vec::new();
    let (header, _) = file("case-lib-1.2.3/Cargo.toml", &"x".repeat(5000));
    tar.extend_from_slice(header.as_bytes());
    tar.extend_from_slice(b"short");
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    gz.write_all(&tar).unwrap();
    let (_dir, path) = written("case-lib-1.2.3.crate", &gz.finish().unwrap());
    let problem = crate_file::read(&path, "1.2.3").unwrap_err();
    assert!(
        problem.contains("which cannot be read: ") || problem.contains("gzip-compressed tar"),
        "{problem}"
    );
}

#[test]
fn a_link_or_anything_but_a_plain_file_is_refused() {
    let link = |kind| {
        let mut entries = good();
        entries.push(entry(b"case-lib-1.2.3/link", kind, b""));
        refused(&entries)
    };
    assert_eq!(
        link(EntryType::Symlink),
        "the crate holds \"case-lib-1.2.3/link\", which is a link"
    );
    assert_eq!(
        link(EntryType::Link),
        "the crate holds \"case-lib-1.2.3/link\", which is a link"
    );
    assert_eq!(
        link(EntryType::Directory),
        "the crate holds \"case-lib-1.2.3/link\", which is no plain file"
    );
    assert_eq!(
        link(EntryType::Fifo),
        "the crate holds \"case-lib-1.2.3/link\", which is no plain file"
    );
}

#[test]
fn an_entry_outside_the_folder_of_the_crate_is_refused() {
    for path in [
        "other-1.2.3/Cargo.toml",
        "case-lib-1.2.3",
        "case-lib-1.2.3/../evil",
        "case-lib-1.2.3/./x",
        "case-lib-1.2.3//x",
        "/case-lib-1.2.3/x",
        "case-lib-1.2.3/a\u{1}b",
    ] {
        let mut entries = vec![file(path, "x")];
        entries.extend(good());
        assert_eq!(
            refused(&entries),
            format!(
                "the crate holds {path:?}, which does not lie inside case-lib-1.2.3/ as a plain \
                 path"
            )
        );
    }
    let entries = vec![entry(b"case-lib-1.2.3/\xff", EntryType::Regular, b"x")];
    assert_eq!(
        refused(&entries),
        "the crate holds an entry whose path is no UTF-8"
    );
}

#[test]
fn two_entries_of_one_path_and_two_manifests_are_refused() {
    let mut entries = good();
    entries.push(file("case-lib-1.2.3/Cargo.toml", MANIFEST));
    assert_eq!(
        refused(&entries),
        "the crate holds \"case-lib-1.2.3/Cargo.toml\" twice"
    );
}

#[test]
fn a_manifest_that_is_missing_or_no_toml_or_of_another_package_is_refused() {
    let (_dir, path) = written(
        "case-lib-1.2.3.crate",
        &packed(&[file("case-lib-1.2.3/src/lib.rs", "")]),
    );
    assert_eq!(
        crate_file::read(&path, "1.2.3").unwrap_err(),
        format!(
            "the crate {} holds no case-lib-1.2.3/Cargo.toml",
            path.display()
        )
    );

    let (_dir, path) = written(
        "case-lib-1.2.3.crate",
        &packed(&[file("case-lib-1.2.3/Cargo.toml", "[package")]),
    );
    let problem = crate_file::read(&path, "1.2.3").unwrap_err();
    assert!(
        problem.starts_with(&format!(
            "the case-lib-1.2.3/Cargo.toml in the crate {} is no TOML: ",
            path.display()
        )),
        "{problem}"
    );

    for manifest in [
        "[package]\nname = \"other\"\nversion = \"1.2.3\"\n",
        "[package]\nname = \"case-lib\"\nversion = \"1.2.4\"\n",
        "x = 1\n",
    ] {
        let (_dir, path) = written(
            "case-lib-1.2.3.crate",
            &packed(&[file("case-lib-1.2.3/Cargo.toml", manifest)]),
        );
        let problem = crate_file::read(&path, "1.2.3").unwrap_err();
        assert!(
            problem.ends_with("and the file is named for case-lib at 1.2.3"),
            "{problem}"
        );
    }
    let (_dir, path) = written(
        "case-lib-1.2.3.crate",
        &packed(&[file("case-lib-1.2.3/Cargo.toml", "x = 1\n")]),
    );
    assert!(
        crate_file::read(&path, "1.2.3")
            .unwrap_err()
            .contains("names the package <none> at <none>")
    );
}

#[test]
fn a_readme_that_is_missing_or_no_utf8_is_refused() {
    let (_dir, path) = written(
        "case-lib-1.2.3.crate",
        &packed(&[file("case-lib-1.2.3/Cargo.toml", MANIFEST)]),
    );
    assert_eq!(
        crate_file::read(&path, "1.2.3").unwrap_err(),
        format!(
            "the manifest of the crate {} names the readme README.md, and the crate holds no \
             case-lib-1.2.3/README.md",
            path.display()
        )
    );

    let entries = vec![
        file("case-lib-1.2.3/Cargo.toml", MANIFEST),
        entry(b"case-lib-1.2.3/README.md", EntryType::Regular, b"\xff\xfe"),
    ];
    assert_eq!(
        refused(&entries),
        "the crate holds \"case-lib-1.2.3/README.md\", which is no UTF-8"
    );

    // The readme is found by the path the manifest names, `./` or not.
    let manifest = MANIFEST.replace("readme = \"README.md\"", "readme = \"./docs/R.md\"");
    let (_dir, path) = written(
        "case-lib-1.2.3.crate",
        &packed(&[
            file("case-lib-1.2.3/docs/R.md", "read me"),
            file("case-lib-1.2.3/Cargo.toml", &manifest),
        ]),
    );
    let found = crate_file::read(&path, "1.2.3").unwrap();
    assert_eq!(
        found.readme,
        Some(("./docs/R.md".to_owned(), "read me".to_owned()))
    );
}

#[test]
fn nothing_is_written_beside_the_crate() {
    let (dir, path) = written("case-lib-1.2.3.crate", &packed(&good()));
    crate_file::read(&path, "1.2.3").unwrap();
    let names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["case-lib-1.2.3.crate"]);
    assert!(!Path::new("case-lib-1.2.3").exists());
}

/// The gzip of these bytes as they are.
fn gzipped(bytes: &[u8]) -> Vec<u8> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    gz.write_all(bytes).unwrap();
    gz.finish().unwrap()
}

/// The tar of these entries, uncompressed.
fn tarred(entries: &[(Header, Vec<u8>)]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for (header, data) in entries {
        builder.append(header, data.as_slice()).unwrap();
    }
    builder.into_inner().unwrap()
}

#[test]
fn a_second_manifest_in_other_capitals_is_refused() {
    let mut entries = good();
    entries.push(file("case-lib-1.2.3/cargo.toml", MANIFEST));
    assert_eq!(
        refused(&entries),
        "the crate holds two manifests, case-lib-1.2.3/Cargo.toml and case-lib-1.2.3/cargo.toml, \
         which a reader could take differently"
    );
    // One deeper down is a file like any other.
    let mut entries = good();
    entries.push(file("case-lib-1.2.3/sub/cargo.toml", ""));
    let (_dir, path) = written("case-lib-1.2.3.crate", &packed(&entries));
    assert!(crate_file::read(&path, "1.2.3").is_ok());
}

#[test]
fn the_file_is_read_to_its_last_byte() {
    // Data after the end of the archive.
    let mut tar = tarred(&good());
    tar.extend_from_slice(b"hidden");
    let (_dir, path) = written("case-lib-1.2.3.crate", &gzipped(&tar));
    assert_eq!(
        crate_file::read(&path, "1.2.3").unwrap_err(),
        format!(
            "the crate {} holds data after the end of its archive",
            path.display()
        )
    );
    // Zeros that pad it are no data.
    let mut tar = tarred(&good());
    tar.extend_from_slice(&[0; 10240]);
    let (_dir, path) = written("case-lib-1.2.3.crate", &gzipped(&tar));
    assert!(crate_file::read(&path, "1.2.3").is_ok());

    // A second compressed stream, with a whole second crate in it.
    let mut bytes = packed(&good());
    bytes.extend_from_slice(&packed(&[file("case-lib-1.2.3/Cargo.toml", "evil = 1\n")]));
    let (_dir, path) = written("case-lib-1.2.3.crate", &bytes);
    assert_eq!(
        crate_file::read(&path, "1.2.3").unwrap_err(),
        format!(
            "the crate {} holds a second compressed stream after its first",
            path.display()
        )
    );
    // Garbage after the stream as well.
    let mut bytes = packed(&good());
    bytes.extend_from_slice(b"x");
    let (_dir, path) = written("case-lib-1.2.3.crate", &bytes);
    assert!(
        crate_file::read(&path, "1.2.3")
            .unwrap_err()
            .contains("second compressed stream")
    );

    // A stream whose trailer is cut off.
    let mut bytes = packed(&good());
    bytes.truncate(bytes.len() - 4);
    let (_dir, path) = written("case-lib-1.2.3.crate", &bytes);
    let problem = crate_file::read(&path, "1.2.3").unwrap_err();
    assert!(
        problem.contains("cannot be read as a gzip-compressed tar"),
        "{problem}"
    );

    // Unpacked past the limit only after the end of the archive.
    let mut tar = tarred(&good());
    tar.extend_from_slice(&vec![0; 20_000]);
    let (_dir, path) = written("case-lib-1.2.3.crate", &gzipped(&tar));
    let small = Limits {
        file: 1 << 20,
        unpacked: tar.len() as u64 - 15_000,
        text: 1 << 20,
    };
    let problem = crate_file::read_within(&path, "1.2.3", small).unwrap_err();
    assert!(problem.contains("it is larger than"), "{problem}");
}

#[test]
fn renamed_entries_special_kinds_and_absurd_sizes_are_refused() {
    // A GNU long name that leads out of the folder of the crate.
    let mut builder = tar::Builder::new(Vec::new());
    let long = format!("case-lib-1.2.3/{}/../../../evil", "a".repeat(120));
    let mut header = Header::new_gnu();
    header.set_size(1);
    header.set_mode(0o644);
    builder.append_data(&mut header, &long, &b"x"[..]).unwrap();
    for (header, data) in good() {
        builder.append(&header, data.as_slice()).unwrap();
    }
    let (_dir, path) = written(
        "case-lib-1.2.3.crate",
        &gzipped(&builder.into_inner().unwrap()),
    );
    let problem = crate_file::read(&path, "1.2.3").unwrap_err();
    assert!(
        problem.contains("does not lie inside case-lib-1.2.3/"),
        "{problem}"
    );

    // A PAX header that renames the next entry out of the folder.
    let record = "29 path=case-lib-1.2.3/../ev\n";
    assert_eq!(record.len(), 29);
    let mut entries = vec![entry(b"PaxHeader", EntryType::XHeader, record.as_bytes())];
    entries.push(file("case-lib-1.2.3/README.md", "x"));
    entries.extend(good());
    let problem = refused(&entries);
    assert!(
        problem.contains("does not lie inside case-lib-1.2.3/"),
        "{problem}"
    );

    // A PAX global header and a GNU sparse entry are no plain files.
    for kind in [EntryType::XGlobalHeader, EntryType::GNUSparse] {
        let mut entries = vec![entry(b"case-lib-1.2.3/odd", kind, b"")];
        entries.extend(good());
        let problem = refused(&entries);
        assert!(
            problem.contains("which is no plain file") || problem.contains("cannot be read"),
            "{kind:?}: {problem}"
        );
    }

    // A size field far beyond what follows.
    let (mut header, _) = file("case-lib-1.2.3/big", "");
    header.set_size(u64::MAX / 2);
    header.set_cksum();
    let mut tar = header.as_bytes().to_vec();
    tar.extend_from_slice(&[0; 1024]);
    let (_dir, path) = written("case-lib-1.2.3.crate", &gzipped(&tar));
    let problem = crate_file::read(&path, "1.2.3").unwrap_err();
    assert!(
        problem.contains("cannot be read as a gzip-compressed tar"),
        "{problem}"
    );

    // A manifest with a key twice is no TOML.
    let twice = format!("{MANIFEST}\n[package]\nname = \"x\"\n");
    let (_dir, path) = written(
        "case-lib-1.2.3.crate",
        &packed(&[file("case-lib-1.2.3/Cargo.toml", &twice)]),
    );
    assert!(
        crate_file::read(&path, "1.2.3")
            .unwrap_err()
            .contains("is no TOML")
    );
}

#[test]
fn a_backslash_in_a_path_is_refused() {
    let mut entries = vec![file("case-lib-1.2.3/sub\\..\\Cargo.toml", "x")];
    entries.extend(good());
    assert_eq!(
        refused(&entries),
        "the crate holds \"case-lib-1.2.3/sub\\\\..\\\\Cargo.toml\", whose path holds a \
         backslash, which a reader could take for a separator"
    );
}
