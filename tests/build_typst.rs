//! `nebensound-repo build typst`: the PDF of the one Typst document of a unit,
//! run from the tool.
//!
//! No real Typst runs here. The Typst compiler is a shell script that prints
//! how it was called, what of its environment it got and the fonts it was
//! handed, and acts the way the name of the file it compiles and the fixture
//! tell it: it reports an error or a warning, ends without a word, writes no
//! list of what it read or one that is no JSON, or writes no PDF. Otherwise it
//! writes a PDF that holds the file and the date it was given, and lists as
//! read the file itself and what the fixture's `reads` names for it. That the
//! real compiler builds the document is shown by the cases of the build, which
//! `cargo xtask check --all` runs through `build`. Hence Unix only: the gate
//! runs on Linux.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use nebensound_repo::Register;
use nebensound_repo::build::typst::{arguments, artifact, document, kept, pdf};
use nebensound_repo::build::{self, Build, Context, Machine};
use nebensound_repo::console::Console;
use nebensound_repo::files;
use nebensound_repo::output::Output;
use nebensound_repo::path::RelativePath;
use nebensound_repo::repository::Repository;
use nebensound_repo::setup::Environment;
use nebensound_repo::setup::find;
use support::{Git, call_with, program::executable};
use tempfile::TempDir;

/// The Typst compiler: what it was called with and what it got, then what the
/// name of the file it compiles asks for.
const TYPST: &str = r#"#!/bin/sh
here=$(cd "$(dirname "$0")/.." && pwd -P)
printf '%s\n' "typst $*"
printf '%s\n' "with $(export -p | grep -c TYPST_) TYPST variable(s), SOURCE_DATE_EPOCH ${SOURCE_DATE_EPOCH-unset}, https_proxy ${https_proxy-unset}"
created=; listing=; fonts=; file=; out=; next=
for arg in "$@"; do
  case "$next" in
    created) created=$arg ;;
    listing) listing=$arg ;;
    fonts) fonts=$arg ;;
    file) file=$arg; next=out; continue ;;
    out) out=$arg ;;
  esac
  next=
  case "$arg" in
    --creation-timestamp) next=created ;;
    --deps) next=listing ;;
    --font-path) next=fonts ;;
    --) next=file ;;
  esac
done
echo "fonts: $(ls "$fonts")"
case "$file" in
  *broken*) echo "$file:2:4: error: unknown variable: x" >&2; exit 1 ;;
  *warned*) echo "$file:1:0: warning: no text within stars" >&2 ;;
  *silent*) exit 3 ;;
esac
inputs="\"$file\""
for read in $(sed -n "s#^$file: ##p" "$here/reads" 2>/dev/null); do
  inputs="$inputs,\"$read\""
done
case "$file" in
  *unlisted*) ;;
  *garbled*) echo "not JSON" > "$listing" ;;
  *) printf '{"inputs":[%s],"outputs":["%s"]}\n' "$inputs" "$out" > "$listing" ;;
esac
case "$file" in
  *unwritten*) ;;
  *) printf 'PDF of %s, dated %s\n' "$file" "$created" > "$out" ;;
esac
exit 0
"#;

/// A program whose interpreter is not there: starting it fails.
const GARBAGE: &str = "#!/nonexistent/interpreter\n";

/// The declaration of the fixture: the repository checks its Typst files, and
/// `handbook` below it builds typst.
const DECLARATION: &str = r#"[repo]
audience = "public"
pipeline = { check = ["typst"] }

[component.handbook]
path     = "handbook"
pipeline = { build = "typst" }
"#;

/// When the fixture commits, as a Unix timestamp: 2026-01-01T00:00:00Z.
const COMMITTED: &str = "1767225600";

/// A repository with one commit, the Typst compiler on the search path, and
/// what it is told.
struct Fixture {
    base: TempDir,
    git: Git,
}

/// How one build is called.
struct Call {
    unit: &'static str,
    version: Option<&'static str>,
    root: Option<PathBuf>,
    temp: Option<PathBuf>,
    outputs: Option<PathBuf>,
}

impl Call {
    fn of(unit: &'static str) -> Self {
        Self {
            unit,
            version: Some("1.2.3-pr.4"),
            root: None,
            temp: None,
            outputs: None,
        }
    }
}

