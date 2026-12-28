//! `nebensound-repo build esphome`: the device configurations of one unit, run
//! from the tool.
//!
//! No real Docker runs here, and so no real `ESPHome`. Docker is a shell
//! script that reads its arguments as the real one does, and compiles a
//! configuration the way its name asks for: it leaves the files of one
//! platform or of another, none, or fails with the words of the real one. That the real `ESPHome`
//! compiles firmware is shown by the cases of the build, which `cargo xtask
//! check --all` runs through `build`. Hence Unix only: the gate runs on Linux.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Read as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use nebensound_repo::Register;
use nebensound_repo::build::esphome::{
    Read, arguments, artifact, configures, derives, failure, names, variables,
};
use nebensound_repo::build::{self, Build, Context, Machine};
use nebensound_repo::console::Console;
use nebensound_repo::path::RelativePath;
use nebensound_repo::repository::Repository;
use nebensound_repo::setup::{Environment, find};
use support::{Git, program::executable};
use tempfile::TempDir;

/// Docker: the image pulled, or a container of it started, in which `ESPHome`
/// says how it was called, then does what the configuration's name asks for.
const DOCKER: &str = r#"#!/bin/sh
here=$(cd "$(dirname "$0")/.." && pwd -P)
if [ "$1" = pull ]; then
  [ -f "$here/offline" ] && { echo "Error response from daemon: no route"; exit 1; }
  exit 0
fi
[ "$1" = run ] || exit 9
shift
while :; do
  case "$1" in
    --env) export "$2"; shift 2 ;;
    --workdir) cd "$2" || exit 9; shift 2 ;;
    --entrypoint | --mount | --user) shift 2 ;;
    --rm | --init) shift ;;
    *) break ;;
  esac
done
shift
for last in "$@"; do :; done
name=$(basename "$last")
stem=${name%.yaml}
echo "esphome $*, dated $SOURCE_DATE_EPOCH"
[ -f "$last" ] || { echo "$last: error: not there"; exit 2; }
[ -f fw/secrets.yaml ] && echo "secrets: $(cat fw/secrets.yaml)"
folder="$ESPHOME_DATA_DIR/build/$stem"
[ "$stem" = elsewhere ] && folder="$ESPHOME_DATA_DIR/../../kept"
program="$folder/.pioenvs/$stem/firmware.bin"
platform=ESP32
case "$stem" in
  wrong) echo "fw/wrong.yaml:2:3: error: 'name' is a required option for [esphome]."; exit 2 ;;
  shares*) echo "fw/common.yaml:1:1: error: no such component"; exit 2 ;;
  odd) echo "ERROR something"; exit 1 ;;
  unnamed) exit 0 ;;
  host) platform=HOST ;;
esac
mkdir -p "$(dirname "$program")" "$ESPHOME_DATA_DIR/storage"
cd "$(dirname "$program")" || exit 1
case "$stem" in
  host) : ;;
  plain) echo plain > firmware.bin ;;
  tag) mkdir zephyr; echo u > zephyr/zephyr.uf2; echo h > zephyr/zephyr.hex; echo a > zephyr/app_update.bin; echo z > firmware.zip ;;
  dongle) mkdir zephyr; echo m > zephyr/merged.hex; echo h > zephyr/zephyr.hex ;;
  pico) echo u > firmware.uf2; echo b > firmware.bin ;;
  blocked) echo b > firmware.bin; mkdir "$ESPHOME_DATA_DIR/../../firmware.tar.gz" ;;
  *) echo "factory $stem" > firmware.factory.bin; echo "ota $stem" > firmware.ota.bin; echo b > firmware.bin ;;
esac
printf '{"esp_platform":"%s","build_path":"%s","firmware_bin_path":"%s"}' "$platform" "$folder" "$program" \
  > "$ESPHOME_DATA_DIR/storage/$name.json"
echo "$(ls "$ESPHOME_DATA_DIR/build" 2>/dev/null | wc -l | tr -d ' ') folder(s) of a compilation"
"#;

