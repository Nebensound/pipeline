//! `nebensound-repo build asciidoctor`: the pages and the PDFs of the
//! `AsciiDoc` documents of one unit, built into a site, run from the tool.
//!
//! No real Asciidoctor runs here. Node.js is a shell script that prints how it
//! was called and what it was handed, and acts the way the fixture tells it:
//! it writes the results the fixture wrote, with `ROOT` replaced by the folder
//! it runs in, and the pages the fixture wrote into the folder of the job, or a
//! symbolic link there in place of the first page. Ruby is one as well: it
//! writes the results of Asciidoctor PDF the fixture wrote, or else for each
//! document one without a header, a message or a file it opened, and a PDF
//! for each document unless the fixture says not to. That the real
//! Asciidoctor.js builds the pages and the real Asciidoctor PDF the PDFs is
//! shown by the cases of the build, which `cargo xtask check --all` runs
//! through `build`. Hence Unix only: the gate runs on Linux.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use nebensound_repo::Register;
use nebensound_repo::build::asciidoctor::{Product, TAR, artifact, pack, page, pages, unversioned};
use nebensound_repo::build::asciidoctor_pdf::{
    self, Activated, Converted, Gem, Missing, Results, Ruby, outside, passes, pdf, undrawn,
    unpinned,
};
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
[ -f "$here/block-pdfs" ] && mkdir "$(dirname "$pages")/pdfs"
[ -f "$here/results" ] && sed "s#ROOT#$PWD#g" "$here/results" > "$RESULTS"
exit 0
"#;

/// Ruby: its version, or the script it is handed run the way the fixture
/// says. It prints the folders of its load path, whether `RUBYOPT` reached
/// it, and the job.
const RUBY: &str = r#"#!/bin/sh
here=$(cd "$(dirname "$0")/.." && pwd -P)
if [ "$1" = "--version" ]; then echo "ruby 3.3.8 (2025-04-09 revision b200bad6cd) +PRISM"; exit 0; fi
line=ruby
while [ "$1" != "-e" ]; do line="$line $1"; shift; done
echo "$line -e RUBYOPT=${RUBYOPT-unset}"
echo "pdf job: $(cat "$JOB")"
[ -f "$here/ruby-fails" ] && { echo "ruby: it failed" >&2; exit 4; }
pdfs=$(sed -n 's/.*"pdfs":"\([^"]*\)".*/\1/p' "$JOB")
OWN='"activated":[],"ruby":{"version":"3.3.8","default_specifications":"/ruby/specifications/default","gem_folder":"/ruby","in_gem_folder":[],"became_bundled":null}'
files=$(sed -n 's/.*"files":\[\([^]]*\)\].*/\1/p' "$JOB" | tr ',' ' ')
if [ -f "$here/pdf-results" ]; then
  sed "s#ROOT#$PWD#g" "$here/pdf-results" > "$RESULTS"
elif [ ! -f "$here/no-pdf-results" ]; then
  out=""
  for file in $files; do
    entry="{\"file\":$file,\"failed\":null,\"messages\":[],\"titled\":false,\"revnumber\":null,\"converted\":null,\"opened\":[],\"missing\":[]}"
    out="$out${out:+,}$entry"
  done
  echo "{\"documents\":[$out],$OWN}" > "$RESULTS"
fi
if [ ! -f "$here/no-pdfs" ]; then
  index=0
  for file in $files; do echo "pdf of $file" > "$pdfs/$index.pdf"; index=$((index + 1)); done
fi
exit 0
"#;

/// What Ruby gives beside the documents where it activated no gem.
const OWN: &str = "\"activated\":[],\"ruby\":{\"version\":\"3.3.8\",\"default_specifications\":\
                   \"/ruby/specifications/default\",\"gem_folder\":\"/ruby\",\"in_gem_folder\":[],\
                   \"became_bundled\":null}";