impl Fixture {
    /// The unit `handbook` with a document that includes a chapter, a font
    /// file, a font file behind a link and a Typst file of another unit, and
    /// the Typst compiler on the search path.
    fn new() -> Self {
        let base = tempfile::tempdir().unwrap();
        executable(&base.path().join("bin/typst"), TYPST);
        let utilities = base.path().join("utilities");
        fs::create_dir_all(&utilities).unwrap();
        let computer = std::env::var_os("PATH").unwrap_or_default();
        for utility in ["dirname", "grep", "ls", "sed"] {
            let found = find::search(utility, &computer, false).unwrap();
            std::os::unix::fs::symlink(found, utilities.join(utility)).unwrap();
        }
        fs::create_dir_all(base.path().join("tmp")).unwrap();
        let fixture = Self {
            base,
            git: Git::new(),
        };
        fixture.git.write(&[
            (".nebensound/repo.toml", DECLARATION),
            (
                "handbook/handbook.typ",
                "= Handbook\n\n#include \"chapters/intro.typ\"\n",
            ),
            ("handbook/chapters/intro.typ", "== Introduction\n"),
            ("handbook/fonts/Brand.ttf", "not really a font"),
            ("outside.typ", "= Outside\n"),
        ]);
        std::os::unix::fs::symlink(
            "Brand.ttf",
            fixture.root().join("handbook/fonts/Linked.ttf"),
        )
        .unwrap();
        fixture.git.commit("chore: start");
        fixture.reads("handbook/handbook.typ: handbook/chapters/intro.typ handbook/logo.png\n");
        fixture
    }

    fn root(&self) -> PathBuf {
        fs::canonicalize(self.git.path()).unwrap()
    }

    fn base(&self) -> PathBuf {
        fs::canonicalize(self.base.path()).unwrap()
    }

    /// What the compilation of each file reads besides the file, one file a
    /// line: `<file>: <read> <read> …`.
    fn reads(&self, lines: &str) {
        fs::write(self.base().join("reads"), lines).unwrap();
    }

    /// Builds as `call` says: the exit code and what it printed.
    fn run(&self, call: &Call) -> (u8, String) {
        self.run_with(call, &self.base().join("bin"))
    }

    /// [`Self::run`] with Typst looked for in `bin`.
    fn run_with(&self, call: &Call, bin: &Path) -> (u8, String) {
        let root = call.root.clone().unwrap_or_else(|| self.root());
        let repository = Repository::at(&root);
        // What the check typst covers below the unit, what an `[[exclude]]`
        // takes out of it there, and every file Git tracks, as the tool hands
        // them to the build, read off the fixture's own repository.
        let central = support::central();
        let analysis = Repository::at(self.root()).analyse_files(&central).unwrap();
        let unit = RelativePath::new(call.unit).unwrap();
        let covered = |check: &str| -> Vec<RelativePath> {
            files::covered(&analysis, check, &unit)
                .into_iter()
                .cloned()
                .collect()
        };
        let excluded = |check: &str| -> Vec<RelativePath> {
            files::excluded(&analysis, &central, check, &unit)
                .into_iter()
                .cloned()
                .collect()
        };
        let tracked: Vec<RelativePath> = analysis
            .tree
            .files()
            .into_iter()
            .map(|(node, _)| node.path.clone())
            .collect();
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
        // An empty folder of the tool: no pinned copy is found, so the one
        // on the search path is.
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
        let context = Context {
            repository: &repository,
            covered: &covered,
            excluded: &excluded,
            files: &[],
            tracked: &tracked,
            root: &root,
            search_path: &search_path,
            temp: &temp,
            variables: &read,
            register: &register,
            env: &env,
            machine: &machine,
            component: Some("handbook"),
            version: call.version,
            // The preset typst-document selects no version writer.
            writers: &[],
            published: true,
        };
        let mut out = Vec::new();
        let mut console = Console::new(&mut out, true);
        let code = build::run(&context, Build::Typst, &unit, &mut console);
        let code = console.end(code);
        (code, String::from_utf8(out).unwrap())
    }

    fn build(&self) -> (u8, String) {
        self.run(&Call::of("handbook"))
    }

    fn outputs(&self) -> String {
        fs::read_to_string(self.base().join("outputs")).unwrap_or_default()
    }

    /// The one file the last build hands on, as the outputs name it.
    fn pdf(&self) -> PathBuf {
        let outputs = self.outputs();
        let path = outputs
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix("path="))
            .unwrap();
        PathBuf::from(path)
    }
}

fn has(text: &str, line: &str) {
    assert!(
        text.lines().any(|found| found == line),
        "no line {line:?} in\n{text}"
    );
}