/// The declaration of the fixture.
const DECLARATION: &str = r#"[repo]
audience = "public"
pipeline = { check = [] }

[component.fw]
path     = "fw"
pipeline = { build = "esphome" }
"#;

/// A configuration, as far as the tool reads it.
const DEVICE: &str = "esphome:\n  name: lamp\nmqtt:\n  broker: !secret broker\n";

/// When the fixture commits, as a Unix timestamp: 2026-01-01T00:00:00Z.
const COMMITTED: i64 = 1_767_225_600;

/// A repository with one commit, and Docker on the search path.
struct Fixture {
    base: TempDir,
    git: Git,
    files: Vec<String>,
}

/// How one build is called.
struct Call {
    unit: &'static str,
    component: Option<&'static str>,
    version: Option<&'static str>,
    published: bool,
    /// Whether the register pins no image.
    unpinned: bool,
    /// What an `[[exclude]]` takes out of the check `yaml`.
    excluded: &'static [&'static str],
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
            published: true,
            unpinned: false,
            excluded: &[],
            root: None,
            temp: None,
            outputs: None,
        }
    }
}

impl Fixture {
    /// The unit `fw` with a configuration of each name, and these files.
    fn new(devices: &[&str], files: &[(&str, &str)]) -> Self {
        let base = tempfile::tempdir().unwrap();
        executable(&base.path().join("bin/docker"), DOCKER);
        let utilities = base.path().join("utilities");
        fs::create_dir_all(&utilities).unwrap();
        let computer = std::env::var_os("PATH").unwrap_or_default();
        for utility in ["basename", "cat", "dirname", "ls", "mkdir", "tr", "wc"] {
            let found = find::search(utility, &computer, false).unwrap();
            std::os::unix::fs::symlink(found, utilities.join(utility)).unwrap();
        }
        fs::create_dir_all(base.path().join("tmp")).unwrap();
        let git = Git::new();
        let named: Vec<String> = devices
            .iter()
            .map(|name| format!("fw/{name}.yaml"))
            .collect();
        let mut written = vec![(".nebensound/repo.toml", DECLARATION)];
        written.extend(named.iter().map(|name| (name.as_str(), DEVICE)));
        written.extend(files);
        git.write(&written);
        git.commit("feat: start");
        let files = written.iter().map(|(name, _)| (*name).to_owned()).collect();
        Self { base, git, files }
    }

    fn base(&self) -> PathBuf {
        fs::canonicalize(self.base.path()).unwrap()
    }

    fn root(&self) -> PathBuf {
        fs::canonicalize(self.git.path()).unwrap()
    }

    /// Builds as `call` says: the exit code and what it printed.
    fn run(&self, call: &Call) -> (u8, String) {
        let root = call.root.clone().unwrap_or_else(|| self.root());
        let repository = Repository::at(&root);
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
        env.folder = Some(self.base().join("cache"));
        let mut register = Register::builtin().unwrap();
        if call.unpinned {
            register.image.clear();
        }
        let machine = Machine::current();
        let unit = RelativePath::new(call.unit).unwrap();
        let tracked: Vec<RelativePath> = self
            .files
            .iter()
            .map(|file| RelativePath::new(file).unwrap())
            .collect();
        let below: Vec<RelativePath> = tracked
            .iter()
            .filter(|file| unit.contains(file))
            .cloned()
            .collect();
        let yaml = |check: &str, out: bool| -> Vec<RelativePath> {
            assert_eq!(check, "yaml");
            below
                .iter()
                .filter(|file| {
                    let file = file.to_string();
                    Path::new(&file).extension() == Some(OsStr::new("yaml"))
                        && call.excluded.contains(&file.as_str()) == out
                })
                .cloned()
                .collect()
        };
        let covered = |check: &str| yaml(check, false);
        let excluded = |check: &str| yaml(check, true);
        let context = Context {
            repository: &repository,
            covered: &covered,
            excluded: &excluded,
            files: &below,
            tracked: &tracked,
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
            published: call.published,
        };
        let mut out = Vec::new();
        let mut console = Console::new(&mut out, true);
        let code = build::run(&context, Build::Esphome, &unit, &mut console);
        drop(console);
        (code, String::from_utf8(out).unwrap())
    }