/// What Asciidoctor PDF gives for these documents, on a Ruby that activated
/// no gem.
fn pdf_results_of(documents: &str) -> String {
    format!("{{\"documents\":[{documents}],{OWN}}}")
}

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
        executable(&base.path().join("bin/ruby"), RUBY);
        let utilities = base.path().join("utilities");
        fs::create_dir_all(&utilities).unwrap();
        let computer = std::env::var_os("PATH").unwrap_or_default();
        for utility in ["cat", "cp", "dirname", "ln", "mkdir", "sed", "tr"] {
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

    /// Asciidoctor.js and Asciidoctor PDF, pinned in the tool's folder.
    fn pin(&self) {
        let folder = self.folder();
        executable(
            &folder.join("node_modules/asciidoctor/package.json"),
            "{}\n",
        );
        fs::write(folder.join(find::MARK), "").unwrap();
        let gems = self.gems();
        fs::create_dir_all(&gems).unwrap();
        fs::write(
            gems.join("load-path.json"),
            "[\"gems/asciidoctor-pdf-2.3.28/lib\",\"gems/concurrent-ruby-1.3.8/lib/concurrent-ruby\"]",
        )
        .unwrap();
        fs::write(gems.join(find::MARK), "").unwrap();
    }

    /// The folder of the pinned Asciidoctor.js.
    fn folder(&self) -> PathBuf {
        self.base().join("cache/programs/asciidoctor/4.4.0")
    }

    /// The folder of the pinned Asciidoctor PDF.
    fn gems(&self) -> PathBuf {
        self.base().join("cache/programs/asciidoctor-pdf/2.3.28")
    }

    /// The results Ruby writes, `ROOT` standing for the repository root.
    fn pdf_results(&self, documents: &str) -> &Self {
        self.mark("pdf-results", &pdf_results_of(documents))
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
            excluded: &|_| Vec::new(),
            files: &[],
            tracked: &[],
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
            published: true,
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

/// One document of the results of Asciidoctor PDF, without a message: whether
/// Asciidoctor gave it a header with a title, the attribute `revnumber` once
/// it was loaded and once it was converted, and the files it opened, each
/// with whether it was written.
fn pdf_of(
    file: &str,
    titled: bool,
    (revnumber, after): (Option<&str>, Option<&str>),
    opened: &[(&str, bool)],
) -> String {
    let value = |value: Option<&str>| {
        value.map_or_else(|| "null".to_owned(), |value| format!("\"{value}\""))
    };
    let (revnumber, after) = (value(revnumber), value(after));
    let opened: Vec<String> = opened
        .iter()
        .map(|(path, written)| format!("{{\"path\":\"{path}\",\"written\":{written}}}"))
        .collect();
    format!(
        "{{\"file\":\"{file}\",\"failed\":null,\"messages\":[],\"titled\":{titled},\
         \"revnumber\":{revnumber},\"converted\":{after},\"opened\":[{}],\"missing\":[]}}",
        opened.join(",")
    )
}

/// What Asciidoctor PDF gave for one document that opened these files.
fn opening(file: &str, opened: &[(&str, bool)]) -> Converted {
    let text = pdf_results_of(&pdf_of(file, false, (None, None), opened));
    asciidoctor_pdf::read(&text).unwrap().documents.remove(0)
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
    // Ruby runs the script of Asciidoctor PDF on the pinned gems, with the
    // documents built and the folder the PDFs go to, without the features it
    // would activate as gems before the script, and without RUBYOPT.
    let gems = fixture.gems();
    has(
        &text,
        &format!(
            "ruby --disable=did_you_mean,error_highlight,syntax_suggest -I {} -I {} -e RUBYOPT=unset",
            gems.join("gems/asciidoctor-pdf-2.3.28/lib").display(),
            gems.join("gems/concurrent-ruby-1.3.8/lib/concurrent-ruby")
                .display()
        ),
    );
    let pdf_job = text
        .lines()
        .find_map(|line| line.strip_prefix("pdf job: "))
        .unwrap();
    assert!(
        pdf_job.starts_with("{\"files\":[\"site/report.adoc\"],\"pdfs\":\""),
        "{pdf_job}"
    );
    has(&text, "report.adoc -> report.pdf");
    has(&text, "The site of 'site' holds 1 PDF(s).");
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
    // The tar holds the page and the PDF beside it, named as the document,
    // and nothing else.
    assert_eq!(
        site(&bytes),
        [
            ("index.html".to_owned(), "<p>The report.</p>\n".to_owned()),
            (
                "report.pdf".to_owned(),
                "pdf of \"site/report.adoc\"\n".to_owned()
            ),
        ]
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
    // A PDF of each document that became a page, beside it, and none of the
    // part.
    let pdf_job = text
        .lines()
        .find_map(|line| line.strip_prefix("pdf job: "))
        .unwrap();
    assert!(
        pdf_job.starts_with(
            "{\"files\":[\"site/guide/sowing.adoc\",\"site/index.adoc\",\"site/report.adoc\"],"
        ),
        "{pdf_job}"
    );
    has(&text, "guide/sowing.adoc -> guide/sowing.pdf");
    has(&text, "index.adoc -> index.pdf");
    has(&text, "report.adoc -> report.pdf");
    has(&text, "The site of 'site' holds 3 PDF(s).");
    // Each folder before what it holds, and no folder of a part that became
    // no page.
    let held = site(&fs::read(fixture.tar()).unwrap());
    assert_eq!(
        held,
        [
            ("guide/", ""),
            ("guide/sowing.html", "sowing\n"),
            ("guide/sowing.pdf", "pdf of \"site/guide/sowing.adoc\"\n"),
            ("index.html", "index\n"),
            ("index.pdf", "pdf of \"site/index.adoc\"\n"),
            ("report.html", "report\n"),
            ("report.pdf", "pdf of \"site/report.adoc\"\n"),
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
            ".drafts/sowing.pdf",
            "index.html",
            "index.pdf",
            "notes:2026.html",
            "notes:2026.pdf",
            "report.html",
            "report.pdf",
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
        [
            "guide/",
            "guide/sowing.html",
            "guide/sowing.pdf",
            "index.html",
            "index.pdf",
            "report.html",
            "report.pdf",
        ]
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
        "::error file=site/report.adoc::site/report.adoc: possible invalid reference: nowhere",
    );
    has(
        &text,
        "::error file=site/report.adoc::site/report.adoc: image to embed not found or not readable: site/pond.png",
    );
    has(
        &text,
        "::error file=site/report.adoc,line=4::site/report.adoc:4: unterminated listing block",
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
        "::error file=site/report.adoc::site/report.adoc: Asciidoctor cannot load it: broken",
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
        text.contains("::error file=site/gone.adoc::site/gone.adoc: cannot be read: "),
        "{text}"
    );
    assert!(
        text.contains(
            "::error file=site/latin.adoc::site/latin.adoc: not valid AsciiDoc: it is not UTF-8 (invalid utf-8 \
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
        "::error file=site/report.adoc::site/report.adoc: it asks for icons from a font (:icons: font), which its \
         page could only load by an address: set :icons: without a value and keep the icon \
         images beside it, where they are embedded, or leave the icons out.",
    );
    has(
        &text,
        "::error file=site/report.adoc::site/report.adoc: it asks for formulas (:stem:), which its page could only \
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
        "::error file=site/report.adoc::site/report.adoc: its page index.html would load <img src> by the address \
         https://example.org/pond.png: a page of the site loads nothing by an address, so embed \
         what it names or leave it out.",
    );
    has(
        &text,
        "::error file=site/report.adoc::site/report.adoc: its page index.html holds a script, <script>: a page of \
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
    let found = unversioned(&built, "2.0.0", Product::Page);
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
    assert!(unversioned(&built[6..], "2.0.0", Product::Pdf).is_empty());
    // A PDF names its own places: the title page, drawn before the body, and
    // the running content, drawn after it.
    let pdf = unversioned(&built[1..2], "2.0.0", Product::Pdf);
    assert!(
        pdf[0].1.starts_with(
            "Its PDF would show no version on a title page and in running content that a theme \
             fills with the version, and the version of this run is 2.0.0, so its PDF would not \
             state the version it was built from."
        ),
        "{}",
        pdf[0].1
    );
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
    has(
        &text,
        "'site' selects the version writer asciidoc, and every PDF whose document has a header \
         with a title states 1.2.3-pr.4, the version of this run, wherever its title page or its \
         running content shows the version.",
    );
    has(&text, "report.adoc -> report.pdf");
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
                "::error file=site/{file}.adoc::site/{file}.adoc: {found}, and the version of this run is \
                 1.2.3-pr.4, so its page would not state the version it was built from. "
            )),
            "{file}: {text}"
        );
    }
    has(
        &text,
        "::error file=site/warned.adoc::site/warned.adoc: section title out of sequence",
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
    fixture.pdf_results(&pdf_of(
        "site/report.adoc",
        true,
        (Some("9.9.9"), Some("7.7.7")),
        &[],
    ));
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 0, "{text}");
    assert!(!text.contains("would show"), "{text}");
    assert!(
        !text.contains("selects the version writer asciidoc"),
        "{text}"
    );
    has(&text, "report.adoc -> index.html");
    has(&text, "report.adoc -> report.pdf");
}

#[test]
fn a_pdf_lies_beside_its_page_and_is_named_as_its_document() {
    assert_eq!(pdf("report.adoc", "index.html"), "report.pdf");
    assert_eq!(pdf("docs/report.adoc", "index.html"), "report.pdf");
    assert_eq!(
        pdf("guide/sowing.adoc", "guide/sowing.html"),
        "guide/sowing.pdf"
    );
    assert_eq!(pdf("index.adoc", "index.html"), "index.pdf");
    assert_eq!(pdf("NOTES", "NOTES.html"), "NOTES.pdf");
    assert_eq!(pdf("a.b.adoc", "a.b.html"), "a.b.pdf");
}

#[test]
fn every_message_asciidoctor_pdf_logs_and_a_document_it_cannot_convert_fail_the_build() {
    let fixture = Fixture::new();
    fixture.git.write(&[("site/index.adoc", "= Index\n")]);
    fixture.git.commit("feat: an index");
    fixture
        .results(
            &["site/index.adoc", "site/report.adoc"]
                .map(document)
                .join(","),
        )
        .converted(&["index\n", "report\n"])
        .pdf_results(
            "{\"file\":\"site/index.adoc\",\"failed\":\"Arial (normal) is not a known font.\",\
             \"messages\":[],\"titled\":false,\"revnumber\":null,\"opened\":[],\"missing\":[]},\
             {\"file\":\"site/report.adoc\",\"failed\":\"orchard.ttf not found in ROOT/site or \
             GEM_FONTS_DIR\",\"messages\":[\
             {\"severity\":\"DEBUG\",\"text\":\"a note\",\"file\":null,\"line\":null},\
             {\"severity\":\"ERROR\",\"text\":\"could not locate or load the pdf theme `hive' in \
             ROOT/site\",\"file\":\"ROOT/site/report.adoc\",\"line\":2}],\
             \"titled\":false,\"revnumber\":null,\"opened\":[],\"missing\":[]}",
        );
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=site/index.adoc::site/index.adoc: Asciidoctor PDF cannot convert it: Arial (normal) is not a \
         known font.",
    );
    has(
        &text,
        "::error file=site/report.adoc::site/report.adoc: Asciidoctor PDF cannot convert it: orchard.ttf not found \
         in site or GEM_FONTS_DIR",
    );
    has(
        &text,
        "::error file=site/report.adoc::site/report.adoc: a note",
    );
    has(
        &text,
        "::error file=site/report.adoc,line=2::site/report.adoc:2: could not locate or load the pdf theme `hive' in \
         site",
    );
    has(&text, "Build the PDFs: failed");
    // Nothing is placed, and nothing is handed on.
    assert!(!text.contains(" -> report.pdf"), "{text}");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn a_pdf_that_would_state_another_version_fails_the_build_at_its_document() {
    let fixture = Fixture::new();
    fixture
        .results(&titled(
            "site/report.adoc",
            Some("1.2.3-pr.4"),
            Some("1.2.3-pr.4"),
        ))
        .converted(&["<p>The report.</p>\n"])
        .pdf_results(&pdf_of(
            "site/report.adoc",
            true,
            (Some("1.2.3-pr.4"), Some("0.1")),
            &[],
        ));
    let mut call = Call::of("site");
    call.writers = &["asciidoc"];
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 1, "{text}");
    has(&text, "report.adoc -> index.html");
    assert!(
        text.contains(
            "::error file=site/report.adoc::site/report.adoc: Its PDF would show the version 1.2.3-pr.4 on a title \
             page and the version 0.1 in running content that a theme fills with the version, and \
             the version of this run is 1.2.3-pr.4, so its PDF would not state the version it was built from. Outside a \
             job, write the versions first (nebensound-repo write-versions). Where the title \
             page shows another version or none although the version writer asciidoc wrote this \
             document, the writer reads this header differently from Asciidoctor: "
        ),
        "{text}"
    );
    has(&text, "Build the PDFs: failed");
    assert!(!text.contains("report.adoc -> report.pdf"), "{text}");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn a_file_asciidoctor_pdf_reads_outside_the_folder_of_the_document_fails_the_build() {
    let fixture = Fixture::new();
    fixture
        .results(&document("site/report.adoc"))
        .converted(&["<p>The report.</p>\n"])
        .pdf_results(&pdf_of(
            "site/report.adoc",
            false,
            (None, None),
            &[
                ("ROOT/site/report.adoc", false),
                ("ROOT/orchard-theme.yml", false),
            ],
        ));
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=site/report.adoc::site/report.adoc: Asciidoctor PDF reads orchard-theme.yml for it, which \
         lies outside the folder of the document: a PDF is built from what lies below that \
         folder, where safe mode lets the document read, and from what the converter carries, \
         so keep the theme, its fonts and the images beside the document.",
    );
    assert!(!text.contains("site/report.adoc for it"), "{text}");
    has(&text, "Build the PDFs: failed");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn a_pdf_reads_below_the_folder_of_its_document_and_what_the_converter_carries() {
    let folder = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(folder.path()).unwrap();
    let root = base.join("repo");
    let carried = base.join("carried");
    let elsewhere = base.join("elsewhere");
    for dir in [
        root.join("site/fonts"),
        carried.join("themes"),
        elsewhere.clone(),
    ] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(root.join("site/report.adoc"), "= Report\n").unwrap();
    fs::write(root.join("site/fonts/orchard.ttf"), "").unwrap();
    fs::write(root.join("theme.yml"), "").unwrap();
    fs::write(carried.join("themes/default-theme.yml"), "").unwrap();
    fs::write(elsewhere.join("secret.ttf"), "").unwrap();
    std::os::unix::fs::symlink(elsewhere.join("secret.ttf"), root.join("site/linked.ttf")).unwrap();
    let path = |path: &std::path::Path| path.display().to_string();
    let inside = path(&root.join("site/fonts/orchard.ttf"));
    let theme = path(&root.join("theme.yml"));
    let default = path(&carried.join("themes/default-theme.yml"));
    let linked = path(&root.join("site/linked.ttf"));
    let secret = path(&elsewhere.join("secret.ttf"));
    let missing = path(&elsewhere.join("missing.png"));
    let temporary = path(&elsewhere.join("image-1.png"));
    let documents = [opening(
        "site/report.adoc",
        &[
            (&inside, false),
            (&default, false),
            // A file the converter wrote for itself and reads again.
            (&temporary, true),
            (&temporary, false),
            (&theme, false),
            // Named once, however often it is read.
            (&theme, false),
            (&linked, false),
            (&secret, false),
            (&missing, false),
        ],
    )];
    let found = outside(&documents, &root, &carried);
    let shown: Vec<String> = found
        .iter()
        .map(|(file, message)| {
            assert_eq!(*file, "site/report.adoc");
            message
                .strip_prefix("Asciidoctor PDF reads ")
                .and_then(|rest| rest.split_once(" for it, "))
                .unwrap()
                .0
                .to_owned()
        })
        .collect();
    // A link is followed, so the file it leads to is named, once; a file
    // that is not there is named as it is.
    assert_eq!(shown, ["theme.yml".to_owned(), secret, missing]);
}

/// One character Asciidoctor PDF did not draw as itself: the character, the
/// family of its font, the file of the font and what was set in its place,
/// each as JSON.
type Undrawn<'a> = (&'a str, &'a str, Option<&'a str>, Option<&'a str>);

/// What Asciidoctor PDF gave for one document with these characters it did
/// not draw as themselves.
fn missing(file: &str, characters: &[Undrawn<'_>]) -> String {
    let missing: Vec<String> = characters
        .iter()
        .map(|(character, font, path, instead)| {
            format!(
                "{{\"character\":\"{character}\",\"font\":\"{font}\",\"file\":{},\
                 \"instead\":{}}}",
                json(*path),
                json(*instead)
            )
        })
        .collect();
    format!(
        "{{\"file\":\"{file}\",\"failed\":null,\"messages\":[],\"titled\":false,\
         \"revnumber\":null,\"converted\":null,\"opened\":[],\"missing\":[{}]}}",
        missing.join(",")
    )
}

/// The findings at these characters Asciidoctor PDF did not draw as
/// themselves, in one document, below the root `/repo`.
fn undrawn_of(characters: &[Undrawn<'_>]) -> Vec<String> {
    let text = pdf_results_of(&missing("report.adoc", characters));
    let results = asciidoctor_pdf::read(&text).unwrap();
    undrawn(
        &results.documents,
        std::path::Path::new("/repo"),
        std::path::Path::new("/carried"),
    )
    .into_iter()
    .map(|(_, message)| message)
    .collect()
}

#[test]
fn a_character_asciidoctor_pdf_does_not_draw_fails_the_build_at_its_document() {
    let fixture = Fixture::new();
    fixture
        .results(&document("site/report.adoc"))
        .converted(&["<p>The report.</p>\n"])
        .pdf_results(&missing(
            "site/report.adoc",
            &[
                ("→", "Helvetica", None, Some("¬")),
                // A thin space set as a plain space is drawn.
                ("\\u2009", "Helvetica", None, Some(" ")),
                ("漢", "Orchard", Some("ROOT/site/fonts/orchard.ttf"), None),
            ],
        ));
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(&text, "report.adoc -> index.html");
    has(
        &text,
        "::error file=site/report.adoc::site/report.adoc: Asciidoctor PDF cannot draw → (U+2192) in Helvetica, the \
         font it is set in, so its PDF would show another character in its place: the fonts \
         every PDF reader carries, Helvetica, Times-Roman and Courier, hold only the characters \
         of Windows-1252. Set it in a font that holds it, from a font file tracked in the \
         repository that the theme names, or, for a marker of a list, name one in the theme that \
         the font holds.",
    );
    has(
        &text,
        "::error file=site/report.adoc::site/report.adoc: Asciidoctor PDF cannot draw 漢 (U+6F22) in Orchard, the \
         font it is set in, from site/fonts/orchard.ttf, which has no glyph for it, so its PDF \
         would show a box or nothing in its place. Set it in a font that holds it, from a font \
         file tracked in the repository that the theme names, or name a fallback font that \
         holds it in the theme (`font-fallbacks`).",
    );
    assert!(!text.contains("U+2009"), "{text}");
    has(&text, "Build the PDFs: failed");
    assert!(!text.contains("report.adoc -> report.pdf"), "{text}");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn a_character_that_shows_nothing_or_is_a_space_passes_when_nothing_visible_takes_its_place() {
    let character = |character: &str, file: Option<&str>, instead: Option<&str>| Missing {
        character: character.to_owned(),
        font: "Helvetica".to_owned(),
        file: file.map(str::to_owned),
        instead: instead.map(str::to_owned),
    };
    // What the converter sets for a font every PDF reader carries: nothing
    // for the zero-width space, a soft hyphen for the invisible separator, a
    // space for the thin space and a no-break space for the narrow one.
    for (blank, instead) in [
        ("\u{200B}", ""),
        ("\u{2063}", "\u{00AD}"),
        ("\u{2009}", " "),
        ("\u{202F}", "\u{00A0}"),
        ("\u{FEFF}", ""),
    ] {
        assert!(passes(&character(blank, None, Some(instead))), "{blank:?}");
    }
    // A visible character in its place, the empty glyph of a font from a
    // file, a visible character replaced, and a character that is no
    // character at all are not drawn.
    assert!(!passes(&character("\u{2009}", None, Some("¬"))));
    assert!(!passes(&character("\u{2009}", Some("/fonts/a.ttf"), None)));
    assert!(!passes(&character("◦", None, Some("-"))));
    assert!(!passes(&character("▪", None, Some("·"))));
    assert!(!passes(&character("→", None, Some(""))));
    assert!(!passes(&character("", None, Some(""))));
}

#[test]
fn a_finding_says_what_a_font_every_reader_carries_would_show_instead() {
    let found = undrawn_of(&[
        ("◦", "Helvetica", None, Some("-")),
        ("→", "Helvetica", None, Some("")),
        ("\\u200b", "Helvetica", None, Some("")),
    ]);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found[0].starts_with(
            "Asciidoctor PDF cannot draw ◦ (U+25E6) in Helvetica, the font it is set in, so its \
             PDF would show another character in its place: "
        ),
        "{found:?}"
    );
    assert!(
        found[1].starts_with(
            "Asciidoctor PDF cannot draw → (U+2192) in Helvetica, the font it is set in, so its \
             PDF would show nothing in its place: "
        ),
        "{found:?}"
    );
}

#[test]
fn the_script_of_asciidoctor_pdf_reads_alike_in_every_locale() {
    // Ruby reads a script handed with -e in the encoding of the locale, so a
    // character beyond ASCII in it, such as the ¬ it looks for, is written as
    // an escape.
    assert!(asciidoctor_pdf::ASCIIDOCTOR_PDF.is_ascii());
}

#[test]
fn a_character_not_drawn_names_the_file_of_its_font_from_where_it_lies() {
    let folder = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(folder.path()).unwrap();
    let root = base.join("repo");
    let carried = base.join("carried");
    let path = |path: &std::path::Path| path.display().to_string();
    let tracked = path(&root.join("site/fonts/orchard.ttf"));
    let gem = path(&carried.join("gems/fonts/serif.ttf"));
    let elsewhere = path(&base.join("elsewhere/sans.ttf"));
    let text = pdf_results_of(&format!(
        "{},{}",
        missing(
            "site/report.adoc",
            &[
                ("Ω", "Orchard", Some(&tracked), None),
                ("☃", "Noto Serif", Some(&gem), None),
                ("✓", "Sans", Some(&elsewhere), None),
            ],
        ),
        missing(
            "site/index.adoc",
            &[
                ("\\u0007", "Helvetica", None, Some("¬")),
                ("\\u2003", "Helvetica", None, Some("¬")),
                ("\\u0301", "Helvetica", None, Some("¬")),
                ("\\u20dd", "Helvetica", None, Some("¬")),
            ]
        ),
    ));
    let results = asciidoctor_pdf::read(&text).unwrap();
    let found = undrawn(&results.documents, &root, &carried);
    let named: Vec<(&str, &str)> = found
        .iter()
        .map(|(file, message)| {
            (
                *file,
                message
                    .strip_prefix("Asciidoctor PDF cannot draw ")
                    .and_then(|rest| rest.split_once(", the font it is set in"))
                    .unwrap()
                    .0,
            )
        })
        .collect();
    // A character that does not show on its own, a control character, a
    // space or a combining mark, is named by its code point alone.
    assert_eq!(
        named,
        [
            ("site/report.adoc", "Ω (U+03A9) in Orchard"),
            ("site/report.adoc", "☃ (U+2603) in Noto Serif"),
            ("site/report.adoc", "✓ (U+2713) in Sans"),
            ("site/index.adoc", "U+0007 in Helvetica"),
            ("site/index.adoc", "U+2003 in Helvetica"),
            ("site/index.adoc", "U+0301 in Helvetica"),
            ("site/index.adoc", "U+20DD in Helvetica"),
        ]
    );
    let files: Vec<&str> = found
        .iter()
        .filter_map(|(_, message)| {
            message
                .split_once(", from ")
                .and_then(|(_, rest)| rest.split_once(", which has no glyph"))
                .map(|(file, _)| file)
        })
        .collect();
    assert_eq!(
        files,
        [
            "site/fonts/orchard.ttf",
            "gems/fonts/serif.ttf among the pinned gems",
            elsewhere.as_str(),
        ]
    );
}

#[test]
fn a_failing_ruby_builds_no_pdf() {
    let fixture = Fixture::new();
    fixture
        .results(&document("site/report.adoc"))
        .converted(&["<p>The report.</p>\n"])
        .mark("ruby-fails", "");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(&text, "ruby: it failed");
    has(
        &text,
        "::error::Asciidoctor PDF failed, so no PDF is built.",
    );
}

#[test]
fn what_asciidoctor_pdf_gave_has_to_be_there_and_read() {
    let fixture = Fixture::new();
    fixture
        .results(&document("site/report.adoc"))
        .converted(&["<p>The report.</p>\n"])
        .mark("no-pdf-results", "");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::what Asciidoctor PDF gave cannot be read: "),
        "{text}"
    );
    fixture.mark("pdf-results", "not JSON");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::what Asciidoctor PDF gave does not read: "),
        "{text}"
    );
}

#[test]
fn a_pdf_asciidoctor_pdf_did_not_write_fails_the_build() {
    let fixture = Fixture::new();
    fixture
        .results(&document("site/report.adoc"))
        .converted(&["<p>The report.</p>\n"])
        .mark("no-pdfs", "");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::the PDF report.pdf of 'report.adoc' cannot be written: "),
        "{text}"
    );
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn without_a_folder_for_the_pdfs_none_is_built() {
    let fixture = Fixture::new();
    fixture
        .results(&document("site/report.adoc"))
        .converted(&["<p>The report.</p>\n"])
        .mark("block-pdfs", "");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::no folder can be made for the PDFs: "),
        "{text}"
    );
    assert!(!text.contains("pdf job: "), "{text}");
}

#[test]
fn asciidoctor_pdf_is_taken_pinned_only_with_the_folders_it_loads_from() {
    let fixture = Fixture::new();
    fixture
        .results(&document("site/report.adoc"))
        .converted(&["<p>The report.</p>\n"]);
    fs::write(fixture.gems().join("load-path.json"), "not JSON").unwrap();
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(&format!(
            "::error::{} is no list of the folders to load from: ",
            fixture.gems().join("load-path.json").display()
        )),
        "{text}"
    );
    fs::remove_file(fixture.gems().join(find::MARK)).unwrap();
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error::asciidoctor-pdf 2.3.28 is not pinned in the tool's folder, and the build calls \
         the internals of the pinned copy only; `nebensound-repo setup --pinned asciidoctor` \
         installs it",
    );
}

