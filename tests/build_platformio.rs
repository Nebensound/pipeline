//! `nebensound-repo build platformio`: the firmware of one unit, run from the
//! tool.
//!
//! No real `PlatformIO` runs here. It is a shell script that prints how it was
//! called and what of its environment it got, answers the configuration the
//! fixture wrote, and builds an environment the way its name asks for: it
//! leaves a firmware file of one kind or of several, none, or fails with the
//! words of the real one. Every call empties the folder of the builds first, as
//! the real one does when the source files of the project changed. That the real `PlatformIO` compiles firmware is
//! shown by the cases of the build, which `cargo xtask check --all` runs
//! through `build`. Hence Unix only: the gate runs on Linux.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use nebensound_repo::Register;
use nebensound_repo::build::platformio::{
    FLASH, artifact, described, environments, failure, file_name, steers, variables, whole,
};
use nebensound_repo::build::{self, Build, Context, Machine};
use nebensound_repo::console::Console;
use nebensound_repo::path::RelativePath;
use nebensound_repo::repository::Repository;
use nebensound_repo::run::cpp::Paths;
use nebensound_repo::setup::{Environment, find};
use support::{Git, program::executable};
use tempfile::TempDir;

/// `PlatformIO`: how it was called, then what the call asks for.
const PLATFORMIO: &str = r#"#!/bin/sh
here=$(cd "$(dirname "$0")/.." && pwd -P)
echo "platformio $*" >&2
environment=; out=; next=
for arg in "$@"; do
  [ "$next" = out ] && out=$arg
  next=
  case "$arg" in
    --environment=*) environment=${arg#--environment=} ;;
    --json-output-path) next=out ;;
  esac
done
[ -d "$PLATFORMIO_BUILD_DIR" ] && mv "$PLATFORMIO_BUILD_DIR" "$PLATFORMIO_BUILD_DIR.$$"
folder="$PLATFORMIO_BUILD_DIR/$environment"
[ "$environment" = own ] && folder="$(dirname "$PLATFORMIO_BUILD_DIR")/own"
case "$1 $2" in
  "project config")
    [ -f "$here/config" ] || { echo "Error: Invalid 'platformio.ini'" >&2; exit 1; }
    cat "$here/config"
    exit 0 ;;
  "project metadata")
    case "$environment" in
      unnamed) echo '{}' > "$out" ;;
      esp*)
        offset=0x10
        [ "$environment" = esp_old ] && offset=
        printf '{"%s":{"prog_path":"%s/firmware.elf","extra":{"application_offset":"%s","flash_images":[{"offset":"0x4","path":"%s/bootloader.bin"},{"offset":"0xa","path":"%s/packages/boot_app0.bin"}]}}}' \
          "$environment" "$folder" "$offset" "$folder" "$PLATFORMIO_CORE_DIR" > "$out" ;;
      *) printf '{"%s":{"prog_path":"%s/firmware.elf"}}' "$environment" "$folder" > "$out" ;;
    esac
    exit 0 ;;
esac
echo "flags $PLATFORMIO_BUILD_FLAGS, dated $SOURCE_DATE_EPOCH, in $(pwd -P)"
echo "with $(export -p | grep -c 'PLATFORMIO_AUTH_TOKEN\|NEBENSOUND_') variable(s) of the job"
mkdir -p "$folder"
echo "elf" > "$folder/firmware.elf"
case "$environment" in
  broken*)
    echo "src/main.cpp:2:7: error: 'x' was not declared in this scope"
    echo "*** [$folder/src/main.cpp.o] Error 1"
    exit 1 ;;
  private) echo "UnknownPackageError: Could not find the package with 'acme/Secret @ ^1' requirements"; exit 1 ;;
  odd) echo "Error: Unknown board ID 'odd'"; exit 1 ;;
  native) ;;
  gone) mv "$folder" "$folder.$$" ;;
  own) echo "own" > "$folder/firmware.bin"; mkdir -p "$PLATFORMIO_BUILD_DIR/own" ;;
  uf2) echo "u" > "$folder/firmware.uf2"; echo "b" > "$folder/firmware.bin" ;;
  hex) echo ":00" > "$folder/firmware.hex" ;;
  esp*)
    mkdir -p "$PLATFORMIO_CORE_DIR/packages"
    printf 'app of %s' "$environment" > "$folder/firmware.bin"
    [ "$environment" = esp_bare ] || printf 'boot' > "$folder/bootloader.bin"
    printf 'ota' > "$PLATFORMIO_CORE_DIR/packages/boot_app0.bin" ;;
  blocked) echo "b" > "$folder/firmware.bin"; mkdir "$PLATFORMIO_BUILD_DIR/../../firmware.tar.gz" ;;
  *) echo "firmware of $environment" > "$folder/firmware.bin" ;;