    /// The outputs of the step, empty when the build named none.
    fn outputs(&self) -> String {
        fs::read_to_string(self.base().join("outputs")).unwrap_or_default()
    }

    /// The file the build named.
    fn product(&self) -> PathBuf {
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

const PLACEHOLDER: (&str, &str) = ("fw/secrets.example.yaml", "broker: nobody.example\n");

#[test]
fn a_published_unit_hands_its_firmware_on_and_sees_no_placeholder() {
    let fixture = Fixture::new(
        &["lamp", "pico", "plain"],
        &[
            PLACEHOLDER,
            ("fw/common.yaml", "logger:\n"),
            ("fw/not.yaml", "- esphome\n"),
        ],
    );
    let (code, text) = fixture.run(&Call::default());
    assert_eq!(code, 0, "{text}");
    let commit = Repository::at(fixture.root()).head().unwrap();
    let archive = fixture.product();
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
            pair("fw-1.2.3-pr.4-lamp.factory.bin", "factory lamp\n"),
            pair("fw-1.2.3-pr.4-lamp.ota.bin", "ota lamp\n"),
            pair("fw-1.2.3-pr.4-pico.uf2", "u\n"),
            pair("fw-1.2.3-pr.4-plain.bin", "plain\n"),
        ]
    );
    has(
        &text,
        &format!(
            "esphome --error-format line -s firmware_version 1.2.3-pr.4 compile fw/lamp.yaml, \
             dated {COMMITTED}"
        ),
    );
    let image = Register::builtin()
        .unwrap()
        .image
        .into_iter()
        .find(|(name, _)| name.as_str() == "esphome")
        .map(|(_, image)| image.reference())
        .unwrap();
    has(&text, &format!("> docker pull --quiet {image}"));
    assert_eq!(text.matches("> docker run --rm ").count(), 3, "{text}");
    assert!(!text.contains("secrets: "), "{text}");
    // The folder of one compilation is gone before the next.
    assert_eq!(
        text.matches("1 folder(s) of a compilation").count(),
        3,
        "{text}"
    );
    // The build leaves the archive alone, in a folder of its own, and the
    // checkout as it was.
    let folder = archive.parent().unwrap();
    assert!(folder.starts_with(fixture.base().join("tmp")));
    assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
    assert_eq!(fs::read_dir(fixture.base().join("tmp")).unwrap().count(), 1);
    assert_eq!(fs::read_dir(fixture.root().join("fw")).unwrap().count(), 6);
}

#[test]
fn the_firmware_of_an_nrf52_lies_in_a_folder_of_its_own() {
    let fixture = Fixture::new(&["dongle", "tag"], &[]);
    let (code, text) = fixture.run(&Call::default());
    assert_eq!(code, 0, "{text}");
    let pair = |name: &str, text: &str| (name.to_owned(), text.to_owned());
    assert_eq!(
        unpacked(&fixture.product()),
        [
            pair("fw-1.2.3-pr.4-dongle.hex", "m\n"),
            pair("fw-1.2.3-pr.4-tag.ota.bin", "a\n"),
            pair("fw-1.2.3-pr.4-tag.dfu.zip", "z\n"),
            pair("fw-1.2.3-pr.4-tag.uf2", "u\n"),
        ]
    );
}