/// The lines Typst printed about how it was called, one per compilation.
fn compiled(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| line.starts_with("typst "))
        .collect()
}

#[test]
fn the_artifact_carries_the_path_the_version_and_the_commit() {
    assert_eq!(artifact(".", "1.0.0", "abc"), "document-.@1.0.0@abc");
    assert_eq!(
        artifact("docs/hand book", "0.2.0-pr.7", "abc"),
        "document-docs%2Fhand%20book@0.2.0-pr.7@abc"
    );
}

#[test]
fn the_pdf_is_named_after_its_document() {
    for (document, name) in [
        ("handbook.typ", "handbook.pdf"),
        ("docs/handbook/handbook.typ", "handbook.pdf"),
        ("Handbook_v2-final.typ", "Handbook_v2-final.pdf"),
        ("notes.v1.typ", "notes.v1.pdf"),
        ("notes", "notes.pdf"),
    ] {
        assert_eq!(pdf(document), name, "{document}");
        assert!(kept(name), "{name}");
    }
}

#[test]
fn a_name_is_kept_of_ascii_letters_digits_dots_dashes_and_underscores_alone() {
    for name in ["handbook.pdf", "Handbook_v2-final.1.pdf", "2026.pdf"] {
        assert!(kept(name), "{name}");
    }
    for name in [
        "Handbook v2.pdf",
        "\u{dc}bersicht.pdf",
        ".notes.pdf",
        ".typ.pdf",
        "hand|book.pdf",
        "hand\\book.pdf",
        "hand:book.pdf",
    ] {
        assert!(!kept(name), "{name:?}");
    }
}

#[test]
fn a_compilation_is_dated_by_the_commit_and_names_what_it_read() {
    let expected: Vec<OsString> = [
        "--color",
        "never",
        "compile",
        "--root",
        "docs",
        "--ignore-system-fonts",
        "--font-path",
        "/work/fonts",
        "--package-path",
        "/work/packages",
        "--package-cache-path",
        "/work/cache",
        "--creation-timestamp",
        COMMITTED,
        "--deps",
        "/work/2.json",
        "--deps-format",
        "json",
        "--diagnostic-format",
        "short",
        "--format",
        "pdf",
        "--",
        "docs/main.typ",
        "/work/2.pdf",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    assert_eq!(
        arguments(
            "docs",
            Path::new("/work"),
            "docs/main.typ",
            1_767_225_600,
            2
        ),
        expected
    );
}

#[test]
fn the_document_is_the_one_file_no_other_reads() {
    let read = |files: &[&str]| files.iter().map(|file| (*file).to_owned()).collect();
    // A document that imports a template, includes a chapter and shows an
    // image; the template and the chapter are its parts.
    let files: Vec<(&str, Vec<String>)> = vec![
        ("chapters/intro.typ", read(&["chapters/intro.typ"])),
        (
            "main.typ",
            read(&["template.typ", "chapters/intro.typ", "main.typ", "logo.png"]),
        ),
        ("template.typ", read(&["template.typ"])),
    ];
    assert_eq!(document(".", &files), Ok(1));
    // One file alone is the document.
    assert_eq!(document(".", &[("notes.typ", Vec::new())]), Ok(0));
    // Two files that no other one reads are two documents.
    assert_eq!(
        document(
            "docs",
            &[
                ("docs/a.typ", read(&["docs/a.typ"])),
                ("docs/b.typ", read(&["docs/b.typ", "docs/part.typ"])),
                ("docs/part.typ", read(&["docs/part.typ"])),
            ]
        ),
        Err(
            "'docs' holds 2 Typst documents, files no other file of it reads: docs/a.typ, \
             docs/b.typ. A unit builds the PDF of one document: give each document a unit of its \
             own, or have one of them include the others."
                .to_owned()
        )
    );
    // Files that read each other leave no document.
    assert_eq!(
        document(
            ".",
            &[("a.typ", read(&["b.typ"])), ("b.typ", read(&["a.typ"]))]
        ),
        Err(
            "Every Typst file of '.' is read by another one, so none of them is the document \
             whose PDF the unit builds."
                .to_owned()
        )
    );
}

#[test]
fn a_unit_builds_the_pdf_of_its_document() {
    let fixture = Fixture::new();
    let (code, text) = fixture.build();
    assert_eq!(code, 0, "{text}");
    has(
        &text,
        &format!(
            "'handbook' holds 2 Typst file(s) at 1.2.3-pr.4, committed at {COMMITTED}; its \
             artifact is 'document-handbook@1.2.3-pr.4@{}'.",
            fixture.git.head()
        ),
    );
    // Every Typst file of the unit is compiled on its own, the file of the
    // other unit is not, and each compilation is dated by the commit.
    let calls = compiled(&text);
    assert_eq!(calls.len(), 2, "{text}");
    for (index, file) in ["handbook/chapters/intro.typ", "handbook/handbook.typ"]
        .iter()
        .enumerate()
    {
        let call = calls[index];
        assert!(
            call.starts_with("typst --color never compile --root handbook --ignore-system-fonts"),
            "{call}"
        );
        assert!(
            call.contains(&format!("--creation-timestamp {COMMITTED} --deps ")),
            "{call}"
        );
        assert!(
            call.contains(&format!(
                "/{index}.json --deps-format json --diagnostic-format short --format pdf -- \
                 {file} "
            )),
            "{call}"
        );
        assert!(call.ends_with(&format!("/{index}.pdf")), "{call}");
    }
    assert!(!text.contains("outside.typ"), "{text}");
    // Typst gets the proxy, none of its own variables and the one font file
    // of the unit the tool reads; the one behind a link is left out.
    let isolated = text
        .lines()
        .filter(|line| {
            line.starts_with(
                "with 0 TYPST variable(s), SOURCE_DATE_EPOCH unset, https_proxy http://127.0.0.1:",
            )
        })
        .count();
    assert_eq!(isolated, 2, "{text}");
    has(&text, "fonts: 0-Brand.ttf");
    assert!(
        text.contains("handbook/fonts/Linked.ttf is left out: it is a symbolic link"),
        "{text}"
    );
    has(
        &text,
        "'handbook/handbook.typ' is the document of 'handbook', and its PDF is handbook.pdf.",
    );
    let commit = fixture.git.head();
    let pdf = fixture.pdf();
    assert_eq!(
        fixture.outputs(),
        format!(
            "artifact=document-handbook@1.2.3-pr.4@{commit}\npath={}\n",
            pdf.display()
        )
    );
    // The build leaves one file, the PDF of the document, where it made it:
    // the PDF of the part and everything else Typst wrote are gone.
    assert!(pdf.starts_with(fixture.base().join("tmp")), "{pdf:?}");
    let left: Vec<String> = fs::read_dir(pdf.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["handbook.pdf"]);
    let bytes = fs::read(&pdf).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&bytes),
        format!("PDF of handbook/handbook.typ, dated {COMMITTED}\n")
    );
    has(
        &text,
        &format!(
            "{}  {}",
            nebensound_repo::build::cargo_package::sha256(&bytes),
            pdf.display()
        ),
    );
}