esac
exit 0
"#;

/// The declaration of the fixture.
const DECLARATION: &str = r#"[repo]
audience = "public"
pipeline = { check = [] }

[component.fw]
path     = "fw"
pipeline = { build = "platformio" }
"#;

/// When the fixture commits, as a Unix timestamp: 2026-01-01T00:00:00Z.
const COMMITTED: i64 = 1_767_225_600;

/// The configuration `PlatformIO` prints for these default environments and
/// these environments.
fn config(defaults: &[&str], defined: &[&str]) -> String {
    let mut sections = vec![serde_json::json!([
        "platformio",
        [["description", "x"], ["default_envs", defaults]]
    ])];
    sections.push(serde_json::json!(["env", [["platform", "ststm32"]]]));
    for name in defined {
        sections.push(serde_json::json!([
            format!("env:{name}"),
            [["board", name]]
        ]));
    }
    serde_json::Value::from(sections).to_string()
}

/// A repository with one commit, `PlatformIO` on the search path, and what it
/// is told.
struct Fixture {
    base: TempDir,
    git: Git,
}

/// How one build is called.
struct Call {
    unit: &'static str,
    component: Option<&'static str>,
    version: Option<&'static str>,
    root: Option<PathBuf>,
    temp: Option<PathBuf>,
    outputs: Option<PathBuf>,
}

impl Default for Call {
    fn default() -> Self {
        Self {
            unit: "fw",
            component: Some("fw"),
            version: Some("1.2.3-pr.4"),
            root: None,
            temp: None,
            outputs: None,
        }
    }
}

impl Fixture {
    /// The unit `fw` with these environments, all of them built by default.
    fn new(environments: &[&str]) -> Self {
        let base = tempfile::tempdir().unwrap();
        executable(&base.path().join("bin/platformio"), PLATFORMIO);
        let utilities = base.path().join("utilities");
        fs::create_dir_all(&utilities).unwrap();
        let computer = std::env::var_os("PATH").unwrap_or_default();
        for utility in ["cat", "dirname", "grep", "mkdir", "mv"] {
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
            ("platformio.ini", "[env:a]\n"),
            ("fw/platformio.ini", "[env:a]\n"),
            ("fw/src/main.cpp", "int main() {\n  x\n}\n"),
        ]);
        fixture.git.commit("feat: start");
        fixture.config(&config(environments, environments));
        fixture
    }

    fn base(&self) -> PathBuf {
        fs::canonicalize(self.base.path()).unwrap()
    }

    fn root(&self) -> PathBuf {
        fs::canonicalize(self.git.path()).unwrap()
    }

    /// What `platformio project config` prints.
    fn config(&self, text: &str) {
        fs::write(self.base().join("config"), text).unwrap();
    }

    /// Builds as `call` says: the exit code and what it printed.
    fn run(&self, call: &Call) -> (u8, String) {
        let root = call.root.clone().unwrap_or_else(|| self.root());
        let repository = Repository::at(&root);
        let nothing = |_: &str| -> Vec<RelativePath> { Vec::new() };
        let search_path =
            std::env::join_paths([self.base().join("bin"), self.base().join("utilities")]).unwrap();
        let outputs = call
            .outputs
            .clone()
            .unwrap_or_else(|| self.base().join("outputs"));
        let temp = call.temp.clone().unwrap_or_else(|| self.base().join("tmp"));
        let variables = BTreeMap::from([
            (
                "GITHUB_OUTPUT".to_owned(),
                outputs.to_string_lossy().into_owned(),
            ),
            ("GITHUB_REPOSITORY".to_owned(), "acme/lamp".to_owned()),
        ]);
        let read = |name: &str| variables.get(name).cloned();
        let mut env = Environment::current();
        env.search_path.clone_from(&search_path);
        // An empty folder of the tool: no pinned copy is found, so the one on
        // the search path is.
        env.folder = Some(self.base().join("cache"));
        let register = Register::builtin().unwrap();
        let machine = Machine::current();
        let context = Context {
            repository: &repository,
            covered: &nothing,
            excluded: &nothing,
            files: &[],
            tracked: &[],
            root: &root,
            search_path: &search_path,
            temp: &temp,
            variables: &read,
            register: &register,
            env: &env,
            machine: &machine,
            component: call.component,
            version: call.version,
            writers: &[],
            published: true,
        };
        let mut out = Vec::new();
        let mut console = Console::new(&mut out, true);
        let unit = RelativePath::new(call.unit).unwrap();
        let code = build::run(&context, Build::Platformio, &unit, &mut console);
        drop(console);
        (code, String::from_utf8(out).unwrap())
    }

    /// The outputs of the step, empty when the build named none.
    fn outputs(&self) -> String {
        fs::read_to_string(self.base().join("outputs")).unwrap_or_default()
    }

    /// The archive the build named.
    fn archive(&self) -> PathBuf {
        self.outputs()
            .lines()
            .find_map(|line| line.strip_prefix("path=").map(PathBuf::from))
            .unwrap()
    }

    /// A build that fails: what it printed.
    fn fails(&self, call: &Call) -> String {
        let (code, text) = self.run(call);
        assert_eq!(code, 1, "{text}");
        assert_eq!(self.outputs(), "", "{text}");
        text
    }
}

