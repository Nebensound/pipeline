//! `nebensound-repo build asciidoctor`: the pages of the `AsciiDoc` documents of
//! one unit, built into a site, run from the tool.
//!
//! No real Asciidoctor runs here. Node.js is a shell script that prints how it
//! was called and what it was handed, and acts the way the fixture tells it:
//! it writes the results the fixture wrote, with `ROOT` replaced by the folder
//! it runs in, and the pages the fixture wrote into the folder of the job, or a
//! symbolic link there in place of the first page. That
//! the real Asciidoctor.js builds the pages is shown by the cases of the build,
//! which `cargo xtask check --all` runs through `build`. Hence Unix only: the
//! gate runs on Linux.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use nebensound_repo::Register;
use nebensound_repo::build::asciidoctor::{TAR, artifact, pack, page, pages, unversioned};
use nebensound_repo::build::{self, Build, Context, Machine};
use nebensound_repo::console::Console;
use nebensound_repo::files;
use nebensound_repo::names::VersionWriterName;
use nebensound_repo::output::Output;
use nebensound_repo::path::RelativePath;
use nebensound_repo::repository::Repository;
use nebensound_repo::run::asciidoc::Document;
use nebensound_repo::setup::Environment;
use nebensound_repo::setup::find;
use support::{Git, call_with, program::executable};
use tempfile::TempDir;