#[test]
fn two_builds_of_the_same_commit_give_the_same_file() {
    // The date of the document is the time of the commit, not the time of
    // the build, so a second build of the commit, later, gives the same
    // bytes.
    let fixture = Fixture::new();
    let (code, text) = fixture.build();
    assert_eq!(code, 0, "{text}");
    let first = fixture.pdf();
    std::thread::sleep(Duration::from_millis(1100));
    let (code, text) = fixture.build();
    assert_eq!(code, 0, "{text}");
    let second = fixture.pdf();
    assert_ne!(first, second);
    assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());
    assert_eq!(
        fs::read_to_string(&second).unwrap(),
        format!("PDF of handbook/handbook.typ, dated {COMMITTED}\n")
    );
}

#[test]
fn every_file_of_the_unit_is_compiled_and_every_finding_reported() {
    let fixture = Fixture::new();
    fixture.git.write(&[
        ("handbook/broken.typ", "= Broken\n#x\n"),
        ("handbook/warned.typ", "= Warned\n"),
    ]);
    fixture.git.commit("docs: two more");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    assert_eq!(compiled(&text).len(), 4, "{text}");
    has(
        &text,
        "::error file=handbook/broken.typ,line=2,col=5::handbook/broken.typ:2:5: unknown variable: x",
    );
    has(
        &text,
        "::error file=handbook/warned.typ,line=1,col=1::handbook/warned.typ:1:1: no text within stars (a warning of \
         Typst, which fails the build as an error does)",
    );
    has(&text, "Compile the files: failed");
    assert!(!text.contains("is the document of"), "{text}");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn a_compilation_that_ends_without_a_word_fails_the_build() {
    let fixture = Fixture::new();
    fixture.git.write(&[("handbook/silent.typ", "= Silent\n")]);
    fixture.git.commit("docs: a silent one");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=handbook/silent.typ::handbook/silent.typ: Typst ended with exit status 3 although it printed \
         no error, so its result cannot be trusted; its output stands in the log",
    );
}