#[test]
fn asciidoctor_pdf_needs_ruby_from_the_computer() {
    let fixture = Fixture::new();
    fixture
        .results(&document("site/report.adoc"))
        .converted(&["<p>The report.</p>\n"]);
    let bin = fixture.base().join("node-only");
    fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink(fixture.base().join("bin/node"), bin.join("node")).unwrap();
    let (code, text) = fixture.run_with(&Call::of("site"), &bin);
    assert_eq!(code, 1, "{text}");
    has(&text, "report.adoc -> index.html");
    has(
        &text,
        "::error::asciidoctor-pdf 2.3.28 runs on Ruby, and there is none it can run on: Ruby \
         comes from the computer alone, 3.2.0 or later",
    );
}

#[test]
fn a_reason_asciidoctor_pdf_gives_is_written_from_the_root() {
    let text = "{\"file\":\"report.adoc\",\"failed\":\"/repo/fonts/a.ttf not \
                found\",\"messages\":[],\"titled\":false,\"revnumber\":null,\"opened\":[],\
                \"missing\":[]},{\"file\":\"index.adoc\",\"failed\":null,\"messages\":[],\"titled\":false,\
                \"revnumber\":null,\"opened\":[],\"missing\":[]}";
    let results = asciidoctor_pdf::read(&pdf_results_of(text)).unwrap();
    assert_eq!(
        asciidoctor_pdf::failed(&results.documents, std::path::Path::new("/repo")),
        [(
            "report.adoc",
            "Asciidoctor PDF cannot convert it: fonts/a.ttf not found".to_owned()
        )]
    );
    // The page's rules see the document with its header and its messages, and
    // without the reason, which the PDF names in its own words.
    let document = results.documents[0].as_document();
    assert_eq!(document.failed, None);
    assert_eq!(document.file, "report.adoc");
}