#[test]
fn a_device_whose_esphome_stands_in_a_package_is_not_left_out_in_silence() {
    let fixture = Fixture::new(
        &["lamp"],
        &[
            ("fw/base.yaml", DEVICE),
            ("fw/hall.yaml", "packages:\n  base: !include base.yaml\n"),
            ("fw/stairs.yaml", "<<: !include base.yaml\n"),
            ("fw/light.yaml", "packages:\n  more: !include more.yaml\n"),
            ("fw/more.yaml", "logger:\n"),
            ("fw/uses.yaml", "light: !include light.yaml\n"),
            // Another file of the same name is named, and this one is not.
            ("fw/porch.yaml", "packages:\n  base: !include base.yaml\n"),
            ("fw/common/porch.yaml", "logger:\n"),
            ("fw/also.yaml", "a: !include common/porch.yaml\n"),
        ],
    );
    let text = fixture.fails(&Call::default());
    for file in ["fw/hall.yaml", "fw/stairs.yaml", "fw/porch.yaml"] {
        assert!(
            text.contains(&format!(
                "::error file={file}::{file}: takes its content from other files and holds no key esphome"
            )),
            "{text}"
        );
    }
    assert_eq!(text.matches("::error").count(), 3, "{text}");
    // A package that another file names is none.
    for file in ["fw/light.yaml", "fw/more.yaml", "fw/uses.yaml"] {
        has(
            &text,
            &format!("{file} holds no key esphome at its top, so it is not compiled on its own."),
        );
    }
    for (text, named) in [
        ("a: !include ../lamp.yaml", true),
        ("a: !include {file: \"../lamp.yaml\", vars: {b: 1}}", true),
        ("a: {b: !include ../lamp.yaml}", true),
        ("a: !include ${folder}/lamp.yaml", true),
        ("a: !include ${folder}/clamp.yaml", false),
        ("a: !include lamp.yaml", false),
        ("a: !include ../../lamp.yaml", false),
        ("# a: !include ../lamp.yaml", false),
    ] {
        assert_eq!(
            names("fw/common/x.yaml", text, "fw/lamp.yaml"),
            named,
            "{text}"
        );
    }
    assert!(names("x.yaml", "a: !include lamp.yaml", "lamp.yaml"));
    assert!(derives("<<: {a: 1}\n"));
    assert!(!derives("a:\n  packages: 1\n"));
    assert!(!derives("packages: ["));
}

#[test]
fn a_unit_that_is_not_published_compiles_with_placeholders_and_hands_no_firmware_on() {
    let fixture = Fixture::new(
        &["lamp", "host", "elsewhere"],
        &[PLACEHOLDER, ("fw/common.yaml", "logger:\n")],
    );
    let call = Call {
        published: false,
        excluded: &["fw/lamp.yaml", "fw/common.yaml"],
        ..Call::default()
    };
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 0, "{text}");
    has(&text, "secrets: broker: nobody.example");
    has(
        &text,
        "fw/lamp.yaml is taken out of the check yaml by an [[exclude]] entry, so it is not \
         compiled.",
    );
    let commit = Repository::at(fixture.root()).head().unwrap();
    let product = fixture.product();
    assert!(
        fixture
            .outputs()
            .starts_with(&format!("artifact=compiled-fw@1.2.3-pr.4@{commit}\n"))
    );
    let report: serde_json::Value = serde_json::from_slice(&fs::read(&product).unwrap()).unwrap();
    assert_eq!(
        report,
        serde_json::json!({
            "unit": "fw", "version": "1.2.3-pr.4", "commit": commit,
            "configurations": {"fw/elsewhere.yaml": "ESP32", "fw/host.yaml": "HOST"},
        })
    );
    // A folder outside the build's own is not the build's to delete.
    let folder = product.parent().unwrap();
    assert!(folder.join("kept").is_dir());
}

#[test]
fn the_firmware_of_the_repository_is_named_after_it() {
    let fixture = Fixture::new(&["plain"], &[]);
    let call = Call {
        unit: ".",
        component: None,
        ..Call::default()
    };
    let (code, text) = fixture.run(&call);
    assert_eq!(code, 0, "{text}");
    assert_eq!(
        unpacked(&fixture.product()),
        [("lamp-1.2.3-pr.4-plain.bin".to_owned(), "plain\n".to_owned())]
    );
}

