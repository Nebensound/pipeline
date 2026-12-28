//! `nebensound-repo build static`: the files of one unit that Git tracks, as
//! they are, packed into a site, run from the tool.
//!
//! The build starts no program, so it runs here as it runs in a job, with an
//! empty search path. Symbolic links and modes of files are those of Unix, and
//! the gate runs on Linux.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::time::Duration;

use nebensound_repo::Register;
use nebensound_repo::build::asciidoctor::TAR;
use nebensound_repo::build::r#static::{POINTER, place, pointer};
use nebensound_repo::build::{self, Build, Context, Machine};
use nebensound_repo::console::Console;
use nebensound_repo::files;
use nebensound_repo::output::Output;
use nebensound_repo::path::RelativePath;
use nebensound_repo::repository::Repository;
use nebensound_repo::setup::Environment;
use support::{Git, call_with};
use tempfile::TempDir;

/// The declaration of the fixture: `brand` is a site of files as they are,
/// and an `[[exclude]]` takes a draft out of the checks, not out of the site.
const DECLARATION: &str = r#"[repo]
audience = "public"
pipeline = "none"

[component.brand]
path     = "brand"
pipeline = "static-site"

[[exclude]]
path   = "brand/draft.svg"
reason = "a draft of the next logo, held to no format yet"
"#;

/// The logo of the fixture.
const LOGO: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 8 8\"/>\n";

/// The font of the fixture: bytes that are no text.
const FONT: &[u8] = b"wOF2\x00\x01\x00\x00\xff\xfe";