/// The files of an archive, each with its name.
fn unpacked(archive: &Path) -> Vec<(String, String)> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(
        fs::File::open(archive).unwrap(),
    ));
    tar.entries()
        .unwrap()
        .map(|entry| {
            let mut entry = entry.unwrap();
            let name = entry.path().unwrap().to_string_lossy().into_owned();
            let mut text = String::new();
            entry.read_to_string(&mut text).unwrap();
            (name, text)
        })
        .collect()
}

#[track_caller]
fn has(text: &str, line: &str) {
    assert!(
        text.lines().any(|found| found == line),
        "no line {line:?} in {text}"
    );
}

#[test]
fn the_firmware_of_every_environment_is_handed_on_in_one_archive() {
    let fixture = Fixture::new(&["v1_0", "uf2", "hex", "own"]);
    let (code, text) = fixture.run(&Call::default());
    assert_eq!(code, 0, "{text}");
    let commit = Repository::at(fixture.root()).head().unwrap();
    let archive = fixture.archive();
    assert_eq!(
        fixture.outputs(),
        format!(
            "artifact=firmware-fw@1.2.3-pr.4@{commit}\npath={}\n",
            archive.display()
        )
    );
    let pair = |name: &str, text: &str| (name.to_owned(), text.to_owned());
    assert_eq!(
        unpacked(&archive),
        [
            pair("fw-1.2.3-pr.4-v1_0.bin", "firmware of v1_0\n"),
            pair("fw-1.2.3-pr.4-uf2.uf2", "u\n"),
            pair("fw-1.2.3-pr.4-hex.hex", ":00\n"),
            pair("fw-1.2.3-pr.4-own.bin", "own\n"),
        ]
    );
    // The version is a definition, the date the commit's, the folder the
    // unit's, and nothing of the job reaches the project.
    has(
        &text,
        &format!(
            "flags -DFIRMWARE_VERSION=\\\"1.2.3-pr.4\\\", dated {COMMITTED}, in {}",
            fixture.root().join("fw").display()
        ),
    );
    has(&text, "with 0 variable(s) of the job");
    // The build leaves the archive alone, in a folder of its own.
    let folder = archive.parent().unwrap();
    assert!(folder.starts_with(fixture.base().join("tmp")));
    assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
    assert_eq!(fs::read_dir(fixture.base().join("tmp")).unwrap().count(), 1);

    // The same commit gives the same bytes.
    let first = fs::read(&archive).unwrap();
    let (code, text) = fixture.run(&Call::default());
    assert_eq!(code, 0, "{text}");
    assert_eq!(fs::read(fixture.archive()).unwrap(), first);
}