#[test]
fn several_documents_in_one_unit_fail_the_build() {
    let fixture = Fixture::new();
    fixture.git.write(&[("handbook/notes.typ", "= Notes\n")]);
    fixture.git.commit("docs: notes");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error::'handbook' holds 2 Typst documents, files no other file of it reads: \
         handbook/handbook.typ, handbook/notes.typ. A unit builds the PDF of one document: give \
         each document a unit of its own, or have one of them include the others.",
    );
    has(&text, "Hand on the document: failed");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn what_a_compilation_read_has_to_be_named() {
    for (name, said) in [
        ("garbled", "expected ident at line 1 column 2"),
        ("unlisted", "No such file or directory"),
    ] {
        let fixture = Fixture::new();
        let file = format!("handbook/{name}.typ");
        fixture.git.write(&[(file.as_str(), "= Part\n")]);
        fixture.git.commit("docs: a part");
        fixture.reads(&format!("handbook/handbook.typ: {file}\n"));
        let (code, text) = fixture.build();
        assert_eq!(code, 1, "{name}: {text}");
        assert!(
            text.contains(&format!(
                "::error file={file}::{file}: what Typst read to compile it cannot be told: "
            )),
            "{name}: {text}"
        );
        assert!(text.contains(said), "{name}: {text}");
    }
}

#[test]
fn a_pdf_typst_did_not_write_fails_the_build() {
    let fixture = Fixture::new();
    fixture.git.remove("handbook/handbook.typ");
    fixture.git.write(&[(
        "handbook/unwritten.typ",
        "#include \"chapters/intro.typ\"\n",
    )]);
    fixture.git.commit("docs: renamed");
    fixture.reads("handbook/unwritten.typ: handbook/chapters/intro.typ\n");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(
            "::error file=handbook/unwritten.typ::handbook/unwritten.typ: its PDF cannot be handed on as unwritten.pdf: "
        ),
        "{text}"
    );
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn a_document_whose_pdf_github_would_rename_fails_the_build() {
    // A space, a letter outside ASCII and a dot at the start: GitHub would
    // rename the first two as an asset, and the upload leaves out the third.
    for (document, name) in [
        ("hand book.typ", "hand book.pdf"),
        ("\u{dc}bersicht.typ", "\u{dc}bersicht.pdf"),
        (".notes.typ", ".notes.pdf"),
    ] {
        let fixture = Fixture::new();
        fixture.git.remove("handbook/handbook.typ");
        fixture.git.remove("handbook/chapters/intro.typ");
        let path = format!("handbook/{document}");
        fixture.git.write(&[(path.as_str(), "= Handbook\n")]);
        fixture.git.commit("docs: renamed");
        let (code, text) = fixture.build();
        assert_eq!(code, 1, "{document}: {text}");
        let said = format!(
            "::{path}: its PDF would be named {name}, which GitHub would not keep as the name of a \
             release asset as it is: rename the document to a name of ASCII letters, digits, \
             '.', '-' and '_' that does not start with a dot"
        );
        assert!(
            text.lines()
                .any(|line| line.starts_with("::error file=handbook/") && line.ends_with(&said)),
            "{document}: {text}"
        );
        assert!(!text.contains("is the document of"), "{document}: {text}");
        assert_eq!(fixture.outputs(), "", "{document}");
    }
}

#[test]
fn the_files_are_read_as_the_check_reads_them() {
    let fixture = Fixture::new();
    fixture.git.write(&[("handbook/gone.typ", "= Gone\n")]);
    std::os::unix::fs::symlink("handbook.typ", fixture.root().join("handbook/linked.typ")).unwrap();
    fs::write(fixture.root().join("handbook/latin.typ"), b"= Caf\xe9\n").unwrap();
    fixture.git.commit("docs: more files");
    fs::remove_file(fixture.root().join("handbook/gone.typ")).unwrap();
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error file=handbook/gone.typ::handbook/gone.typ: cannot be read: "),
        "{text}"
    );
    assert!(
        text.contains(
            "::error file=handbook/latin.typ::handbook/latin.typ: not valid Typst: it is not UTF-8 (invalid utf-8 \
             sequence"
        ),
        "{text}"
    );
    assert!(
        text.contains("handbook/linked.typ is left out: it is a symbolic link"),
        "{text}"
    );
    has(&text, "Find the Typst files of the unit: failed");
    assert!(compiled(&text).is_empty(), "{text}");
}