/// A repository with one commit.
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
    /// The unit `brand` with a logo, a font in a folder, a file below a
    /// hidden folder and a draft its declaration takes out of the checks, and
    /// a file of no unit but the repository. The logo can be run, as a file of a
    /// repository may be by mistake.
    fn new() -> Self {
        let base = tempfile::tempdir().unwrap();
        fs::create_dir_all(base.path().join("tmp")).unwrap();
        let fixture = Self {
            base,
            git: Git::new(),
        };
        fixture.git.write(&[
            (".nebensound/repo.toml", DECLARATION),
            ("brand/logo.svg", LOGO),
            (
                "brand/.well-known/brand.json",
                "{ \"name\": \"Orchard\" }\n",
            ),
            ("brand/draft.svg", "<svg/>\n"),
            ("outside.svg", "<svg/>\n"),
        ]);
        fs::create_dir_all(fixture.root().join("brand/fonts")).unwrap();
        fs::write(fixture.root().join("brand/fonts/open-sans.woff2"), FONT).unwrap();
        fs::set_permissions(
            fixture.root().join("brand/logo.svg"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        fixture.git.commit("feat: the brand");
        fixture
    }

    fn root(&self) -> PathBuf {
        fs::canonicalize(self.git.path()).unwrap()
    }

    fn base(&self) -> PathBuf {
        fs::canonicalize(self.base.path()).unwrap()
    }

    /// Builds as `call` says, with the files the tool hands the build: the
    /// exit code and what it printed.
    fn run(&self, call: &Call) -> (u8, String) {
        let root = call.root.clone().unwrap_or_else(|| self.root());
        let repository = Repository::at(&root);
        // What the unit holds, as the tool hands it to the build, read off
        // the fixture's own repository.
        let analysis = Repository::at(self.root())
            .analyse_files(&support::central())
            .unwrap();
        let unit = RelativePath::new(call.unit).unwrap();
        let held: Vec<RelativePath> = files::below(&analysis, &unit)
            .into_iter()
            .cloned()
            .collect();
        // The build starts no program, so it finds none.
        let search_path = OsStr::new("");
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
        search_path.clone_into(&mut env.search_path);
        let register = Register::builtin().unwrap();
        let machine = Machine::current();
        let context = Context {
            repository: &repository,
            covered: &|_| Vec::new(),
            excluded: &|_| Vec::new(),
            files: &held,
            tracked: &[],
            root: &root,
            search_path,
            temp: &temp,
            variables: &read,
            register: &register,
            env: &env,
            machine: &machine,
            component: Some("brand"),
            version: call.version,
            writers: &[],
            published: true,
        };
        let mut out = Vec::new();
        let mut console = Console::new(&mut out, true);
        let code = build::run(&context, Build::Static, &unit, &mut console);
        let code = console.end(code);
        (code, String::from_utf8(out).unwrap())
    }

    fn build(&self) -> (u8, String) {
        self.run(&Call::of("brand"))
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

    /// The entries of the tar the outputs name.
    fn site(&self) -> Vec<(String, Vec<u8>)> {
        site(&fs::read(self.tar()).unwrap())
    }
}

/// The paths and contents of the entries of the tar `bytes`, a folder with
/// `/` behind its path, after each entry is held to the form of a site: a file
/// or a folder, with the time 0, the owner and group 0 without names, and the
/// mode `644` for a file and `755` for a folder.
fn site(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = tar::Archive::new(bytes);
    archive
        .entries()
        .unwrap()
        .map(|entry| {
            let mut entry = entry.unwrap();
            let header = entry.header().clone();
            let path = String::from_utf8(header.path_bytes().into_owned()).unwrap();
            let mut content = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut content).unwrap();
            assert_eq!(header.mtime().unwrap(), 0, "{path}");
            assert_eq!(
                (header.uid().unwrap(), header.gid().unwrap()),
                (0, 0),
                "{path}"
            );
            assert_eq!(header.username_bytes(), Some(&b""[..]), "{path}");
            assert_eq!(header.groupname_bytes(), Some(&b""[..]), "{path}");
            match header.entry_type() {
                tar::EntryType::Regular => {
                    assert_eq!(header.mode().unwrap(), 0o644, "{path}");
                    (path, content)
                }
                tar::EntryType::Directory => {
                    assert_eq!(header.mode().unwrap(), 0o755, "{path}");
                    (format!("{path}/"), content)
                }
                other => panic!("{path} is neither a file nor a folder: {other:?}"),
            }
        })
        .collect()
}

/// [`site`] without the contents.
fn paths(entries: &[(String, Vec<u8>)]) -> Vec<&str> {
    entries.iter().map(|(path, _)| path.as_str()).collect()
}

fn has(text: &str, line: &str) {
    assert!(
        text.lines().any(|found| found == line),
        "no line {line:?} in\n{text}"
    );
}

fn path(text: &str) -> RelativePath {
    RelativePath::new(text).unwrap()
}

#[test]
fn a_file_lies_in_the_site_at_its_path_from_the_unit() {
    assert_eq!(place(&path("brand"), &path("brand/logo.svg")), "logo.svg");
    assert_eq!(
        place(&path("assets/brand"), &path("assets/brand/fonts/a.woff2")),
        "fonts/a.woff2"
    );
    assert_eq!(
        place(&RelativePath::root(), &path("brand/logo.svg")),
        "brand/logo.svg"
    );
    // A unit that is one file is a site of that file, under its name.
    assert_eq!(
        place(&path("brand/logo.svg"), &path("brand/logo.svg")),
        "logo.svg"
    );
}

#[test]
fn the_files_git_tracks_are_the_site_as_they_are() {
    let fixture = Fixture::new();
    let (code, text) = fixture.build();
    assert_eq!(code, 0, "{text}");
    has(
        &text,
        "brand/.well-known/brand.json -> .well-known/brand.json",
    );
    has(
        &text,
        "brand/fonts/open-sans.woff2 -> fonts/open-sans.woff2",
    );
    has(&text, "brand/draft.svg -> draft.svg");
    has(&text, "brand/logo.svg -> logo.svg");
    has(
        &text,
        &format!(
            "'brand' holds 4 file(s) at 1.2.3-pr.4; its artifact is \
             'site-brand@1.2.3-pr.4@{}'.",
            fixture.git.head()
        ),
    );
    has(&text, "The site of 'brand' is packed into artifact.tar.");
    let tar = fixture.tar();
    assert_eq!(
        fixture.outputs(),
        format!(
            "artifact=site-brand@1.2.3-pr.4@{}\npath={}\n",
            fixture.git.head(),
            tar.display()
        )
    );
    // The build leaves one file, the tar, where it made it: the files it
    // copied there are gone.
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
    // Exactly the files of the unit, each as it is, below a hidden folder
    // as well, the draft the declaration takes out of the checks among them,
    // each folder before what it holds, and the logo that can be run with the
    // mode of every file.
    let expected: [(&str, &[u8]); 6] = [
        (".well-known/", b""),
        (".well-known/brand.json", b"{ \"name\": \"Orchard\" }\n"),
        ("draft.svg", b"<svg/>\n"),
        ("fonts/", b""),
        ("fonts/open-sans.woff2", FONT),
        ("logo.svg", LOGO.as_bytes()),
    ];
    assert_eq!(
        site(&bytes),
        expected.map(|(path, content)| (path.to_owned(), content.to_vec()))
    );
    // Nothing in the repository changed.
    assert_eq!(fixture.git.run(&["status", "--porcelain"]), "");
}

#[test]
fn an_untracked_file_is_not_in_the_site_and_an_excluded_file_is() {
    let fixture = Fixture::new();
    // A file nobody added, beside the draft the declaration takes out of the
    // checks: an exclusion concerns the checks, not the site.
    fs::write(fixture.root().join("brand/untracked.svg"), "<svg/>\n").unwrap();
    let (code, text) = fixture.build();
    assert_eq!(code, 0, "{text}");
    has(&text, "brand/draft.svg -> draft.svg");
    assert!(!text.contains("untracked.svg"), "{text}");
    assert_eq!(
        paths(&fixture.site()),
        [
            ".well-known/",
            ".well-known/brand.json",
            "draft.svg",
            "fonts/",
            "fonts/open-sans.woff2",
            "logo.svg"
        ]
    );
}

#[test]
fn the_same_files_give_the_same_bytes() {
    let fixture = Fixture::new();
    let (code, text) = fixture.build();
    assert_eq!(code, 0, "{text}");
    let first = fs::read(fixture.tar()).unwrap();
    // A second build, later and into a folder of its own.
    std::thread::sleep(Duration::from_millis(1100));
    fs::remove_file(fixture.base().join("outputs")).unwrap();
    let (code, text) = fixture.build();
    assert_eq!(code, 0, "{text}");
    assert_eq!(fs::read(fixture.tar()).unwrap(), first);
}

#[test]
fn the_repository_itself_is_refused_as_a_site() {
    let fixture = Fixture::new();
    let (code, text) = fixture.run(&Call::of("."));
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error::'.' is the repository itself, and its site would hold every file of the \
         repository, its declaration and its workflows among them: keep the files of the site in \
         a folder of their own and make that folder the unit.",
    );
    has(&text, "Find the files of the unit: failed");
    assert!(!text.contains(".nebensound/repo.toml ->"), "{text}");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn a_unit_that_is_one_file_is_a_site_of_that_file() {
    let fixture = Fixture::new();
    let (code, text) = fixture.run(&Call::of("brand/logo.svg"));
    assert_eq!(code, 0, "{text}");
    has(&text, "brand/logo.svg -> logo.svg");
    assert_eq!(
        fixture.site(),
        [("logo.svg".to_owned(), LOGO.as_bytes().to_vec())]
    );
}

#[test]
fn a_symbolic_link_fails_the_build_by_its_name() {
    let fixture = Fixture::new();
    // A link Git tracks, and a folder of the checkout that became a link to
    // one outside the repository, the two fonts Git tracks behind it.
    symlink("logo.svg", fixture.root().join("brand/current.svg")).unwrap();
    fs::write(
        fixture.root().join("brand/fonts/open-sans-bold.woff2"),
        FONT,
    )
    .unwrap();
    fixture.git.commit("feat: the current logo and a bold font");
    let elsewhere = fixture.base().join("fonts");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("open-sans.woff2"), FONT).unwrap();
    fs::write(elsewhere.join("open-sans-bold.woff2"), FONT).unwrap();
    fs::remove_dir_all(fixture.root().join("brand/fonts")).unwrap();
    symlink(&elsewhere, fixture.root().join("brand/fonts")).unwrap();
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    // Each link once, the folder too, whatever lies behind it.
    for link in ["brand/current.svg", "brand/fonts"] {
        let finding = format!(
            "::error file={link}::{link}: is a symbolic link, and a site holds no link: GitHub Pages \
             takes a tar of nothing but files and folders, so keep the file itself here."
        );
        let found = text.lines().filter(|line| *line == finding).count();
        assert_eq!(found, 1, "{finding}\n{text}");
    }
    has(&text, "Find the files of the unit: failed");
    assert!(!text.contains("Pack the site"), "{text}");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn what_is_no_file_fails_the_build_by_its_name() {
    let fixture = Fixture::new();
    // A folder where Git tracks a file, and a file Git tracks that is gone.
    fs::remove_file(fixture.root().join("brand/.well-known/brand.json")).unwrap();
    fs::create_dir(fixture.root().join("brand/.well-known/brand.json")).unwrap();
    fixture.git.remove("brand/logo.svg");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=brand/.well-known/brand.json::brand/.well-known/brand.json: is no regular file, and a site holds nothing \
         but files and folders.",
    );
    assert!(
        text.contains("::error file=brand/logo.svg::brand/logo.svg: cannot be read: "),
        "{text}"
    );
    has(&text, "Find the files of the unit: failed");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn a_file_that_cannot_be_read_fails_the_build_by_its_name() {
    let fixture = Fixture::new();
    let logo = fixture.root().join("brand/logo.svg");
    fs::set_permissions(&logo, fs::Permissions::from_mode(0o000)).unwrap();
    let (code, text) = fixture.build();
    fs::set_permissions(&logo, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error file=brand/logo.svg::brand/logo.svg: cannot be read: "),
        "{text}"
    );
    has(&text, "Find the files of the unit: failed");
    assert_eq!(fixture.outputs(), "");
    // Nothing of the failed build is left behind.
    let left = fs::read_dir(fixture.base().join("tmp")).unwrap().count();
    assert_eq!(left, 0);
}

#[test]
fn a_name_the_tar_cannot_hold_fails_the_build_by_its_path() {
    let fixture = Fixture::new();
    let long = format!("{}.svg", "n".repeat(120));
    fixture.git.write(&[(&format!("brand/{long}"), "<svg/>\n")]);
    fixture.git.commit("feat: a logo with a long name");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(&format!(
            "::error::The site of 'brand' cannot be packed into artifact.tar: {long} cannot be \
             named in a tar in the ustar format: "
        )),
        "{text}"
    );
    has(&text, "Pack the site: failed");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn a_pointer_of_git_lfs_is_told_from_the_file_by_its_first_bytes() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("file");
    let cases: [(&[u8], bool); 6] = [
        (
            b"version https://git-lfs.github.com/spec/v1\noid sha256:4d7a\nsize 2000\n",
            true,
        ),
        (POINTER, true),
        (&POINTER[..POINTER.len() - 1], false),
        (b"<svg/>\n", false),
        (FONT, false),
        (b"", false),
    ];
    for (content, is) in cases {
        fs::write(&file, content).unwrap();
        assert_eq!(pointer(&file).unwrap(), is, "{content:?}");
    }
    assert!(pointer(&folder.path().join("missing")).is_err());
}