#[test]
fn every_configuration_that_does_not_compile_is_a_finding() {
    let fixture = Fixture::new(&["lamp", "odd", "unnamed", "host", "wrong"], &[]);
    let text = fixture.fails(&Call::default());
    for line in [
        "::error file=fw/wrong.yaml,line=2,col=3::fw/wrong.yaml:2:3: 'name' is a required option for [esphome].",
        "::error file=fw/odd.yaml::fw/odd.yaml: does not compile, and what ESPHome printed names no place: its \
         lines above say why",
        "::error file=fw/unnamed.yaml::fw/unnamed.yaml: compiled, and ESPHome does not name its program",
        "::error file=fw/host.yaml::fw/host.yaml: leaves no firmware for a board: it compiles for the platform \
         host. Move it out of the unit that is published",
    ] {
        has(&text, line);
    }
    // The one that compiles compiled all the same.
    assert!(text.contains("  fw-1.2.3-pr.4-lamp.ota.bin"), "{text}");
}

#[test]
fn a_finding_several_configurations_share_is_written_once() {
    let fixture = Fixture::new(&["shares-a", "shares-b"], &[("fw/common.yaml", "loger:\n")]);
    let text = fixture.fails(&Call::default());
    assert_eq!(text.matches("no such component").count(), 3, "{text}");
    assert_eq!(text.matches("::error").count(), 1, "{text}");
}

#[test]
fn names_that_collide_or_that_github_would_change_are_findings() {
    let fixture = Fixture::new(&["plain", "böse"], &[("fw/b/plain.yaml", DEVICE)]);
    let text = fixture.fails(&Call::default());
    has(
        &text,
        "::error file=fw/b/plain.yaml::fw/b/plain.yaml: its firmware would be named fw-1.2.3-pr.4-plain.bin, as \
         that of another configuration of the unit is: give one of the two files another name",
    );
    assert!(
        text.contains("::error file=fw/böse.yaml::fw/böse.yaml: its firmware would be named fw-1.2.3-pr.4-böse"),
        "{text}"
    );
}

#[test]
fn a_unit_the_build_cannot_start_on_fails() {
    let none = Fixture::new(&[], &[("fw/common.yaml", "logger:\n")]);
    has(
        &none.fails(&Call::default()),
        "::error::'fw' builds esphome but holds no configuration of a device, a YAML file with \
         the key esphome at its top that the check yaml checks.",
    );
    let bytes = Fixture::new(&["lamp"], &[]);
    fs::write(bytes.root().join("fw/lamp.yaml"), b"esphome: \xff").unwrap();
    let text = bytes.fails(&Call::default());
    assert!(
        text.contains("::error file=fw/lamp.yaml::fw/lamp.yaml: not valid YAML: it is not UTF-8"),
        "{text}"
    );
    let tracked = Fixture::new(
        &["lamp"],
        &[
            ("fw/secrets.yaml", "broker: real\n"),
            ("other/secrets.yaml", "broker: real\n"),
            ("fw/broken.yaml", "a: [\n"),
        ],
    );
    let text = tracked.fails(&Call::default());
    // One outside the unit is as public as one inside.
    assert!(
        text.contains("::error file=other/secrets.yaml::other/secrets.yaml: is the file ESPHome reads real secrets"),
        "{text}"
    );
    assert!(
        text.contains("::error file=fw/secrets.yaml::fw/secrets.yaml: is the file ESPHome reads real secrets from"),
        "{text}"
    );
    assert!(
        text.contains("::error file=fw/broken.yaml::fw/broken.yaml: is not valid YAML: "),
        "{text}"
    );
    let fixture = Fixture::new(&["lamp"], &[]);
    has(
        &fixture.fails(&Call {
            version: None,
            ..Call::default()
        }),
        "::error::The plan gives 'fw' no version of this run, so there is no version for its \
         firmware to carry.",
    );
    has(
        &fixture.fails(&Call {
            unpinned: true,
            ..Call::default()
        }),
        "::error::The register pins no image esphome, so no container can be started from it.",
    );
    fs::write(fixture.base().join("offline"), "").unwrap();
    let text = fixture.fails(&Call::default());
    has(&text, "Error response from daemon: no route");
    assert!(
        text.contains("cannot be pulled: the build esphome needs Docker, running,"),
        "{text}"
    );
    assert!(!text.contains("docker run"), "{text}");
}

