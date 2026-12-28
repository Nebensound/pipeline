//! `nebensound-repo build node-red`: the flow files of one unit with their
//! manifest, run from the tool. The build starts no program but Git.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use nebensound_repo::Register;
use nebensound_repo::build::node_red::artifact;
use nebensound_repo::build::{self, Build, Context, Machine};
use nebensound_repo::console::Console;
use nebensound_repo::files;
use nebensound_repo::path::RelativePath;
use nebensound_repo::repository::Repository;
use nebensound_repo::setup::Environment;
use serde_json::{Value, json};
use support::Git;
use tempfile::TempDir;

/// The declaration of the fixture: the repository checks its flow files, and
/// `pump` below it builds them.
const DECLARATION: &str = r#"[repo]
audience = "public"
pipeline = { check = ["node-red"] }

[component.pump]
path     = "pump"
pipeline = { build = "node-red" }
"#;

const FLOW: &str = r#"[
    {
        "id": "a",
        "type": "global-config",
        "modules": {
            "x": "1.0.0"
        }
    }
]
"#;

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
            unit: "pump",
            component: Some("pump"),
            version: Some("1.2.3"),
            root: None,
            temp: None,
            outputs: None,
        }
    }
}

struct Fixture {
    base: TempDir,
    git: Git,
}

impl Fixture {
    /// The declaration, a flow file outside the unit, and these files.
    fn new(declaration: &str, files: &[(&str, &str)]) -> Self {
        let base = tempfile::tempdir().unwrap();
        fs::create_dir_all(base.path().join("tmp")).unwrap();
        let git = Git::new();
        git.write(&[
            (".nebensound/repo.toml", declaration),
            ("other/flows.json", "[]\n"),
        ]);
        git.write(files);
        git.commit("feat: start");
        Self { base, git }
    }

    fn root(&self) -> PathBuf {
        fs::canonicalize(self.git.path()).unwrap()
    }

    /// Builds as `call` says: the exit code and what it printed.
    fn run(&self, call: &Call) -> (u8, String) {
        let root = call.root.clone().unwrap_or_else(|| self.root());
        let repository = Repository::at(&root);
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
        let outputs = call
            .outputs
            .clone()
            .unwrap_or_else(|| self.base.path().join("outputs"));
        let temp = call
            .temp
            .clone()
            .unwrap_or_else(|| self.base.path().join("tmp"));
        let variables = BTreeMap::from([
            (
                "GITHUB_OUTPUT".to_owned(),
                outputs.to_string_lossy().into_owned(),
            ),
            ("GITHUB_REPOSITORY".to_owned(), "acme/plant".to_owned()),
        ]);
        let read = |name: &str| variables.get(name).cloned();
        let env = Environment::current();
        let register = Register::builtin().unwrap();
        let machine = Machine::current();
        let context = Context {
            repository: &repository,
            covered: &covered,
            excluded: &excluded,
            files: &[],
            tracked: &[],
            root: &root,
            search_path: &env.search_path,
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
        let code = build::run(&context, Build::NodeRed, &unit, &mut console);
        drop(console);
        (code, String::from_utf8(out).unwrap())
    }

    fn outputs(&self) -> String {
        fs::read_to_string(self.base.path().join("outputs")).unwrap_or_default()
    }

    /// The archive the build named last.
    fn archive(&self) -> PathBuf {
        self.outputs()
            .lines()
            .filter_map(|line| line.strip_prefix("path="))
            .next_back()
            .map(PathBuf::from)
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
fn the_flow_files_and_the_manifest_are_handed_on_in_one_archive() {
    let fixture = Fixture::new(
        DECLARATION,
        &[
            ("pump/flows.json", FLOW),
            ("pump/night/flows.json", "[]\n"),
            ("pump/flows_cred.json", "{}\n"),
            ("pump/old/flows_attic.json", "[]\n"),
            ("pump/old/flows_attic_cred.json", "{}\n"),
        ],
    );
    let (code, text) = fixture.run(&Call::default());
    assert_eq!(code, 0, "{text}");
    let commit = Repository::at(fixture.root()).head().unwrap();
    let archive = fixture.archive();
    assert_eq!(
        fixture.outputs(),
        format!(
            "artifact=flows-pump@1.2.3@{commit}\npath={}\n",
            archive.display()
        )
    );
    assert_eq!(archive.file_name().unwrap(), "pump-1.2.3.tar.gz");
    let files = unpacked(&archive);
    // Never the credentials file, whatever the check says of it.
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "manifest.json",
            "flows.json",
            "night/flows.json",
            "old/flows_attic.json"
        ]
    );
    assert_eq!(files[1].1, FLOW);
    let manifest: Value = serde_json::from_str(&files[0].1).unwrap();
    assert_eq!(
        manifest,
        json!({"unit": "pump", "version": "1.2.3", "commit": commit,
               "modules": {"x": "1.0.0"}})
    );

    let first = fs::read(&archive).unwrap();
    let (code, text) = fixture.run(&Call::default());
    assert_eq!(code, 0, "{text}");
    assert_ne!(fixture.archive(), archive);
    assert_eq!(fs::read(fixture.archive()).unwrap(), first);
}

#[test]
fn the_flows_of_the_repository_are_named_after_it() {
    let fixture = Fixture::new(DECLARATION, &[("pump/flows.json", FLOW)]);
    let (code, text) = fixture.run(&Call {
        unit: ".",
        component: None,
        ..Call::default()
    });
    assert_eq!(code, 0, "{text}");
    let archive = fixture.archive();
    assert_eq!(archive.file_name().unwrap(), "plant-1.2.3.tar.gz");
    let names: Vec<String> = unpacked(&archive)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        names,
        ["manifest.json", "other/flows.json", "pump/flows.json"]
    );
}