#[test]
fn ruby_starts_without_the_variables_that_would_make_it_load_more() {
    let mut command = std::process::Command::new("ruby");
    let load_path = [PathBuf::from("/gems/a/lib"), PathBuf::from("/gems/b/lib")];
    asciidoctor_pdf::started(&mut command, &load_path, std::path::Path::new("/work"));
    let args: Vec<String> = command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args[..5],
        [
            "--disable=did_you_mean,error_highlight,syntax_suggest",
            "-I",
            "/gems/a/lib",
            "-I",
            "/gems/b/lib"
        ]
    );
    assert_eq!(args[0], asciidoctor_pdf::DISABLED);
    assert_eq!(args[5], "-e");
    assert_eq!(args[6], asciidoctor_pdf::ASCIIDOCTOR_PDF);
    // The script limits RubyGems to the Ruby's own gem folder before it loads
    // anything.
    assert!(asciidoctor_pdf::ASCIIDOCTOR_PDF.trim_start().starts_with(
        "gem_folder = File.join(RbConfig::CONFIG[\"rubylibprefix\"], \"gems\", \
                 RbConfig::CONFIG[\"ruby_version\"])\nGem.use_paths(gem_folder, [gem_folder])\n"
    ));
    let envs: BTreeMap<String, Option<String>> = command
        .get_envs()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                value.map(|value| value.to_string_lossy().into_owned()),
            )
        })
        .collect();
    for name in [
        "RUBYOPT",
        "RUBYLIB",
        "GEM_HOME",
        "GEM_PATH",
        "GEM_SPEC_CACHE",
        "RUBYGEMS_GEMDEPS",
    ] {
        assert!(asciidoctor_pdf::REMOVED.contains(&name), "{name}");
        assert_eq!(envs.get(name), Some(&None), "{name}");
    }
    assert_eq!(
        envs.get("JOB"),
        Some(&Some(format!("/work/{}", asciidoctor_pdf::JOB)))
    );
    assert_eq!(
        envs.get("RESULTS"),
        Some(&Some(format!("/work/{}", asciidoctor_pdf::RESULTS)))
    );
}