#[test]
fn a_file_that_is_a_link_is_left_out_and_one_that_is_gone_fails() {
    let fixture = Fixture::new(&["plain"], &[("fw/link.yaml", DEVICE)]);
    let link = fixture.root().join("fw/link.yaml");
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink("nowhere", &link).unwrap();
    let (code, text) = fixture.run(&Call::default());
    assert_eq!(code, 0, "{text}");
    // Neither read as a configuration nor copied.
    assert_eq!(
        text.matches("fw/link.yaml is left out: ").count(),
        2,
        "{text}"
    );
    has(&text, "2 file(s) copied.");

    // The folder stands where the copy of the placeholders goes.
    let gone = Fixture::new(
        &["plain"],
        &[
            ("a", "x"),
            ("b/secrets.example.yaml", "x: y\n"),
            ("b/secrets.yaml/c", "y"),
        ],
    );
    fs::remove_file(gone.root().join("a")).unwrap();
    let text = gone.fails(&Call {
        published: false,
        ..Call::default()
    });
    assert!(
        text.contains("::error file=a::a: cannot be read: "),
        "{text}"
    );
    assert!(
        text.contains("::error file=b/secrets.yaml/c::b/secrets.yaml/c: cannot be copied: "),
        "{text}"
    );
}

#[test]
fn what_cannot_be_written_or_told_fails() {
    let fixture = Fixture::new(&["plain"], &[]);
    let text = fixture.fails(&Call {
        temp: Some(fixture.base().join("nowhere")),
        ..Call::default()
    });
    assert!(
        text.contains("::error::no folder can be made in "),
        "{text}"
    );
    let text = fixture.fails(&Call {
        outputs: Some(fixture.base().join("nowhere/outputs")),
        ..Call::default()
    });
    assert!(text.contains("::error::"), "{text}");
    let bare = tempfile::tempdir().unwrap();
    fs::create_dir(bare.path().join("fw")).unwrap();
    fs::write(bare.path().join("fw/plain.yaml"), DEVICE).unwrap();
    let text = fixture.fails(&Call {
        root: Some(bare.path().to_path_buf()),
        ..Call::default()
    });
    assert!(
        text.contains("::error::The commit of the build is not known: "),
        "{text}"
    );
    let blocked = Fixture::new(&["blocked"], &[]);
    let text = blocked.fails(&Call::default());
    assert!(
        text.contains("firmware.tar.gz' cannot be written: "),
        "{text}"
    );
}

#[test]
fn a_configuration_holds_the_key_esphome_at_its_top() {
    assert_eq!(configures(DEVICE), Ok(true));
    assert_eq!(configures("a:\n  esphome: 1\n"), Ok(false));
    assert_eq!(configures(""), Ok(false));
    assert!(configures("a: [").unwrap_err().starts_with("is not valid"));
}