#[test]
fn a_flow_file_that_cannot_be_packed_fails_at_it() {
    let fixture = Fixture::new(
        &format!(
            "{DECLARATION}\n[[exclude]]\npath = \"pump/draft/flows.json\"\nreason = \"a draft\"\n"
        ),
        &[
            ("pump/draft/flows.json", FLOW),
            ("pump/a/flows.json", FLOW),
            ("pump/b/flows.json", &FLOW.replace("1.0.0", "2.0.0")),
            ("pump/c/flows.json", "{}"),
            ("pump/d/flows.json", "[]"),
        ],
    );
    fs::remove_file(fixture.root().join("pump/d/flows.json")).unwrap();
    let text = fixture.fails(&Call::default());
    has(
        &text,
        "::error file=pump/draft/flows.json::pump/draft/flows.json: is taken out of the check node-red by an \
         [[exclude]] entry, and the build packs only flow files that were checked: remove the \
         entry, or move the file out of the unit",
    );
    has(
        &text,
        "::error file=pump/b/flows.json::pump/b/flows.json: names the module x at 2.0.0, and the flows of the unit \
         name it at 1.0.0 as well; a device holds one version of a module",
    );
    assert!(
        text.contains(
            "::error file=pump/c/flows.json::pump/c/flows.json: no flow file of Node-RED: "
        ),
        "{text}"
    );
    assert!(
        text.contains("::error file=pump/d/flows.json::pump/d/flows.json: cannot be read: "),
        "{text}"
    );
}

#[test]
fn a_unit_that_cannot_be_built_fails_by_name() {
    let empty = Fixture::new(DECLARATION, &[("pump/README.md", "# Pump\n")]);
    has(
        &empty.fails(&Call::default()),
        "::error::'pump' builds node-red but holds no flow file the check node-red checks, \
         flows.json or flows_<hostname>.json.",
    );
    let fixture = Fixture::new(DECLARATION, &[("pump/flows.json", FLOW)]);
    has(
        &fixture.fails(&Call {
            version: None,
            ..Call::default()
        }),
        "::error::The plan gives 'pump' no version of this run, so there is no version for its \
         manifest.",
    );
    has(
        &fixture.fails(&Call {
            component: Some("a b"),
            ..Call::default()
        }),
        "::error::The archive would be named a b-1.2.3.tar.gz, which GitHub would not keep as \
         the name of a release asset as it is: a name of ASCII letters, digits, '.', '-' and '_' \
         that does not start with a dot is kept.",
    );
    // A folder with the file that is no repository has no commit.
    let elsewhere = fixture.base.path().join("elsewhere");
    fs::create_dir_all(elsewhere.join("pump")).unwrap();
    fs::write(elsewhere.join("pump/flows.json"), FLOW).unwrap();
    let text = fixture.fails(&Call {
        root: Some(fs::canonicalize(elsewhere).unwrap()),
        ..Call::default()
    });
    assert!(
        text.contains("::error::The commit of the build is not known: "),
        "{text}"
    );
    let text = fixture.fails(&Call {
        temp: Some(fixture.base.path().join("nowhere")),
        ..Call::default()
    });
    assert!(
        text.contains("::error::the archive pump-1.2.3.tar.gz cannot be written in "),
        "{text}"
    );
    let text = fixture.fails(&Call {
        outputs: Some(fixture.base.path().join("no/such/outputs")),
        ..Call::default()
    });
    assert!(
        text.contains("::error::the outputs of the step cannot be written to "),
        "{text}"
    );
}

#[test]
fn the_names_are_those_the_release_looks_for() {
    assert_eq!(
        artifact("a/b", "1.0.0", "c"),
        nebensound_repo::release::assets::artifact(
            "flows",
            &RelativePath::new("a/b").unwrap(),
            "1.0.0",
            "c",
            None
        )
    );
    assert_eq!(Build::of("node-red"), Some(Build::NodeRed));
    assert_eq!(Build::NodeRed.name(), "node-red");
    assert!(Build::NodeRed.takes_version());
}

#[test]
fn what_is_packed_is_judged_on_its_own() {
    // The check covers more than the unit in a repository that runs it at a
    // unit around this one, and takes the subflow from there.
    let user = "[\n    {\n        \"id\": \"n\",\n        \"type\": \"subflow:s\"\n    }\n]\n";
    let subflow = "[\n    {\n        \"id\": \"s\",\n        \"type\": \"subflow\"\n    }\n]\n";
    let fixture = Fixture::new(
        DECLARATION,
        &[("pump/flows.json", user), ("other/flows.json", subflow)],
    );
    let (code, text) = fixture.run(&Call::default());
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        "::error file=pump/flows.json,line=4,col=17::pump/flows.json:4:17: the node \"n\" is an instance of the subflow \
         \"s\", which no flow file of the unit defines",
    );
    let fixture = Fixture::new(
        DECLARATION,
        &[("pump/flows.json", user), ("pump/s/flows.json", subflow)],
    );
    let (code, text) = fixture.run(&Call::default());
    assert_eq!(code, 0, "{text}");
}