/// The list of gems that became bundled (`Gem::BUNDLED_GEMS::SINCE`) and the
/// specifications in the own gem folder of Ruby 3.3.13, as Homebrew's Ruby
/// 3.3.13 reports them.
const LIST_33: &[(&str, &str)] = &[
    ("rexml", "3.0.0"),
    ("rss", "3.0.0"),
    ("webrick", "3.0.0"),
    ("matrix", "3.1.0"),
    ("net-ftp", "3.1.0"),
    ("net-imap", "3.1.0"),
    ("net-pop", "3.1.0"),
    ("net-smtp", "3.1.0"),
    ("prime", "3.1.0"),
    ("racc", "3.3.0"),
    ("abbrev", "3.4.0"),
    ("base64", "3.4.0"),
    ("bigdecimal", "3.4.0"),
    ("csv", "3.4.0"),
    ("drb", "3.4.0"),
    ("getoptlong", "3.4.0"),
    ("mutex_m", "3.4.0"),
    ("nkf", "3.4.0"),
    ("observer", "3.4.0"),
    ("resolv-replace", "3.4.0"),
    ("rinda", "3.4.0"),
    ("syslog", "3.4.0"),
];
const GEMS_33: &[(&str, &str)] = &[
    ("debug", "1.9.2"),
    ("matrix", "0.4.2"),
    ("minitest", "5.20.0"),
    ("net-ftp", "0.3.4"),
    ("net-imap", "0.4.25"),
    ("net-pop", "0.1.2"),
    ("net-smtp", "0.5.1"),
    ("power_assert", "2.0.3"),
    ("prime", "0.1.2"),
    ("racc", "1.7.3"),
    ("rake", "13.1.0"),
    ("rbs", "3.4.0"),
    ("rexml", "3.4.4"),
    ("rss", "0.3.1"),
    ("test-unit", "3.6.1"),
    ("typeprof", "0.21.9"),
];