/// Node.js: its version, or the script it is handed run the way the fixture
/// says.
const NODE: &str = r#"#!/bin/sh
here=$(cd "$(dirname "$0")/.." && pwd -P)
if [ "$1" = "--version" ]; then echo v24.0.0; exit 0; fi
echo "node $1 $2 TOOLS=$TOOLS"
echo "job: $(cat "$JOB")"
[ -f "$here/fails" ] && { echo "node: it failed" >&2; exit 3; }
pages=$(sed -n 's/.*"pages":"\([^"]*\)".*/\1/p' "$JOB")
[ -d "$here/converted" ] && cp "$here"/converted/* "$pages"/
[ -f "$here/linked" ] && ln -s nowhere.html "$pages/0.html"
[ -f "$here/results" ] && sed "s#ROOT#$PWD#g" "$here/results" > "$RESULTS"
exit 0
"#;

/// The declaration of the fixture: the repository checks its `AsciiDoc`
/// documents and stylesheets, `site` below it builds asciidoctor, and an
/// `[[exclude]]` takes a draft out of the check.
const DECLARATION: &str = r#"[repo]
audience = "public"
pipeline = { check = ["asciidoc", "css"] }

[component.site]
path     = "site"
pipeline = { build = "asciidoctor" }

[[exclude]]
path   = "site/draft.adoc"
reason = "a draft with placeholders, not yet a document"
"#;

/// A repository with one commit, Node.js, a pinned Asciidoctor.js and what
/// Node.js is told.
struct Fixture {
    base: TempDir,
    git: Git,
}

/// How one build is called.
struct Call {
    unit: &'static str,
    version: Option<&'static str>,
    /// The version writers the unit selects.
    writers: &'static [&'static str],
    root: Option<PathBuf>,
    temp: Option<PathBuf>,
    outputs: Option<PathBuf>,
}

impl Call {
    fn of(unit: &'static str) -> Self {
        Self {
            unit,
            version: Some("1.2.3-pr.4"),
            writers: &[],
            root: None,
            temp: None,
            outputs: None,
        }
    }
}

impl Fixture {
    /// The unit `site` with one document, a stylesheet and a file of another
    /// unit, Node.js on the search path and Asciidoctor.js pinned.
    fn new() -> Self {
        let base = tempfile::tempdir().unwrap();
        executable(&base.path().join("bin/node"), NODE);
        let utilities = base.path().join("utilities");
        fs::create_dir_all(&utilities).unwrap();
        let computer = std::env::var_os("PATH").unwrap_or_default();
        for utility in ["cat", "cp", "dirname", "ln", "sed"] {
            let found = find::search(utility, &computer, false).unwrap();
            std::os::unix::fs::symlink(found, utilities.join(utility)).unwrap();
        }
        fs::create_dir_all(base.path().join("tmp")).unwrap();
        let fixture = Self {
            base,
            git: Git::new(),
        };
        fixture.pin();
        fixture.git.write(&[
            (".nebensound/repo.toml", DECLARATION),
            ("site/report.adoc", "= Report\n"),
            ("site/report.css", "body { color: #234; }\n"),
            ("outside.adoc", "= Outside\n"),
        ]);
        fixture.git.commit("chore: start");
        fixture
    }

    /// Asciidoctor.js, pinned in the tool's folder.
    fn pin(&self) {
        let folder = self.folder();
        executable(
            &folder.join("node_modules/asciidoctor/package.json"),
            "{}\n",
        );
        fs::write(folder.join(find::MARK), "").unwrap();
    }

    /// The folder of the pinned Asciidoctor.js.
    fn folder(&self) -> PathBuf {
        self.base().join("cache/programs/asciidoctor/4.4.0")
    }

    fn root(&self) -> PathBuf {
        fs::canonicalize(self.git.path()).unwrap()
    }

    fn base(&self) -> PathBuf {
        fs::canonicalize(self.base.path()).unwrap()
    }

    /// Writes a file that tells Node.js what to do.
    fn mark(&self, name: &str, content: &str) -> &Self {
        let path = self.base().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
        self
    }

    /// The results Node.js writes, `ROOT` standing for the repository root.
    fn results(&self, documents: &str) -> &Self {
        self.mark("results", &format!("{{\"documents\":[{documents}]}}"))
    }

    /// The pages Node.js writes, by their place in the job.
    fn converted(&self, pages: &[&str]) -> &Self {
        for (index, page) in pages.iter().enumerate() {
            self.mark(&format!("converted/{index}.html"), page);
        }
        self
    }

    /// Builds as `call` says: the exit code and what it printed.
    fn run(&self, call: &Call) -> (u8, String) {
        self.run_with(call, &self.base().join("bin"))
    }

    /// [`Self::run`] with Node.js looked for in `bin`.
    fn run_with(&self, call: &Call, bin: &std::path::Path) -> (u8, String) {
        let root = call.root.clone().unwrap_or_else(|| self.root());
        let repository = Repository::at(&root);
        // What the check asciidoc covers below the unit, as the tool hands
        // it to the build, read off the fixture's own repository.
        let analysis = Repository::at(self.root())
            .analyse_files(&support::central())
            .unwrap();
        let unit = RelativePath::new(call.unit).unwrap();
        let covered = |check: &str| -> Vec<RelativePath> {
            files::covered(&analysis, check, &unit)
                .into_iter()
                .cloned()
                .collect()
        };
        let search_path =
            std::env::join_paths([bin.to_path_buf(), self.base().join("utilities")]).unwrap();
        let outputs = call
            .outputs
            .clone()
            .unwrap_or_else(|| self.base().join("outputs"));
        let temp = call.temp.clone().unwrap_or_else(|| self.base().join("tmp"));
        let variables = BTreeMap::from([(
            "GITHUB_OUTPUT".to_owned(),
            outputs.to_string_lossy().into_owned(),
        )]);
        let read = |name: &str| variables.get(name).cloned();
        let mut env = Environment::current();
        env.search_path.clone_from(&search_path);
        env.folder = Some(self.base().join("cache"));
        let register = Register::builtin().unwrap();
        let machine = Machine {
            os: "linux".to_owned(),
            arch: "x86_64".to_owned(),
            processes: PathBuf::from("/proc"),
            patience: Duration::from_secs(1),
            interval: Duration::from_millis(5),
            answer: Duration::from_secs(5),
        };
        let writers: Vec<VersionWriterName> = call
            .writers
            .iter()
            .map(|name| VersionWriterName::new(name).unwrap())
            .collect();
        let context = Context {
            repository: &repository,
            covered: &covered,
            root: &root,
            search_path: &search_path,
            temp: &temp,
            variables: &read,
            register: &register,
            env: &env,
            machine: &machine,
            component: Some("site"),
            version: call.version,
            writers: &writers,
        };
        let mut out = Vec::new();
        let mut console = Console::new(&mut out, true);
        let code = build::run(
            &context,
            Build::Asciidoctor,
            &RelativePath::new(call.unit).unwrap(),
            &mut console,
        );
        let code = console.end(code);
        (code, String::from_utf8(out).unwrap())
    }

    fn build(&self) -> (u8, String) {
        self.run(&Call::of("site"))
    }

    fn outputs(&self) -> String {
        fs::read_to_string(self.base().join("outputs")).unwrap_or_default()
    }

    /// The one file of the site, as the outputs name it.
    fn tar(&self) -> PathBuf {
        let outputs = self.outputs();
        let path = outputs
            .lines()
            .find_map(|line| line.strip_prefix("path="))
            .unwrap();
        PathBuf::from(path)
    }
}

/// One entry of a tar: its path, its kind, its mode, its time, its owner and
/// group with their names, and what it holds.
#[derive(Debug, PartialEq, Eq)]
struct Held {
    path: String,
    kind: tar::EntryType,
    mode: u32,
    mtime: u64,
    owner: (u64, u64, String, String),
    content: String,
}

/// Every entry of the tar `bytes`, in its order.
fn entries(bytes: &[u8]) -> Vec<Held> {
    let mut archive = tar::Archive::new(bytes);
    archive
        .entries()
        .unwrap()
        .map(|entry| {
            let mut entry = entry.unwrap();
            let header = entry.header().clone();
            let mut content = String::new();
            std::io::Read::read_to_string(&mut entry, &mut content).unwrap();
            let name = |name: Option<&[u8]>| String::from_utf8(name.unwrap().to_vec()).unwrap();
            Held {
                path: String::from_utf8(header.path_bytes().into_owned()).unwrap(),
                kind: header.entry_type(),
                mode: header.mode().unwrap(),
                mtime: header.mtime().unwrap(),
                owner: (
                    header.uid().unwrap(),
                    header.gid().unwrap(),
                    name(header.username_bytes()),
                    name(header.groupname_bytes()),
                ),
                content,
            }
        })
        .collect()
}

/// The paths and contents of the entries of the tar `bytes`, a folder with
/// `/` behind its path, after each entry is held to the form of a site: a file
/// or a folder, with the time 0, the owner and group 0 without names, and the
/// mode `644` for a file and `755` for a folder.
fn site(bytes: &[u8]) -> Vec<(String, String)> {
    entries(bytes)
        .into_iter()
        .map(|held| {
            assert_eq!(held.mtime, 0, "{held:?}");
            assert_eq!(held.owner, (0, 0, String::new(), String::new()), "{held:?}");
            match held.kind {
                tar::EntryType::Regular => {
                    assert_eq!(held.mode, 0o644, "{held:?}");
                    (held.path, held.content)
                }
                tar::EntryType::Directory => {
                    assert_eq!(held.mode, 0o755, "{held:?}");
                    (format!("{}/", held.path), held.content)
                }
                _ => panic!("neither a file nor a folder: {held:?}"),
            }
        })
        .collect()
}

/// [`site`] without the contents.
fn paths(bytes: &[u8]) -> Vec<String> {
    site(bytes).into_iter().map(|(path, _)| path).collect()
}

/// One document of the results, without an include or a message.
fn document(file: &str) -> String {
    format!("{{\"file\":\"{file}\",\"includes\":[],\"failed\":null,\"messages\":[]}}")
}

/// A value of `revnumber` as JSON: `null` where it is not set.
fn json(value: Option<&str>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| format!("\"{value}\""))
}

/// One document of the results, without an include or a message, to which
/// Asciidoctor gave a header with a title, with the attribute `revnumber`
/// after loading and after converting.
fn titled(file: &str, revnumber: Option<&str>, converted: Option<&str>) -> String {
    format!(
        "{{\"file\":\"{file}\",\"includes\":[],\"failed\":null,\"messages\":[],\"asks\":[],\
         \"titled\":true,\"revnumber\":{},\"converted\":{}}}",
        json(revnumber),
        json(converted)
    )
}

/// What Asciidoctor gave for one document of a page, held only to its
/// version: whether it has a header with a title, and the attribute
/// `revnumber` after loading and after converting.
fn header(file: &str, titled: bool, revnumber: Option<&str>, converted: Option<&str>) -> Document {
    Document {
        file: file.to_owned(),
        includes: Vec::new(),
        failed: None,
        messages: Vec::new(),
        asks: Vec::new(),
        titled,
        revnumber: revnumber.map(str::to_owned),
        converted: converted.map(str::to_owned),
    }
}

fn has(text: &str, line: &str) {
    assert!(
        text.lines().any(|found| found == line),
        "no line {line:?} in\n{text}"
    );
}

#[test]
fn the_artifact_carries_the_path_the_version_and_the_commit() {
    assert_eq!(
        artifact("docs/site", "1.2.3-pr.4", "abc"),
        "site-docs%2Fsite@1.2.3-pr.4@abc"
    );
    assert_eq!(artifact(".", "1.2.3", "abc"), "site-.@1.2.3@abc");
}

#[test]
fn a_page_takes_the_place_of_the_extension_of_its_document() {
    assert_eq!(page("report.adoc"), "report.html");
    assert_eq!(page("docs/guide.asciidoc"), "docs/guide.html");
    assert_eq!(page("docs/a.b.adoc"), "docs/a.b.html");
    assert_eq!(page("NOTES"), "NOTES.html");
    assert_eq!(page("docs/.hidden"), "docs/.hidden.html");
}

#[test]
fn one_document_becomes_the_front_page_whatever_it_is_called() {
    assert_eq!(
        pages("site", &["docs/report.adoc"]).unwrap(),
        [("docs/report.adoc", "index.html".to_owned())]
    );
}

#[test]
fn of_several_documents_each_becomes_a_page_and_index_adoc_the_front_page() {
    assert_eq!(
        pages("site", &["guide/sowing.adoc", "index.adoc"]).unwrap(),
        [
            ("guide/sowing.adoc", "guide/sowing.html".to_owned()),
            ("index.adoc", "index.html".to_owned()),
        ]
    );
}

#[test]
fn several_documents_without_index_adoc_at_the_root_have_no_front_page() {
    assert_eq!(
        pages("site", &["guide/index.adoc", "sowing.adoc"]).unwrap_err(),
        "'site' builds 2 documents, and none of them is index.adoc at its root: a site of \
         several pages has the page of index.adoc as its front page, index.html."
    );
}

#[test]
fn two_documents_cannot_become_one_page() {
    assert_eq!(
        pages("site", &["index.adoc", "notes.adoc", "notes.asciidoc"]).unwrap_err(),
        "'notes.adoc' and 'notes.asciidoc' of 'site' would both become the page notes.html."
    );
}

#[test]
fn the_one_document_of_a_unit_becomes_its_front_page() {
    let fixture = Fixture::new();
    fixture
        .results(&document("site/report.adoc"))
        .converted(&["<p>The report.</p>\n"]);
    let (code, text) = fixture.build();
    assert_eq!(code, 0, "{text}");
    // Node.js runs the script of the check on the pinned copy, with the
    // documents of the unit alone and the folder the pages go to.
    has(
        &text,
        &format!(
            "node --input-type=module --eval TOOLS={}",
            fixture.folder().display()
        ),
    );
    let job = text
        .lines()
        .find_map(|line| line.strip_prefix("job: "))
        .unwrap();
    assert!(
        job.starts_with("{\"files\":[\"site/report.adoc\"],\"pages\":\""),
        "{job}"
    );
    has(&text, "report.adoc -> index.html");
    has(&text, "The site of 'site' holds 1 page(s).");
    has(&text, "The site of 'site' is packed into artifact.tar.");
    let commit = fixture.git.head();
    let tar = fixture.tar();
    assert_eq!(
        fixture.outputs(),
        format!(
            "artifact=site-site@1.2.3-pr.4@{commit}\npath={}\n",
            tar.display()
        )
    );
    // The build leaves one file, the tar, where it made it: the pages
    // Asciidoctor wrote and the folder of the site are gone.
    assert!(tar.starts_with(fixture.base().join("tmp")), "{tar:?}");
    assert_eq!(tar.file_name().unwrap(), TAR);
    let left: Vec<String> = fs::read_dir(tar.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, [TAR]);
    let bytes = fs::read(&tar).unwrap();
    has(
        &text,
        &format!(
            "{}  {}",
            nebensound_repo::build::cargo_package::sha256(&bytes),
            tar.display()
        ),
    );
    // The tar holds the page and nothing else.
    assert_eq!(
        site(&bytes),
        [("index.html".to_owned(), "<p>The report.</p>\n".to_owned())]
    );
}

#[test]
fn several_documents_become_pages_at_their_paths_and_a_part_becomes_none() {
    let fixture = Fixture::new();
    fixture.git.write(&[
        ("site/index.adoc", "= Index\n"),
        ("site/guide/sowing.adoc", "= Sowing\n"),
        ("site/parts/beds.adoc", "=== Beds\n"),
    ]);
    fixture.git.commit("feat: pages");
    // In path order: guide/sowing, index, parts/beds, report. The index
    // includes the part whole, so the part gets no page.
    fixture
        .results(&[
            document("site/guide/sowing.adoc"),
            "{\"file\":\"site/index.adoc\",\"includes\":[{\"name\":\"parts/beds\",\"whole\":true}],\
             \"failed\":null,\"messages\":[]}"
                .to_owned(),
            "{\"file\":\"site/parts/beds.adoc\",\"includes\":[],\"failed\":null,\"messages\":[\
             {\"severity\":\"WARN\",\"text\":\"section title out of sequence\",\"file\":null,\
             \"line\":null}]}"
                .to_owned(),
            document("site/report.adoc"),
        ]
        .join(","))
        .converted(&["sowing\n", "index\n", "beds\n", "report\n"]);
    let (code, text) = fixture.build();
    assert_eq!(code, 0, "{text}");
    has(&text, "guide/sowing.adoc -> guide/sowing.html");
    has(&text, "index.adoc -> index.html");
    has(&text, "report.adoc -> report.html");
    // Each folder before what it holds, and no folder of a part that became
    // no page.
    let held = site(&fs::read(fixture.tar()).unwrap());
    assert_eq!(
        held,
        [
            ("guide/", ""),
            ("guide/sowing.html", "sowing\n"),
            ("index.html", "index\n"),
            ("report.html", "report\n"),
        ]
        .map(|(path, content)| (path.to_owned(), content.to_owned()))
    );
}

#[test]
fn a_page_below_a_hidden_folder_and_one_the_upload_would_refuse_are_in_the_tar() {
    // A file whose name holds `:` cannot be checked out on every system, so
    // it is not kept in a case of this repository.
    let fixture = Fixture::new();
    fixture.git.write(&[
        ("site/index.adoc", "= Index\n"),
        ("site/.drafts/sowing.adoc", "= Sowing\n"),
        ("site/notes:2026.adoc", "= Notes\n"),
    ]);
    fixture.git.commit("feat: pages");
    let job_files = "[\"site/.drafts/sowing.adoc\",\"site/index.adoc\",\"site/notes:2026.adoc\",\
                     \"site/report.adoc\"]";
    fixture
        .results(
            &[
                "site/.drafts/sowing.adoc",
                "site/index.adoc",
                "site/notes:2026.adoc",
                "site/report.adoc",
            ]
            .map(document)
            .join(","),
        )
        .converted(&["sowing\n", "index\n", "notes\n", "report\n"]);
    let (code, text) = fixture.build();
    assert_eq!(code, 0, "{text}");
    let job = text
        .lines()
        .find_map(|line| line.strip_prefix("job: "))
        .unwrap();
    assert!(
        job.starts_with(&format!("{{\"files\":{job_files},")),
        "{job}"
    );
    assert_eq!(
        paths(&fs::read(fixture.tar()).unwrap()),
        [
            ".drafts/",
            ".drafts/sowing.html",
            "index.html",
            "notes:2026.html",
            "report.html"
        ]
    );
}

#[test]
fn the_same_pages_give_the_same_bytes() {
    let fixture = Fixture::new();
    fixture.git.write(&[
        ("site/index.adoc", "= Index\n"),
        ("site/guide/sowing.adoc", "= Sowing\n"),
    ]);
    fixture.git.commit("feat: pages");
    fixture
        .results(
            &[
                "site/guide/sowing.adoc",
                "site/index.adoc",
                "site/report.adoc",
            ]
            .map(document)
            .join(","),
        )
        .converted(&["sowing\n", "index\n", "report\n"]);
    let (code, text) = fixture.build();
    assert_eq!(code, 0, "{text}");
    let first = fs::read(fixture.tar()).unwrap();
    // A second build, later and into a folder of its own.
    std::thread::sleep(Duration::from_millis(1100));
    fs::remove_file(fixture.base().join("outputs")).unwrap();
    let (code, text) = fixture.build();
    assert_eq!(code, 0, "{text}");
    let second = fs::read(fixture.tar()).unwrap();
    assert_eq!(first, second);
    assert_eq!(
        paths(&first),
        ["guide/", "guide/sowing.html", "index.html", "report.html"]
    );
}

#[test]
fn the_tar_holds_nothing_but_files_and_folders() {
    // A hard link goes in as the file it names, with what it holds; a
    // symbolic link fails by its path in the site. The modes are the fixed
    // ones whatever the folder holds, and a path longer than the name of a
    // ustar header, split between its prefix and its name, reads back whole.
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let deep = format!("{}/{}", "a".repeat(60), "b".repeat(60));
    fs::create_dir_all(root.join("guide")).unwrap();
    fs::create_dir_all(root.join(&deep)).unwrap();
    fs::write(root.join("index.html"), "index\n").unwrap();
    fs::write(root.join(&deep).join("page.html"), "deep\n").unwrap();
    fs::hard_link(root.join("index.html"), root.join("guide/again.html")).unwrap();
    fs::set_permissions(root.join("index.html"), fs::Permissions::from_mode(0o600)).unwrap();
    fs::set_permissions(root.join("guide"), fs::Permissions::from_mode(0o700)).unwrap();
    let a = "a".repeat(60);
    assert_eq!(
        site(&pack(root).unwrap()),
        [
            (format!("{a}/"), ""),
            (format!("{deep}/"), ""),
            (format!("{deep}/page.html"), "deep\n"),
            ("guide/".to_owned(), ""),
            ("guide/again.html".to_owned(), "index\n"),
            ("index.html".to_owned(), "index\n"),
        ]
        .map(|(path, content)| (path, content.to_owned()))
    );
    // A path the ustar format cannot hold fails by its path, rather than
    // going in behind an extra entry of GNU's.
    let long = format!("guide/{}.html", "n".repeat(120));
    fs::write(root.join(&long), "long\n").unwrap();
    let refused = pack(root).unwrap_err().to_string();
    assert!(
        refused.starts_with(&format!(
            "{long} cannot be named in a tar in the ustar format: "
        )),
        "{refused}"
    );
    fs::remove_file(root.join(&long)).unwrap();
    std::os::unix::fs::symlink("../index.html", root.join("guide/linked.html")).unwrap();
    assert_eq!(
        pack(root).unwrap_err().to_string(),
        "guide/linked.html is neither a file nor a folder, and a site holds nothing else"
    );
}

#[test]
fn anything_but_files_and_folders_in_the_site_fails_the_build_by_name() {
    let fixture = Fixture::new();
    fixture
        .results(&document("site/report.adoc"))
        .mark("linked", "");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(&text, "report.adoc -> index.html");
    has(
        &text,
        "::error::The site of 'site' cannot be packed into artifact.tar: index.html is neither a \
         file nor a folder, and a site holds nothing else",
    );
    has(&text, "Pack the site: failed");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn the_documents_of_the_repository_itself_are_all_below_the_root() {
    let fixture = Fixture::new();
    fixture
        .results(&["outside.adoc", "site/report.adoc"].map(document).join(","))
        .converted(&["outside\n", "report\n"]);
    let (code, text) = fixture.run(&Call::of("."));
    assert_eq!(code, 1, "{text}");
    let job = text
        .lines()
        .find_map(|line| line.strip_prefix("job: "))
        .unwrap();
    assert!(
        job.starts_with("{\"files\":[\"outside.adoc\",\"site/report.adoc\"],"),
        "{job}"
    );
    has(
        &text,
        "::error::'.' builds 2 documents, and none of them is index.adoc at its root: a site of \
         several pages has the page of index.adoc as its front page, index.html.",
    );
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn every_message_asciidoctor_logs_for_a_document_built_fails_the_build() {
    let fixture = Fixture::new();
    fixture.results(
        "{\"file\":\"site/report.adoc\",\"includes\":[],\"failed\":null,\"messages\":[\
         {\"severity\":\"INFO\",\"text\":\"possible invalid reference: nowhere\",\"file\":null,\
         \"line\":null},\
         {\"severity\":\"WARN\",\"text\":\"image to embed not found or not readable: \
         ROOT/site/pond.png\",\"file\":null,\"line\":null},\
         {\"severity\":\"ERROR\",\"text\":\"unterminated listing block\",\
         \"file\":\"ROOT/site/report.adoc\",\"line\":4}]}",
    );
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=site/report.adoc::possible invalid reference: nowhere",
    );
    has(
        &text,
        "::error file=site/report.adoc::image to embed not found or not readable: site/pond.png",
    );
    has(
        &text,
        "::error file=site/report.adoc,line=4::unterminated listing block",
    );
    has(&text, "Build the pages: failed");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn a_document_asciidoctor_cannot_load_fails_the_build() {
    let fixture = Fixture::new();
    fixture.results(
        "{\"file\":\"site/report.adoc\",\"includes\":[],\"failed\":\"broken\",\"messages\":[]}",
    );
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=site/report.adoc::Asciidoctor cannot load it: broken",
    );
}

#[test]
fn a_page_asciidoctor_did_not_write_fails_the_build() {
    let fixture = Fixture::new();
    fixture.results(&document("site/report.adoc"));
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::the page index.html of 'report.adoc' cannot be written: "),
        "{text}"
    );
}

#[test]
fn what_asciidoctor_gave_has_to_be_there_and_read() {
    let fixture = Fixture::new();
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::what Asciidoctor gave cannot be read: "),
        "{text}"
    );
    fixture.mark("results", "not JSON");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::what Asciidoctor gave does not read: "),
        "{text}"
    );
}

#[test]
fn a_failing_node_builds_no_page() {
    let fixture = Fixture::new();
    fixture.mark("fails", "");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(&text, "node: it failed");
    has(&text, "::error::Asciidoctor failed, so no page is built.");
}

#[test]
fn asciidoctor_is_taken_pinned_only() {
    let fixture = Fixture::new();
    fs::remove_file(fixture.folder().join(find::MARK)).unwrap();
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error::asciidoctor 4.4.0 is not pinned in the tool's folder, and the build calls the \
         internals of the pinned copy only; `nebensound-repo setup --pinned asciidoctor` installs \
         it",
    );
}

#[test]
fn asciidoctor_needs_node_to_run_on() {
    let fixture = Fixture::new();
    let empty = fixture.base().join("empty");
    fs::create_dir_all(&empty).unwrap();
    let (code, text) = fixture.run_with(&Call::of("site"), &empty);
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error::asciidoctor 4.4.0 runs on Node.js, and there is none it can run on; \
         `nebensound-repo setup --pinned --with-runtimes asciidoctor` installs it",
    );
}

#[test]
fn a_unit_without_a_version_of_the_run_has_no_site_to_name() {
    let fixture = Fixture::new();
    let mut call = Call::of("site");
    call.version = None;
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error::The plan gives 'site' no version of this run, so there is no version to name \
         its site after.",
    );
}

#[test]
fn a_unit_without_a_document_builds_nothing() {
    let fixture = Fixture::new();
    fixture.git.remove("site/report.adoc");
    fixture.git.commit("chore: no document");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error::'site' builds asciidoctor but holds no AsciiDoc document the check asciidoc \
         checks.",
    );
}

#[test]
fn the_documents_are_read_as_the_check_reads_them() {
    let fixture = Fixture::new();
    fixture.git.write(&[("site/gone.adoc", "= Gone\n")]);
    std::os::unix::fs::symlink("report.adoc", fixture.root().join("site/linked.adoc")).unwrap();
    fs::write(fixture.root().join("site/latin.adoc"), b"= Caf\xe9\n").unwrap();
    fixture.git.commit("feat: more documents");
    fs::remove_file(fixture.root().join("site/gone.adoc")).unwrap();
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error file=site/gone.adoc::cannot be read: "),
        "{text}"
    );
    assert!(
        text.contains(
            "::error file=site/latin.adoc::not valid AsciiDoc: it is not UTF-8 (invalid utf-8 \
             sequence"
        ),
        "{text}"
    );
    assert!(
        text.contains("site/linked.adoc is left out: it is a symbolic link"),
        "{text}"
    );
    has(&text, "Find the documents of the unit: failed");
}

#[test]
fn a_folder_that_is_no_repository_has_no_documents() {
    let fixture = Fixture::new();
    let mut call = Call::of("site");
    call.root = Some(fixture.base());
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::The commit of the build is not known: "),
        "{text}"
    );
}

#[test]
fn without_a_folder_for_the_site_nothing_is_built() {
    let fixture = Fixture::new();
    let mut call = Call::of("site");
    call.temp = Some(fixture.base().join("missing"));
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(&format!(
            "::error::no folder can be made in {} for the site: ",
            fixture.base().join("missing").display()
        )),
        "{text}"
    );
}

#[test]
fn outputs_that_cannot_be_written_fail_the_build() {
    let fixture = Fixture::new();
    fixture
        .results(&document("site/report.adoc"))
        .converted(&["<p>The report.</p>\n"]);
    let mut call = Call::of("site");
    call.outputs = Some(fixture.base().join("missing/outputs"));
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::the outputs of the step cannot be written to "),
        "{text}"
    );
}

#[test]
fn a_document_that_asks_for_what_only_the_network_serves_fails_the_build() {
    let fixture = Fixture::new();
    fixture
        .results(
            "{\"file\":\"site/report.adoc\",\"includes\":[],\"failed\":null,\"messages\":[],\
             \"asks\":[\"icons\",\"stem\"]}",
        )
        .converted(&["<!doctype html><img src=\"https://example.org/pond.png\" alt=\"\">\n"]);
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=site/report.adoc::it asks for icons from a font (:icons: font), which its \
         page could only load by an address: set :icons: without a value and keep the icon \
         images beside it, where they are embedded, or leave the icons out.",
    );
    has(
        &text,
        "::error file=site/report.adoc::it asks for formulas (:stem:), which its page could only \
         show with MathJax loaded by an address: leave :stem: out and show the formulas another \
         way, such as images beside it.",
    );
    // The page is judged once its document asks for nothing of the kind.
    assert!(!text.contains("would load"), "{text}");
    // Nothing is placed, and nothing is handed on.
    assert!(!text.contains("report.adoc -> index.html"), "{text}");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn a_document_an_exclude_takes_out_of_the_check_gets_no_page() {
    let fixture = Fixture::new();
    fixture
        .git
        .write(&[("site/draft.adoc", "= Draft\n\n=== {placeholder}\n")]);
    fixture.git.commit("docs: a draft");
    fixture
        .results(&document("site/report.adoc"))
        .converted(&["<p>The report.</p>\n"]);
    let (code, text) = fixture.build();
    assert_eq!(code, 0, "{text}");
    // The draft is handed to nobody, so the one document is the front page.
    let job = text
        .lines()
        .find_map(|line| line.strip_prefix("job: "))
        .unwrap();
    assert!(
        job.starts_with("{\"files\":[\"site/report.adoc\"],"),
        "{job}"
    );
    has(&text, "report.adoc -> index.html");
}

#[test]
fn a_page_that_loads_by_an_address_or_runs_a_script_fails_the_build() {
    let fixture = Fixture::new();
    fixture.results(&document("site/report.adoc")).converted(&[
        "<!doctype html><img src=\"https://example.org/pond.png\" alt=\"\">\
             <script>fetch(\"x\")</script>\n",
    ]);
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=site/report.adoc::its page index.html would load <img src> by the address \
         https://example.org/pond.png: a page of the site loads nothing by an address, so embed \
         what it names or leave it out.",
    );
    has(
        &text,
        "::error file=site/report.adoc::its page index.html holds a script, <script>: a page of \
         the site runs no script, since the build cannot judge what a script loads.",
    );
    // Nothing is placed, and nothing is handed on.
    assert!(!text.contains("report.adoc -> index.html"), "{text}");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn the_call_hands_the_build_the_documents_the_check_covers() {
    // Through the tool's entry, which hands the build what the check
    // asciidoc covers below the unit: the draft an `[[exclude]]` takes out
    // is none of them. Whether Asciidoctor.js is pinned on this computer is
    // the computer's business, so only the step that finds the documents is
    // held to its result.
    let fixture = Fixture::new();
    fixture
        .git
        .write(&[("site/draft.adoc", "= Draft\n\n=== {placeholder}\n")]);
    fixture.git.commit("docs: a draft");
    let root = fixture.root().display().to_string();
    let search_path =
        std::env::join_paths([fixture.base().join("bin"), fixture.base().join("utilities")])
            .unwrap();
    let outputs = fixture.base().join("outputs");
    let variables = [
        ("PATH", search_path.to_str().unwrap()),
        ("GITHUB_OUTPUT", outputs.to_str().unwrap()),
    ];
    let (text, _) = call_with(
        &[
            "nebensound-repo",
            "-C",
            &root,
            "build",
            "asciidoctor",
            "--",
            "site",
        ],
        &variables,
        Output::Workflow,
    );
    assert!(
        text.lines()
            .any(|line| line.starts_with("'site' holds 1 AsciiDoc file(s) at ")),
        "{text}"
    );
}

#[test]
fn a_document_with_a_header_is_held_to_the_version_in_the_header_and_the_footer_of_its_page() {
    let documents = [
        header("another.adoc", true, Some("0.1"), Some("0.1")),
        header("none.adoc", true, None, None),
        header("empty.adoc", true, Some(""), Some("")),
        // The body sets the version again, so the footer differs.
        header("body.adoc", true, Some("2.0.0"), Some("7.7.7")),
        header("unset.adoc", true, Some("2.0.0"), None),
        header("late.adoc", true, Some("0.1"), Some("2.0.0")),
        header("held.adoc", true, Some("2.0.0"), Some("2.0.0")),
        // Without a header with a title, a document is not held to a
        // version, whatever the attribute holds.
        header("part.adoc", false, Some("0.1"), Some("0.1")),
        header("untitled.adoc", false, None, None),
    ];
    let built: Vec<&Document> = documents.iter().collect();
    let found = unversioned(&built, "2.0.0");
    let files: Vec<&str> = found.iter().map(|(file, _)| *file).collect();
    assert_eq!(
        files,
        [
            "another.adoc",
            "none.adoc",
            "empty.adoc",
            "body.adoc",
            "unset.adoc",
            "late.adoc"
        ]
    );
    assert_eq!(
        found[0].1,
        "The header and the footer of its page would show the version 0.1, and the version of \
         this run is 2.0.0, so its page would not state the version it was built from. Outside a \
         job, write the versions first (nebensound-repo write-versions). Where the header shows \
         another version or none although the version writer asciidoc wrote this document, the \
         writer reads this header differently from Asciidoctor: write the title on one line with \
         no block metadata above it, keep entries of revnumber and blank lines out of the \
         conditions in the header, let no include in the header set revnumber or end the \
         header, and leave no continued value open at its end. Where the footer differs from \
         the header, the body sets revnumber, through an entry, a {set:revnumber:…} or an \
         include: leave revnumber to the header."
    );
    let starts = [
        "The header and the footer of its page would show no version, and the version of this \
         run is 2.0.0, so ",
        "The header and the footer of its page would show an empty version, and the version of \
         this run is 2.0.0, so ",
        "The header of its page would show the version 2.0.0 and its footer the version 7.7.7, \
         and the version of this run is 2.0.0, so ",
        "The header of its page would show the version 2.0.0 and its footer no version, and the \
         version of this run is 2.0.0, so ",
        "The header of its page would show the version 0.1 and its footer the version 2.0.0, \
         and the version of this run is 2.0.0, so ",
    ];
    for ((file, message), start) in found[1..].iter().zip(starts) {
        assert!(message.starts_with(start), "{file}: {message}");
    }
    assert!(unversioned(&built[6..], "2.0.0").is_empty());
}

#[test]
fn a_unit_that_selects_the_writer_asciidoc_builds_pages_that_state_the_version_of_the_run() {
    let fixture = Fixture::new();
    fixture
        .results(&titled(
            "site/report.adoc",
            Some("1.2.3-pr.4"),
            Some("1.2.3-pr.4"),
        ))
        .converted(&["<p>The report.</p>\n"]);
    let mut call = Call::of("site");
    call.writers = &["asciidoc"];
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 0, "{text}");
    has(
        &text,
        "'site' selects the version writer asciidoc, and every page whose document has a header \
         with a title states 1.2.3-pr.4, the version of this run, in its header and its footer.",
    );
    has(&text, "report.adoc -> index.html");
}

#[test]
fn a_page_that_would_state_another_version_or_none_fails_the_build_at_its_document() {
    let fixture = Fixture::new();
    fixture.results(
        &[
            titled("site/another.adoc", Some("0.1"), Some("0.1")),
            titled("site/body.adoc", Some("1.2.3-pr.4"), Some("7.7.7")),
            titled("site/index.adoc", Some("1.2.3-pr.4"), Some("1.2.3-pr.4")),
            titled("site/none.adoc", None, None),
            document("site/untitled.adoc"),
            // A message is a finding beside the version.
            "{\"file\":\"site/warned.adoc\",\"includes\":[],\"failed\":null,\"messages\":[\
             {\"severity\":\"WARN\",\"text\":\"section title out of sequence\",\"file\":null,\
             \"line\":null}],\"asks\":[],\"titled\":true,\"revnumber\":\"9.9.9\",\
             \"converted\":\"9.9.9\"}"
                .to_owned(),
        ]
        .join(","),
    );
    let mut call = Call::of("site");
    call.writers = &["cargo", "asciidoc"];
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 1, "{text}");
    for (file, found) in [
        (
            "another",
            "The header and the footer of its page would show the version 0.1",
        ),
        (
            "body",
            "The header of its page would show the version 1.2.3-pr.4 and its footer the version \
             7.7.7",
        ),
        (
            "none",
            "The header and the footer of its page would show no version",
        ),
        (
            "warned",
            "The header and the footer of its page would show the version 9.9.9",
        ),
    ] {
        assert!(
            text.contains(&format!(
                "::error file=site/{file}.adoc::{found}, and the version of this run is \
                 1.2.3-pr.4, so its page would not state the version it was built from. "
            )),
            "{file}: {text}"
        );
    }
    has(
        &text,
        "::error file=site/warned.adoc::section title out of sequence",
    );
    assert!(!text.contains("file=site/index.adoc"), "{text}");
    assert!(!text.contains("file=site/untitled.adoc"), "{text}");
    assert!(
        !text.contains("selects the version writer asciidoc"),
        "{text}"
    );
    has(&text, "Build the pages: failed");
    // Nothing is placed, and nothing is handed on.
    assert!(!text.contains(" -> "), "{text}");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn a_unit_that_does_not_select_the_writer_asciidoc_is_held_to_no_version() {
    let fixture = Fixture::new();
    fixture
        .results(&titled("site/report.adoc", Some("9.9.9"), Some("7.7.7")))
        .converted(&["<p>The report.</p>\n"]);
    let mut call = Call::of("site");
    call.writers = &["cargo"];
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 0, "{text}");
    assert!(!text.contains("would show"), "{text}");
    assert!(
        !text.contains("selects the version writer asciidoc"),
        "{text}"
    );
    has(&text, "report.adoc -> index.html");
}