#[test]
fn the_firmware_of_the_repository_is_named_after_it() {
    let fixture = Fixture::new(&["a"]);
    let (code, text) = fixture.run(&Call {
        unit: ".",
        component: None,
        ..Call::default()
    });
    assert_eq!(code, 0, "{text}");
    assert_eq!(unpacked(&fixture.archive())[0].0, "lamp-1.2.3-pr.4-a.bin");
}

#[test]
fn every_environment_is_compiled_and_a_shared_finding_is_written_once() {
    let fixture = Fixture::new(&["broken_1", "broken_2", "private", "odd", "good"]);
    let text = fixture.fails(&Call::default());
    let errors: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("::error"))
        .collect();
    assert_eq!(
        errors,
        [
            "::error file=fw/src/main.cpp,line=2,col=7::fw/src/main.cpp:2:7: the build fails: 'x' was not declared in \
             this scope",
            "::error file=fw/platformio.ini::fw/platformio.ini: the environment private names something PlatformIO \
             cannot fetch without a credential, or that does not exist (UnknownPackageError: \
             Could not find the package with 'acme/Secret @ ^1' requirements): a build runs code \
             of the repository, so its job holds no credential, and everything the project names \
             has to be public",
            "::error file=fw/platformio.ini::fw/platformio.ini: the environment odd does not build, and what \
             PlatformIO printed names no place in the code: its lines above say why",
        ]
    );
    assert!(text.contains("--environment=good"), "{text}");
    has(&text, "Compile the firmware: failed");
}

#[test]
fn an_environment_without_firmware_fails_by_name() {
    let fixture = Fixture::new(&["native", "unnamed", "a"]);
    let text = fixture.fails(&Call::default());
    has(
        &text,
        "::error file=fw/platformio.ini::fw/platformio.ini: the environment native leaves no firmware, a file \
         ending in .uf2, .bin, .hex beside its program: leave it out of default_envs when it \
         builds for the computer rather than for a board",
    );
    has(
        &text,
        "::error file=fw/platformio.ini::fw/platformio.ini: PlatformIO does not name the program of the environment \
         unnamed",
    );
}

#[test]
fn a_board_that_takes_more_while_it_is_empty_gets_one_file_with_all_of_it() {
    let fixture = Fixture::new(&["esp32", "a"]);
    let (code, text) = fixture.run(&Call::default());
    assert_eq!(code, 0, "{text}");
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(
        fs::File::open(fixture.archive()).unwrap(),
    ));
    let files: Vec<(String, Vec<u8>)> = tar
        .entries()
        .unwrap()
        .map(|entry| {
            let mut entry = entry.unwrap();
            let name = entry.path().unwrap().to_string_lossy().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (name, bytes)
        })
        .collect();
    let pair = |name: &str, bytes: &[u8]| (name.to_owned(), bytes.to_vec());
    assert_eq!(
        files,
        [
            pair("fw-1.2.3-pr.4-esp32.bin", b"app of esp32"),
            pair(
                "fw-1.2.3-pr.4-esp32.factory.bin",
                b"\xff\xff\xff\xffboot\xff\xffota\xff\xff\xffapp of esp32",
            ),
            pair("fw-1.2.3-pr.4-a.bin", b"firmware of a\n"),
        ]
    );
    has(&text, "firmware.bin at 0x10");
    has(&text, "bootloader.bin at 0x4");
    has(&text, "boot_app0.bin at 0xa");
}

#[test]
fn a_board_without_all_of_its_images_fails_by_name() {
    let fixture = Fixture::new(&["esp_old", "esp_bare"]);
    let text = fixture.fails(&Call::default());
    has(
        &text,
        "::error file=fw/platformio.ini::fw/platformio.ini: the environment esp_old names no address in the flash \
         for firmware.bin (\"\"), so there is no file for an empty board: a newer version of its \
         platform may name one",
    );
    has(
        &text,
        "::error file=fw/platformio.ini::fw/platformio.ini: the environment esp_bare names bootloader.bin for the \
         flash of an empty board, and it cannot be read: No such file or directory (os error 2)",
    );
}