/// The same of Ruby 3.4.1, from its source: `lib/bundled_gems.rb` and
/// `gems/bundled_gems` at the tag `v3_4_1`.
const LIST_34: &[(&str, &str)] = &[
    ("matrix", "3.1.0"),
    ("net-ftp", "3.1.0"),
    ("net-imap", "3.1.0"),
    ("net-pop", "3.1.0"),
    ("net-smtp", "3.1.0"),
    ("prime", "3.1.0"),
    ("racc", "3.3.0"),
    ("abbrev", "3.4.0"),
    ("base64", "3.4.0"),
    ("bigdecimal", "3.4.0"),
    ("csv", "3.4.0"),
    ("drb", "3.4.0"),
    ("getoptlong", "3.4.0"),
    ("mutex_m", "3.4.0"),
    ("nkf", "3.4.0"),
    ("observer", "3.4.0"),
    ("resolv-replace", "3.4.0"),
    ("rinda", "3.4.0"),
    ("syslog", "3.4.0"),
    ("ostruct", "3.5.0"),
    ("pstore", "3.5.0"),
    ("rdoc", "3.5.0"),
    ("win32ole", "3.5.0"),
    ("fiddle", "3.5.0"),
    ("logger", "3.5.0"),
    ("benchmark", "3.5.0"),
    ("irb", "3.5.0"),
    ("reline", "3.5.0"),
];
const GEMS_34: &[(&str, &str)] = &[
    ("minitest", "5.25.4"),
    ("power_assert", "2.0.5"),
    ("rake", "13.2.1"),
    ("test-unit", "3.6.7"),
    ("rexml", "3.4.0"),
    ("rss", "0.3.1"),
    ("net-ftp", "0.3.8"),
    ("net-imap", "0.5.4"),
    ("net-pop", "0.1.2"),
    ("net-smtp", "0.5.0"),
    ("matrix", "0.4.2"),
    ("prime", "0.1.3"),
    ("rbs", "3.8.0"),
    ("typeprof", "0.30.1"),
    ("debug", "1.10.0"),
    ("racc", "1.8.1"),
    ("mutex_m", "0.3.0"),
    ("getoptlong", "0.2.1"),
    ("base64", "0.2.0"),
    ("bigdecimal", "3.1.8"),
    ("observer", "0.1.2"),
    ("abbrev", "0.1.2"),
    ("resolv-replace", "0.1.1"),
    ("rinda", "0.2.0"),
    ("drb", "2.2.1"),
    ("nkf", "0.2.0"),
    ("syslog", "0.2.0"),
    ("csv", "3.3.2"),
    ("repl_type_completor", "0.1.9"),
];

/// The same of Ruby 4.0.9, as Homebrew's Ruby 4.0.9 reports them.
const LIST_40: &[(&str, &str)] = &[
    ("racc", "3.3.0"),
    ("abbrev", "3.4.0"),
    ("base64", "3.4.0"),
    ("bigdecimal", "3.4.0"),
    ("csv", "3.4.0"),
    ("drb", "3.4.0"),
    ("getoptlong", "3.4.0"),
    ("mutex_m", "3.4.0"),
    ("nkf", "3.4.0"),
    ("observer", "3.4.0"),
    ("resolv-replace", "3.4.0"),
    ("rinda", "3.4.0"),
    ("syslog", "3.4.0"),
    ("ostruct", "4.0.0"),
    ("pstore", "4.0.0"),
    ("rdoc", "4.0.0"),
    ("win32ole", "4.0.0"),
    ("fiddle", "4.0.0"),
    ("logger", "4.0.0"),
    ("benchmark", "4.0.0"),
    ("irb", "4.0.0"),
    ("reline", "4.0.0"),
    ("tsort", "4.1.0"),
];
const GEMS_40: &[(&str, &str)] = &[
    ("abbrev", "0.1.2"),
    ("base64", "0.3.0"),
    ("benchmark", "0.5.0"),
    ("bigdecimal", "4.0.1"),
    ("csv", "3.3.5"),
    ("debug", "1.11.1"),
    ("drb", "2.2.3"),
    ("fiddle", "1.1.8"),
    ("getoptlong", "0.2.1"),
    ("irb", "1.16.0"),
    ("logger", "1.7.0"),
    ("matrix", "0.4.3"),
    ("minitest", "6.0.0"),
    ("mutex_m", "0.3.0"),
    ("net-ftp", "0.3.9"),
    ("net-imap", "0.6.4.1"),
    ("net-pop", "0.1.2"),
    ("net-smtp", "0.5.1"),
    ("nkf", "0.2.0"),
    ("observer", "0.1.2"),
    ("ostruct", "0.6.3"),
    ("power_assert", "3.0.1"),
    ("prime", "0.1.4"),
    ("pstore", "0.2.1"),
    ("racc", "1.8.1"),
    ("rake", "13.3.1"),
    ("rbs", "3.10.0"),
    ("rdoc", "7.0.4"),
    ("readline", "0.0.4"),
    ("reline", "0.6.3"),
    ("repl_type_completor", "0.1.12"),
    ("resolv-replace", "0.1.1"),
    ("rexml", "3.4.4"),
    ("rinda", "0.2.0"),
    ("rss", "0.3.2"),
    ("syslog", "0.3.0"),
    ("test-unit", "3.7.5"),
    ("typeprof", "0.31.1"),
];

/// The specifications in the own gem folder of Ruby 3.2.3, from its source:
/// `gems/bundled_gems` at the tag `v3_2_3`. Ruby 3.2 keeps no list of gems
/// that became bundled: `lib/bundled_gems.rb` came with 3.3.
const GEMS_32: &[(&str, &str)] = &[
    ("minitest", "5.16.3"),
    ("power_assert", "2.0.3"),
    ("rake", "13.0.6"),
    ("test-unit", "3.5.7"),
    ("rexml", "3.2.5"),
    ("rss", "0.2.9"),
    ("net-ftp", "0.2.1"),
    ("net-imap", "0.3.4.1"),
    ("net-pop", "0.1.2"),
    ("net-smtp", "0.3.4"),
    ("matrix", "0.4.2"),
    ("prime", "0.1.2"),
    ("rbs", "2.8.2"),
    ("typeprof", "0.21.3"),
    ("debug", "1.7.1"),
];