#[test]
fn a_pointer_of_git_lfs_fails_the_build_by_its_name() {
    let fixture = Fixture::new();
    // What a checkout that does not fetch the files Git LFS keeps holds in
    // place of a font kept there.
    fixture.git.write(&[(
        "brand/fonts/open-sans-bold.woff2",
        "version https://git-lfs.github.com/spec/v1\n\
         oid sha256:4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393\n\
         size 12345\n",
    )]);
    fixture.git.commit("feat: a bold font");
    let (code, text) = fixture.build();
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=brand/fonts/open-sans-bold.woff2::brand/fonts/open-sans-bold.woff2: is a pointer of Git LFS rather than the \
         file it stands for: the file is kept in Git LFS, and the checkout of the build does not \
         fetch it.",
    );
    has(&text, "Find the files of the unit: failed");
    assert_eq!(fixture.outputs(), "");
}

#[test]
fn a_unit_without_a_version_of_the_run_has_no_site_to_name() {
    let fixture = Fixture::new();
    let mut call = Call::of("brand");
    call.version = None;
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error::The plan gives 'brand' no version of this run, so there is no version to name \
         its site after.",
    );
}

#[test]
fn a_folder_that_is_no_repository_has_no_files() {
    let fixture = Fixture::new();
    let mut call = Call::of("brand");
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
    let mut call = Call::of("brand");
    call.temp = Some(fixture.base().join("missing"));
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(&format!(
            "::error::the site cannot be laid out in {}: ",
            fixture.base().join("missing").display()
        )),
        "{text}"
    );
}