#[test]
fn the_images_lie_at_their_addresses_and_never_on_each_other() {
    let image = |name: &str, address: &str, bytes: &[u8]| {
        (name.to_owned(), address.to_owned(), bytes.to_vec())
    };
    assert_eq!(
        whole(&[image("b", "3", b"BB"), image("a", "0x0", b"AAA")]).unwrap(),
        b"AAABB"
    );
    assert_eq!(
        whole(&[image("b", "0x2", b"BB"), image("a", "0", b"AAA")]).unwrap_err(),
        "places a and b at the same place of the flash"
    );
    let last = format!("{:#x}", FLASH - 1);
    assert_eq!(whole(&[image("a", &last, b"A")]).unwrap().len(), FLASH);
    for beyond in [last.as_str(), "0xffffffffffffffff"] {
        assert_eq!(
            whole(&[image("a", beyond, b"AA")]).unwrap_err(),
            format!(
                "places a at {beyond}, and it ends beyond the 64 MiB a file for an empty board \
                 spans at most"
            )
        );
    }
}

#[test]
fn an_address_reads_as_a_text_and_as_a_number() {
    let metadata = br#"{"a": {"prog_path": "/b/firmware.elf", "extra": {
        "application_offset": 65536, "flash_images": [{"offset": "0x1000", "path": "/b/x.bin"}]
    }}}"#;
    let found = described(metadata, "a").unwrap();
    assert_eq!(found.address, "65536");
    assert_eq!(
        found.images,
        [("0x1000".to_owned(), PathBuf::from("/b/x.bin"))]
    );
    assert_eq!(described(metadata, "b"), None);
}

#[test]
fn an_environment_whose_folder_is_gone_fails_by_name() {
    let fixture = Fixture::new(&["gone"]);
    let text = fixture.fails(&Call::default());
    assert!(
        text.contains(
            "::error file=fw/platformio.ini::fw/platformio.ini: what the environment gone left cannot be kept: "
        ),
        "{text}"
    );
}

#[test]
fn a_name_github_would_not_keep_fails_the_build() {
    let fixture = Fixture::new(&["a"]);
    let text = fixture.fails(&Call {
        component: Some("lamp \u{fc}"),
        ..Call::default()
    });
    has(
        &text,
        "::error::The firmware would be named lamp \u{fc}-1.2.3-pr.4-a.bin, which GitHub would \
         not keep as the name of a release asset as it is: a name of ASCII letters, digits, '.', \
         '-' and '_' that does not start with a dot is kept.",
    );
}

#[test]
fn a_unit_that_cannot_be_built_fails_by_name() {
    let fixture = Fixture::new(&["a"]);
    fs::create_dir_all(fixture.root().join("empty")).unwrap();
    let text = fixture.fails(&Call {
        unit: "empty",
        ..Call::default()
    });
    has(
        &text,
        "::error::'empty' builds platformio but holds no platformio.ini.",
    );
    let text = fixture.fails(&Call {
        version: None,
        ..Call::default()
    });
    has(
        &text,
        "::error::The plan gives 'fw' no version of this run, so there is no version for its \
         firmware to carry.",
    );
    // A folder that is no repository has no commit.
    let elsewhere = fixture.base().join("elsewhere");
    fs::create_dir_all(elsewhere.join("fw")).unwrap();
    fs::write(elsewhere.join("fw/platformio.ini"), "").unwrap();
    let text = fixture.fails(&Call {
        root: Some(elsewhere),
        ..Call::default()
    });
    assert!(
        text.contains("::error::The commit of the build is not known: "),
        "{text}"
    );
    let text = fixture.fails(&Call {
        temp: Some(fixture.base().join("nowhere")),
        ..Call::default()
    });
    assert!(
        text.contains("nowhere for the firmware: No such file or directory"),
        "{text}"
    );
}

#[test]
fn a_project_that_does_not_read_fails_at_its_file() {
    let fixture = Fixture::new(&[]);
    let text = fixture.fails(&Call::default());
    has(
        &text,
        "::error file=fw/platformio.ini::fw/platformio.ini: defines no environment, a section [env:<name>], so \
         there is no firmware to build",
    );
    fs::remove_file(fixture.base().join("config")).unwrap();
    let text = fixture.fails(&Call::default());
    has(&text, "Error: Invalid 'platformio.ini'");
    has(
        &text,
        "::error file=fw/platformio.ini::fw/platformio.ini: PlatformIO cannot read it: its lines say why",
    );
}