/// A Ruby as the script reports it: its version, its folder `lib/ruby/gems/
/// <ruby_version>` below `root` with the folder of default specifications in
/// it, the gems in that folder, each with its specification there, and the
/// list of gems that became bundled, if it keeps one.
fn ruby(
    (version, root): (&str, &str),
    in_gem_folder: &[(&str, &str)],
    list: Option<&[(&str, &str)]>,
) -> Ruby {
    let folder = gem_folder(version, root);
    Ruby {
        version: version.to_owned(),
        default_specifications: format!("{folder}/specifications/default"),
        gem_folder: folder.clone(),
        in_gem_folder: in_gem_folder
            .iter()
            .map(|(name, version)| Gem {
                specification: format!("{folder}/specifications/{name}-{version}.gemspec"),
                name: Some((*name).to_owned()),
                version: Some((*version).to_owned()),
            })
            .collect(),
        became_bundled: list.map(|list| {
            list.iter()
                .map(|(name, since)| ((*name).to_owned(), (*since).to_owned()))
                .collect()
        }),
    }
}

/// The own gem folder of a Ruby of this version below `root`.
fn gem_folder(version: &str, root: &str) -> String {
    let (major, rest) = version.split_once('.').unwrap();
    let minor = rest.split('.').next().unwrap();
    format!("{root}/lib/ruby/gems/{major}.{minor}.0")
}

/// A gem activated from the folder of default specifications of a Ruby.
fn default_gem(ruby: &Ruby, name: &str, version: &str) -> (String, String, String) {
    (
        name.to_owned(),
        version.to_owned(),
        format!("{}/{name}-{version}.gemspec", ruby.default_specifications),
    )
}

/// A gem activated from the own gem folder of a Ruby.
fn own_gem(ruby: &Ruby, name: &str, version: &str) -> (String, String, String) {
    (
        name.to_owned(),
        version.to_owned(),
        format!(
            "{}/specifications/{name}-{version}.gemspec",
            ruby.gem_folder
        ),
    )
}

/// The findings at the gems a Ruby activated, each a name, a version and the
/// file of its specification.
fn unpinned_of(ruby: &Ruby, activated: &[(String, String, String)]) -> Vec<String> {
    let results = Results {
        documents: Vec::new(),
        activated: activated
            .iter()
            .map(|(name, version, specification)| Activated {
                name: name.clone(),
                version: version.clone(),
                specification: specification.clone(),
            })
            .collect(),
        ruby: ruby.clone(),
    };
    unpinned(&results)
}

/// The middle of every finding at a gem.
const CARRIES: &str =
    "a PDF is built only from the gems the register pins and from what Ruby itself carries.";

/// The finding at a gem that lies outside the folders of Ruby's own gems.
fn outside_ruby(gem: &str, specification: &str) -> String {
    format!(
        "Asciidoctor PDF loaded the gem {gem} from {specification}, which lies outside the \
         folders of Ruby's own gems: {CARRIES} Build with a Ruby that has only its own gems."
    )
}

/// The finding at a gem in the gem folder of a Ruby that is not on its list
/// of gems that became bundled.
fn not_listed(gem: &str, specification: &str, version: &str) -> String {
    format!(
        "Asciidoctor PDF loaded the gem {gem} from {specification}, which lies in the gem folder \
         of Ruby {version} but is not on the list of gems that became bundled \
         (Gem::BUNDLED_GEMS::SINCE), so the tool cannot take it for Ruby's own: {CARRIES} Build \
         with a Ruby that has only its own gems, or remove the gem from the gem folder of this \
         Ruby."
    )
}