#[test]
fn the_errors_of_esphome_and_of_the_compiler_stand_at_their_place() {
    let tracked = [
        "fw/lamp.yaml",
        "components/valve/valve.cpp",
        "components/one/a.h",
        "old/one/a.h",
    ]
    .map(str::to_owned);
    let read = |published: bool, line: &str| {
        // A line that stands twice is one finding.
        let printed = [line.to_owned(), line.to_owned()];
        let found = failure("fw/lamp.yaml", &tracked, published, &printed);
        assert_eq!(found.len(), 1, "{found:?}");
        found.into_iter().next().unwrap()
    };
    let at = |file: &str, place: Option<(&str, Option<&str>)>, message: &str| Read {
        file: Some(file.to_owned()),
        place: place.map(|(line, column)| (line.to_owned(), column.map(str::to_owned))),
        message: message.to_owned(),
    };
    assert_eq!(
        read(true, "fw/lamp.yaml:5:13: error: 'x' was not declared"),
        at(
            "fw/lamp.yaml",
            Some(("5", Some("13"))),
            "'x' was not declared"
        )
    );
    assert_eq!(
        read(
            true,
            "/w/data/build/lamp/src/esphome/components/valve/valve.cpp:7:1: fatal error: no"
        ),
        at("components/valve/valve.cpp", Some(("7", Some("1"))), "no")
    );
    // Two files it can be, and one of ESPHome's own: the finding stands at the
    // configuration and names the file.
    for named in [
        "/w/src/esphome/components/one/a.h",
        "/w/src/esphome/components/wifi/wifi.cpp",
        "/w/src/esphome/core/log.h",
    ] {
        assert_eq!(
            read(true, &format!("{named}:7: error: no")),
            at("fw/lamp.yaml", None, &format!("{named}: no"))
        );
    }
    let secret = "fw/lamp.yaml: error: Error reading file secrets.yaml: no such file";
    let found = read(true, secret);
    assert_eq!(found.place, None);
    assert!(found.message.contains("gets no secret"), "{found:?}");
    assert!(
        read(
            false,
            "fw/lamp.yaml:4:11: error: Secret 'broker' not defined"
        )
        .message
        .contains("secrets.example.yaml"),
    );
}

#[test]
fn the_container_sees_the_folder_of_the_build_and_nothing_of_the_job() {
    assert_eq!(Build::of("esphome").map(Build::name), Some("esphome"));
    let work = tempfile::tempdir().unwrap();
    let owner = fs::metadata(work.path()).unwrap();
    let owner = format!("{}:{}", owner.uid(), owner.gid());
    let shown = work.path().to_str().unwrap();
    let args = arguments("esphome/esphome:1@sha256:0", work.path(), 5);
    let args: Vec<&str> = args.iter().map(|arg| arg.to_str().unwrap()).collect();
    let mount = format!("type=bind,source={shown},target={shown}");
    let sources = format!("{shown}/sources");
    assert_eq!(
        args[..11],
        [
            "run",
            "--rm",
            "--init",
            "--entrypoint",
            "esphome",
            "--mount",
            &mount,
            "--workdir",
            &sources,
            "--user",
            &owner,
        ]
    );
    // The variables are the build's own, each with its value: a name alone
    // would take the value of the job.
    let set = variables(work.path(), 5);
    let given: Vec<String> = set
        .iter()
        .map(|(name, value)| format!("{name}={}", value.to_str().unwrap()))
        .collect();
    let expected: Vec<&str> = given
        .iter()
        .flat_map(|given| ["--env", given.as_str()])
        .chain(["esphome/esphome:1@sha256:0"])
        .collect();
    assert_eq!(args[11..], expected);
    let value = |name: &str| {
        set.iter()
            .find(|(known, _)| *known == name)
            .map(|(_, value)| value.clone())
    };
    assert_eq!(value("HOME"), Some(OsString::from(shown)));
    assert_eq!(
        value("ESPHOME_DATA_DIR"),
        Some(OsString::from(format!("{shown}/data")))
    );
    assert_eq!(value("SOURCE_DATE_EPOCH"), Some(OsString::from("5")));
    assert_eq!(value("GIT_TERMINAL_PROMPT"), Some(OsString::from("0")));
    // Who owns a folder that is not there is not known.
    let gone = arguments("x", &work.path().join("gone"), 5);
    assert!(!gone.contains(&OsString::from("--user")));
}

#[test]
fn the_artifact_is_named_after_what_it_holds() {
    assert_eq!(
        artifact("a/b", "1.0.0", "c", true),
        "firmware-a%2Fb@1.0.0@c"
    );
    assert_eq!(artifact(".", "1.0.0", "c", false), "compiled-.@1.0.0@c");
}