#[test]
fn without_platformio_the_build_names_the_call_that_installs_it() {
    let fixture = Fixture::new(&["a"]);
    fs::remove_file(fixture.base().join("bin/platformio")).unwrap();
    let text = fixture.fails(&Call::default());
    has(
        &text,
        "::error::platformio 6.2.0 is neither pinned in the tool's folder nor on the computer; \
         `nebensound-repo setup platformio` installs it",
    );
}

#[test]
fn what_cannot_be_written_fails_the_build() {
    let fixture = Fixture::new(&["blocked"]);
    let text = fixture.fails(&Call::default());
    assert!(
        text.contains("firmware.tar.gz' cannot be written: Is a directory"),
        "{text}"
    );
    let fixture = Fixture::new(&["a"]);
    let text = fixture.fails(&Call {
        outputs: Some(fixture.base().join("no/such/outputs")),
        ..Call::default()
    });
    assert!(
        text.contains("::error::the outputs of the step cannot be written to "),
        "{text}"
    );
}

#[test]
fn the_default_environments_are_built_and_all_of_them_without_defaults() {
    let read =
        |defaults: &[&str], defined: &[&str]| environments(config(defaults, defined).as_bytes());
    assert_eq!(read(&["b", "b"], &["a", "b"]).unwrap(), ["b"]);
    assert_eq!(read(&[], &["a", "b"]).unwrap(), ["a", "b"]);
    assert_eq!(environments(br#"[["env:x", []]]"#).unwrap(), ["x"]);
    assert_eq!(
        read(&["c"], &["a"]).unwrap_err(),
        "names c in default_envs, and defines no environment of that name"
    );
    assert!(
        environments(b"no JSON")
            .unwrap_err()
            .starts_with("what PlatformIO reads in it cannot be told: ")
    );
}

#[test]
fn nothing_of_the_job_steers_platformio() {
    for name in [
        "PLATFORMIO_AUTH_TOKEN",
        "PLATFORMIO_DEFAULT_ENVS",
        "PYTHONPATH",
        "NEBENSOUND_TITLE",
    ] {
        assert!(steers(OsStr::new(name)), "{name}");
    }
    assert!(!steers(OsStr::new("HOME")));
    let set: BTreeMap<&str, OsString> = variables(Path::new("/tmp/x"), "1.0.0", 7)
        .into_iter()
        .collect();
    for name in [
        "PLATFORMIO_CORE_DIR",
        "PLATFORMIO_WORKSPACE_DIR",
        "PLATFORMIO_BUILD_DIR",
        "PLATFORMIO_LIBDEPS_DIR",
    ] {
        assert!(Path::new(&set[name]).starts_with("/tmp/x"), "{name}");
    }
    assert_eq!(set["PLATFORMIO_SETTING_ENABLE_TELEMETRY"], "No");
    assert_eq!(set["GIT_TERMINAL_PROMPT"], "0");
}

#[test]
fn what_git_refuses_without_a_credential_is_said_as_such() {
    let paths = Paths {
        root: PathBuf::from("/r"),
        dir: PathBuf::from("/r"),
        unit: ".".to_owned(),
        temp: PathBuf::from("/t"),
    };
    let printed = "Cloning\nfatal: could not read Username for 'https://github.com'\n";
    let found = failure(&paths, "a", printed);
    assert_eq!(found.len(), 1);
    assert!(found[0].place.is_none());
    assert!(
        found[0]
            .message
            .contains("(fatal: could not read Username for 'https://github.com')"),
        "{}",
        found[0].message
    );
}

#[test]
fn the_names_are_those_the_release_looks_for() {
    assert_eq!(artifact("fw/a", "1.0.0", "c"), "firmware-fw%2Fa@1.0.0@c");
    assert_eq!(
        artifact("fw/a", "1.0.0", "c"),
        nebensound_repo::release::assets::artifact(
            "firmware",
            &RelativePath::new("fw/a").unwrap(),
            "1.0.0",
            "c",
            None
        )
    );
    assert_eq!(file_name("lamp", "1.0.0", "v1", "bin"), "lamp-1.0.0-v1.bin");
    assert_eq!(Build::of("platformio"), Some(Build::Platformio));
    assert_eq!(Build::Platformio.name(), "platformio");
    assert!(Build::Platformio.takes_version());
}