#[test]
fn a_ruby_33_with_only_its_own_gems_passes() {
    // Ruby 3.3 loads `json`, `logger` and `bigdecimal` as default gems.
    let ruby = ruby(("3.3.13", "/ruby-3.3"), GEMS_33, Some(LIST_33));
    let found = unpinned_of(
        &ruby,
        &[
            default_gem(&ruby, "json", "2.7.2"),
            default_gem(&ruby, "logger", "1.6.0"),
            default_gem(&ruby, "bigdecimal", "3.1.5"),
        ],
    );
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn a_ruby_from_34_on_with_only_its_own_gems_passes() {
    // Ruby 3.4 bundles `bigdecimal` and keeps `logger` a default gem.
    let ruby_34 = ruby(("3.4.1", "/ruby-3.4"), GEMS_34, Some(LIST_34));
    let found = unpinned_of(
        &ruby_34,
        &[
            default_gem(&ruby_34, "json", "2.9.1"),
            default_gem(&ruby_34, "logger", "1.6.4"),
            own_gem(&ruby_34, "bigdecimal", "3.1.8"),
        ],
    );
    assert_eq!(found, Vec::<String>::new());

    // Ruby 4.0 bundles both. Its folders may be named through a link, as
    // Homebrew names the folder of a Ruby through `opt`, while RubyGems names
    // the specifications from where they lie: the folders are compared once
    // the links in them are followed.
    let folder = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(folder.path()).unwrap();
    let cellar = base.join("cellar/ruby/4.0.9");
    let own = cellar.join("lib/ruby/gems/4.0.0");
    fs::create_dir_all(own.join("specifications/default")).unwrap();
    fs::create_dir_all(base.join("opt")).unwrap();
    std::os::unix::fs::symlink(&cellar, base.join("opt/ruby")).unwrap();
    let linked = ruby(
        ("4.0.9", &base.join("opt/ruby").to_string_lossy()),
        GEMS_40,
        Some(LIST_40),
    );
    let real = ruby(("4.0.9", &cellar.to_string_lossy()), GEMS_40, Some(LIST_40));
    let found = unpinned_of(
        &linked,
        &[
            default_gem(&real, "json", "2.18.0"),
            own_gem(&real, "logger", "1.7.0"),
            own_gem(&real, "bigdecimal", "4.0.1"),
        ],
    );
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn a_link_to_a_default_specification_from_another_folder_makes_no_default_gem() {
    // RubyGems loads the code of a gem from beside its specification, so a
    // link in the user's folder to a default specification fails.
    let folder = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(folder.path()).unwrap();
    let ruby = ruby(("4.0.9", &base.to_string_lossy()), GEMS_40, Some(LIST_40));
    let defaults = PathBuf::from(&ruby.default_specifications);
    let user = base.join("home/.gem/ruby/4.0.0/specifications");
    fs::create_dir_all(&defaults).unwrap();
    fs::create_dir_all(&user).unwrap();
    let specification = defaults.join("forwardable-1.4.0.gemspec");
    fs::write(&specification, "").unwrap();
    let link = user.join("forwardable-1.4.0.gemspec");
    std::os::unix::fs::symlink(&specification, &link).unwrap();
    let link = link.to_string_lossy().into_owned();
    let found = unpinned_of(
        &ruby,
        &[("forwardable".to_owned(), "1.4.0".to_owned(), link.clone())],
    );
    assert_eq!(found, [outside_ruby("forwardable 1.4.0", &link)]);
}

#[test]
fn a_gem_installed_on_the_computer_that_the_pinned_set_would_load_fails_the_build() {
    let ruby = ruby(("3.3.13", "/ruby-3.3"), GEMS_33, Some(LIST_33));
    let gmagick = "/computer/gems/3.3.0/specifications/prawn-gmagick-0.0.9.gemspec";
    let hyphen = "/home/.gem/ruby/3.3.0/specifications/text-hyphen-1.5.0.gemspec";
    let found = unpinned_of(
        &ruby,
        &[
            default_gem(&ruby, "json", "2.7.2"),
            (
                "prawn-gmagick".to_owned(),
                "0.0.9".to_owned(),
                gmagick.to_owned(),
            ),
            (
                "text-hyphen".to_owned(),
                "1.5.0".to_owned(),
                hyphen.to_owned(),
            ),
        ],
    );
    assert_eq!(
        found,
        [
            outside_ruby("prawn-gmagick 0.0.9", gmagick),
            outside_ruby("text-hyphen 1.5.0", hyphen),
        ]
    );
}

#[test]
fn a_newer_version_of_a_gem_of_ruby_installed_beside_it_fails_the_build() {
    // A newer `json` takes the place of the default gem, and a newer `logger`
    // the place of the bundled one: their specifications lie beside Ruby.
    let ruby = ruby(("4.0.9", "/ruby-4.0"), GEMS_40, Some(LIST_40));
    let json = "/computer/gems/4.0.0/specifications/json-2.19.0.gemspec";
    let logger = "/computer/gems/4.0.0/specifications/logger-1.7.1.gemspec";
    let found = unpinned_of(
        &ruby,
        &[
            ("json".to_owned(), "2.19.0".to_owned(), json.to_owned()),
            ("logger".to_owned(), "1.7.1".to_owned(), logger.to_owned()),
        ],
    );
    assert_eq!(
        found,
        [
            outside_ruby("json 2.19.0", json),
            outside_ruby("logger 1.7.1", logger),
        ]
    );
}

#[test]
fn a_ruby_that_installs_gems_into_the_folder_of_its_bundled_gems_passes_only_those_it_ships() {
    // Such a Ruby keeps `prawn-gmagick` beside its bundled gems, and a second
    // `bigdecimal`, newer or older, beside the one it shipped. `rexml` was
    // bundled before 3.3 and Ruby 4.0 no longer lists it, so it fails by name
    // as a gem bundled from the start would.
    let mut gems = GEMS_40.to_vec();
    gems.extend([("prawn-gmagick", "0.0.9"), ("bigdecimal", "4.0.2")]);
    let newer = ruby(("4.0.9", "/opt/ruby"), &gems, Some(LIST_40));
    let folder = "/opt/ruby/lib/ruby/gems/4.0.0/specifications";
    let found = unpinned_of(
        &newer,
        &[
            own_gem(&newer, "prawn-gmagick", "0.0.9"),
            own_gem(&newer, "bigdecimal", "4.0.2"),
            own_gem(&newer, "rexml", "3.4.4"),
            own_gem(&newer, "logger", "1.7.0"),
        ],
    );
    assert_eq!(
        found,
        [
            not_listed(
                "prawn-gmagick 0.0.9",
                &format!("{folder}/prawn-gmagick-0.0.9.gemspec"),
                "4.0.9"
            ),
            format!(
                "Asciidoctor PDF loaded the gem bigdecimal 4.0.2 from \
                 {folder}/bigdecimal-4.0.2.gemspec, which is one of 2 versions of it in the gem \
                 folder of Ruby 4.0.9 (4.0.1, 4.0.2), where Ruby ships one, so the tool cannot \
                 tell which of them Ruby shipped: {CARRIES} Leave only the version of bigdecimal \
                 that this Ruby shipped in its gem folder, or build with a Ruby that has only its \
                 own gems."
            ),
            not_listed(
                "rexml 3.4.4",
                &format!("{folder}/rexml-3.4.4.gemspec"),
                "4.0.9"
            ),
        ]
    );
    // An older version beside the one it shipped fails as well, even where
    // RubyGems activated the shipped one.
    let mut gems = GEMS_40.to_vec();
    gems.push(("bigdecimal", "3.1.8"));
    let older = ruby(("4.0.9", "/opt/ruby"), &gems, Some(LIST_40));
    let found = unpinned_of(&older, &[own_gem(&older, "bigdecimal", "4.0.1")]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains(
            "which is one of 2 versions of it in the gem folder of Ruby 4.0.9 \
                           (4.0.1, 3.1.8)"
        ),
        "{found:?}"
    );
}

#[test]
fn a_gem_is_bundled_only_from_the_version_of_ruby_its_list_names() {
    // Ruby 3.4.1 lists `logger` as bundled only from 3.5.0, and Ruby 3.2,
    // which keeps no list, has no bundled gem that passes; its default gems
    // do.
    let ruby_34 = ruby(("3.4.1", "/ruby"), GEMS_34, Some(LIST_34));
    let ruby_32 = ruby(("3.2.3", "/ruby"), GEMS_32, None);
    for (ruby, json, gem) in [
        (&ruby_34, "2.9.1", ("logger", "1.6.4")),
        (&ruby_32, "2.6.3", ("bigdecimal", "3.1.3")),
    ] {
        let specification = format!(
            "{}/specifications/{}-{}.gemspec",
            ruby.gem_folder, gem.0, gem.1
        );
        let found = unpinned_of(
            ruby,
            &[default_gem(ruby, "json", json), own_gem(ruby, gem.0, gem.1)],
        );
        assert_eq!(
            found,
            [not_listed(
                &format!("{} {}", gem.0, gem.1),
                &specification,
                &ruby.version
            )]
        );
    }
}

#[test]
fn a_specification_in_the_gem_folder_that_cannot_be_read_fails_the_build_by_name() {
    let mut ruby = ruby(("4.0.9", "/ruby-4.0"), GEMS_40, Some(LIST_40));
    let broken = "/ruby-4.0/lib/ruby/gems/4.0.0/specifications/broken-1.0.gemspec";
    ruby.in_gem_folder.push(Gem {
        specification: broken.to_owned(),
        name: None,
        version: None,
    });
    let found = unpinned_of(&ruby, &[own_gem(&ruby, "logger", "1.7.0")]);
    assert_eq!(
        found,
        [format!(
            "The specification {broken} in the gem folder of Ruby 4.0.9 cannot be read, so the \
             tool cannot tell which gems that folder holds: {CARRIES} Repair or remove that file, \
             or build with a Ruby that has only its own gems."
        )]
    );
}

#[test]
fn a_gem_ruby_activated_that_is_not_its_own_fails_the_build() {
    let fixture = Fixture::new();
    fixture
        .results(&document("site/report.adoc"))
        .converted(&["<p>The report.</p>\n"])
        .mark(
            "pdf-results",
            &format!(
                "{{\"documents\":[{}],\"activated\":[{{\"name\":\"idn-ruby\",\"version\":\
                 \"0.1.5\",\"specification\":\"/computer/specifications/idn-ruby-0.1.5.gemspec\"\
                 }}],\"ruby\":{{\"version\":\"3.3.13\",\"default_specifications\":\
                 \"/ruby/specifications/default\",\"gem_folder\":\"/ruby\",\"in_gem_folder\":[],\
                 \"became_bundled\":{{}}}}}}",
                pdf_of("site/report.adoc", false, (None, None), &[])
            ),
        );
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        &format!(
            "::error::{}",
            outside_ruby(
                "idn-ruby 0.1.5",
                "/computer/specifications/idn-ruby-0.1.5.gemspec"
            )
        ),
    );
    has(&text, "Build the PDFs: failed");
    assert_eq!(fixture.outputs(), "");
}