#[test]
fn a_typst_file_of_the_unit_excluded_as_a_whole_fails_the_build() {
    // Without the document, nothing would read the chapter, and the chapter
    // would come out as the document. A Typst file excluded outside the unit,
    // and a file of the unit excluded that is no Typst file, are no concern
    // of the build.
    let fixture = Fixture::new();
    let declaration = format!(
        "{DECLARATION}\n\
         [[exclude]]\npath = \"handbook/handbook.typ\"\nreason = \"a draft\"\n\n\
         [[exclude]]\npath = \"handbook/notes.md\"\nreason = \"a draft\"\n\n\
         [[exclude]]\npath = \"outside.typ\"\nreason = \"a draft\"\n"
    );
    fixture.git.write(&[
        (".nebensound/repo.toml", declaration.as_str()),
        ("handbook/notes.md", "# Notes\n"),
    ]);
    fixture.git.commit("docs: exclude the document");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=handbook/handbook.typ::handbook/handbook.typ: is taken out of the check typst as a whole by an \
         [[exclude]] entry, and the build needs every Typst file of the unit to tell which one is \
         the document: remove the entry, or, if the file is not part of the document, move it out \
         of the unit",
    );
    assert!(!text.contains("file=outside.typ"), "{text}");
    assert!(!text.contains("file=handbook/notes.md"), "{text}");
    has(&text, "Find the Typst files of the unit: failed");
    assert!(compiled(&text).is_empty(), "{text}");
    assert!(!text.contains("is the document of"), "{text}");
}

#[test]
fn a_unit_without_a_typst_file_builds_nothing() {
    let fixture = Fixture::new();
    fixture.git.remove("handbook/handbook.typ");
    fixture.git.remove("handbook/chapters/intro.typ");
    fixture.git.commit("chore: no document");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error::'handbook' builds typst but holds no Typst file the check typst checks.",
    );
}

#[test]
fn a_unit_without_a_version_of_the_run_has_no_document_to_name() {
    let fixture = Fixture::new();
    let mut call = Call::of("handbook");
    call.version = None;
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error::The plan gives 'handbook' no version of this run, so there is no version to \
         name its document after.",
    );
}

#[test]
fn a_folder_that_is_no_repository_has_no_commit() {
    let fixture = Fixture::new();
    let mut call = Call::of("handbook");
    call.root = Some(fixture.base());
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::The commit of the build is not known: "),
        "{text}"
    );
}

#[test]
fn without_typst_nothing_is_compiled() {
    let fixture = Fixture::new();
    let empty = fixture.base().join("empty");
    fs::create_dir_all(&empty).unwrap();
    let (code, text) = fixture.run_with(&Call::of("handbook"), &empty);
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error::typst 0.15.1 is neither pinned in the tool's folder nor on the computer; \
         `nebensound-repo setup typst` installs it",
    );

    let garbage = fixture.base().join("garbage");
    executable(&garbage.join("typst"), GARBAGE);
    let (code, text) = fixture.run_with(&Call::of("handbook"), &garbage);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::Typst cannot be started: "),
        "{text}"
    );
}

#[test]
fn without_a_folder_for_the_document_nothing_is_compiled() {
    let fixture = Fixture::new();
    let mut call = Call::of("handbook");
    call.temp = Some(fixture.base().join("missing"));
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(&format!(
            "::error::no folder can be made in {} for the document: ",
            fixture.base().join("missing").display()
        )),
        "{text}"
    );
    assert!(compiled(&text).is_empty(), "{text}");
}

#[test]
fn outputs_that_cannot_be_written_fail_the_build() {
    let fixture = Fixture::new();
    let mut call = Call::of("handbook");
    call.outputs = Some(fixture.base().join("missing/outputs"));
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::the outputs of the step cannot be written to "),
        "{text}"
    );
}

#[test]
fn the_call_hands_the_build_the_files_the_check_covers() {
    // Through the tool's entry, which hands the build what the check typst
    // covers below the unit and the files Git tracks. Whether Typst is pinned
    // on this computer is the computer's business, so only the step that
    // finds the files is held to its result.
    let fixture = Fixture::new();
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
            "typst",
            "--",
            "handbook",
        ],
        &variables,
        Output::Workflow,
    );
    assert!(
        text.lines()
            .any(|line| line.starts_with("'handbook' holds 2 Typst file(s) at ")),
        "{text}"
    );
}