#[test]
fn outputs_that_cannot_be_written_fail_the_build() {
    let fixture = Fixture::new();
    let mut call = Call::of("brand");
    call.outputs = Some(fixture.base().join("missing/outputs"));
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("::error::the outputs of the step cannot be written to "),
        "{text}"
    );
}

#[test]
fn the_call_hands_the_build_the_files_of_the_unit() {
    // Through the tool's entry, which hands the build every file Git tracks
    // below the unit, and resolves the version from the history.
    let fixture = Fixture::new();
    let root = fixture.root().display().to_string();
    let outputs = fixture.base().join("outputs");
    let temp = fixture.base().join("tmp");
    let variables = [
        ("GITHUB_OUTPUT", outputs.to_str().unwrap()),
        ("RUNNER_TEMP", temp.to_str().unwrap()),
    ];
    let (text, code) = call_with(
        &[
            "nebensound-repo",
            "-C",
            &root,
            "build",
            "static",
            "--",
            "brand",
        ],
        &variables,
        Output::Workflow,
    );
    assert_eq!(code, 0, "{text}");
    assert!(
        fixture.outputs().starts_with("artifact=site-brand@"),
        "{}",
        fixture.outputs()
    );
    assert_eq!(
        paths(&fixture.site()),
        [
            ".well-known/",
            ".well-known/brand.json",
            "draft.svg",
            "fonts/",
            "fonts/open-sans.woff2",
            "logo.svg"
        ]
    );
}
