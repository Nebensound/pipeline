//! The cases of a publish target: each unit that publishes there built, its
//! artifact handed on to the double as an artifact of the run, and the
//! release stage run against the double, through a stand-in of the tool.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;

use support::{Scene, program::executable, write};
use xtask::cases::{self, Case, Direct, Expect, Owner};
use xtask::target::{Publishing, publishing};

/// The tool as far as a case of a publish target calls it. The plan names
/// the unit `a`, which builds and publishes to crates.io; `b`, which has no
/// build, and `c`, which has no version of the run, are passed over.
const NEBENSOUND_REPO: &str = r#"#!/bin/sh
shift 2
case "$1" in
  check) exit 0 ;;
  plan)
    [ -f vanish-at-setup ] && rm -f "$0"
    if [ -f none ]; then echo '{"units":[],"versions":[]}'
    elif [ -f garbage ]; then echo garbage
    else
      writer=cargo
      [ -f other-writer ] && writer=other
      echo '{"units":[{"kind":"component","name":"a","path":"a","build":"cargo-package"},{"kind":"component","name":"b","path":"b","build":null}],"versions":[{"kind":"component","name":"a","version":"1.0.0","writers":["'$writer'"],"targets":["crates.io"]},{"kind":"component","name":"b","version":"1.0.0","writers":[],"targets":["crates.io"]},{"kind":"component","name":"c","version":null,"writers":[],"targets":["crates.io"]},{"kind":"component","name":"d","version":"1.0.0","writers":[],"targets":["release-assets"]}]}'
    fi
    exit 0 ;;
  setup)
    echo "$*"
    [ -f setup-fails ] && exit 1
    [ -f vanish-at-write ] && rm -f "$0"
    exit 0 ;;
  write-versions)
    [ -f vanish-at-build ] && rm -f "$0"
    [ -f write-fails ] && exit 1
    echo written
    exit 0 ;;
  build)
    echo "build $2 $3 $4"
    echo "build event=$NEBENSOUND_EVENT pr=$NEBENSOUND_PULL_REQUEST"
    [ -f build-fails ] && { echo "::error::it fails"; exit 1; }
    [ -f vanish-at-release ] && rm -f "$0"
    [ -f no-outputs ] && exit 0
    file="$RUNNER_TEMP/a-1.0.0.crate"
    [ -f no-file ] || printf 'the crate' > "$file"
    echo "artifact=crate-a@1.0.0@x" >> "$GITHUB_OUTPUT"
    echo "path=$file" >> "$GITHUB_OUTPUT"
    exit 0 ;;
  release)
    echo "release $#"
    echo "token=$CRATES_IO_TOKEN repository=$GITHUB_REPOSITORY run=$GITHUB_RUN_ID"
    echo "oidc=$ACTIONS_ID_TOKEN_REQUEST_URL asking=$ACTIONS_ID_TOKEN_REQUEST_TOKEN wait=$NEBENSOUND_PAGES_WAIT"
    echo "release event=$NEBENSOUND_EVENT pr=$NEBENSOUND_PULL_REQUEST"
    echo "registry=$NEBENSOUND_GHCR_REGISTRY"
    echo "key=$(echo "$RELEASE_SIGNING_KEY" | wc -l | tr -d ' ')"
    curl -s "$GITHUB_API_URL/repos/case/case/actions/runs/$GITHUB_RUN_ID/artifacts"; echo
    curl -sL "$GITHUB_API_URL/repos/case/case/actions/artifacts/1/zip" | grep -a -o 'the crate'
    curl -s "$NEBENSOUND_CRATES_IO_INDEX/1/a"; echo
    curl -s "$GITHUB_API_URL/repos/case/case/environments/stable"; echo
    [ -f release-fails ] && { echo "::error::refused"; exit 1; }
    exit 0 ;;
esac
exit 2
"#;

/// Runs the case of these markers, with this double.toml, for crates.io.
fn run(
    markers: &[&str],
    double: Option<&str>,
    expect: Expect,
) -> (Result<Option<String>, xtask::Error>, String) {
    let scene = Scene::new();
    let dir = scene.path().join("case");
    let mut files: Vec<(&str, &str)> = markers.iter().map(|marker| (*marker, "")).collect();
    if let Some(double) = double {
        files.push(("double.toml", double));
    }
    files.push(("Cargo.toml", "[package]\n"));
    write(&dir, &files);
    let tool = scene.path().join("tool");
    executable(&tool, NEBENSOUND_REPO);
    let scratch = scene.path().join("scratch");
    fs::create_dir_all(&scratch).unwrap();
    let case = Case {
        name: "case".to_owned(),
        dir,
        expect,
        forbidden: Vec::new(),
        files: None,
    };
    let env = xtask::process::environment(std::env::vars_os().collect());
    let root = scene.path().join("root");
    let bench = Direct {
        tool: &tool,
        root: &root,
        env: &env,
        git: &"git".into(),
        scratch: &scratch,
        with_runtimes: false,
    };
    let mut out = Vec::new();
    let owner = Owner::Target("crates.io".to_owned());
    let verdict = cases::direct(bench, &owner, &case, &mut out);
    (verdict, String::from_utf8(out).unwrap())
}

const KNOWN: &str = "[environment]\nbranches = [\"main\"]\n\n[[crate]]\nname = \"a\"\nversions = \
                     [{ vers = \"0.9.0\", cksum = \"0\" }]\n";

#[test]
fn the_release_stage_runs_on_the_artifact_against_the_double() {
    let (verdict, out) = run(&[], Some(KNOWN), Expect::Pass);
    assert_eq!(verdict.unwrap(), None, "{out}");
    let set_up = out.find("    | setup --pinned cargo-package\n").unwrap();
    let written = out.find("    | written\n").unwrap();
    let built = out.find("    | build cargo-package -- a\n").unwrap();
    assert!(set_up < written && written < built, "{out}");
    assert!(!out.contains("-- b"), "{out}");
    assert!(out.contains("  > nebensound-repo release\n"), "{out}");
    for line in [
        "    | release 1\n",
        "    | token=token-of-the-case repository=case/case run=1\n",
        "    | oidc=http://127.0.0.1:",
        "/oidc asking=oidc-request-token-of-the-case wait=1\n",
        "    | build event= pr=\n",
        "    | release event= pr=\n",
        "    | registry=http://127.0.0.1:",
        "    | key=4\n",
        "    | {\"artifacts\":[{\"digest\":\"sha256:",
        "\"expired\":false,\"id\":1,\"name\":\"crate-a@1.0.0@x\",\"size_in_bytes\":",
        "    | the crate\n",
        "    | {\"cksum\":\"0\",\"name\":\"a\",\"vers\":\"0.9.0\",\"yanked\":false}\n",
        "    | {\"deployment_branch_policy\":{\"custom_branch_policies\":true,\"protected_branches\":false},\"name\":\"stable\"}\n",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
    assert!(
        out.contains("publish target crates.io, passing case `case`"),
        "{out}"
    );
}

#[test]
fn a_case_may_run_without_the_token_and_expect_a_finding() {
    let double = format!("token = false\n{KNOWN}");
    let (verdict, out) = run(&[], Some(&double), Expect::Pass);
    assert_eq!(verdict.unwrap(), None, "{out}");
    assert!(
        out.contains("    | token= repository=case/case run=1\n"),
        "{out}"
    );

    // Without a way to the OIDC token, and as a pull request's run.
    let double = format!("oidc = false\npull-request = true\n{KNOWN}");
    let (verdict, out) = run(&[], Some(&double), Expect::Pass);
    assert_eq!(verdict.unwrap(), None, "{out}");
    for line in [
        "    | oidc= asking= wait=1\n",
        "    | build event=pull_request pr=1\n",
        "    | release event=pull_request pr=1\n",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }

    let (verdict, out) = run(
        &["release-fails"],
        None,
        Expect::Fail(vec!["::error::refused".to_owned()]),
    );
    assert_eq!(verdict.unwrap(), None, "{out}");
    let (verdict, out) = run(&["release-fails"], None, Expect::Pass);
    assert_eq!(
        verdict.unwrap().as_deref(),
        Some("it fails on a case that is meant to pass"),
        "{out}"
    );
}

#[test]
fn a_case_may_run_without_the_signing_key_and_name_the_assets() {
    let double = format!("signing-key = false\nassets = []\n{KNOWN}");
    let (verdict, out) = run(&[], Some(&double), Expect::Pass);
    assert_eq!(verdict.unwrap(), None, "{out}");
    assert!(out.contains("    | key=1\n"), "{out}");

    let double = format!("assets = [\"a\"]\n{KNOWN}");
    let (verdict, out) = run(&[], Some(&double), Expect::Pass);
    assert_eq!(
        verdict.unwrap().as_deref(),
        Some("the releases hold the assets [], and the case names [\"a\"]"),
        "{out}"
    );
}

#[test]
fn a_case_without_an_artifact_builds_nothing_and_runs_the_stage() {
    let double = format!("artifact = false\n{KNOWN}");
    let (verdict, out) = run(&[], Some(&double), Expect::Pass);
    assert_eq!(verdict.unwrap(), None, "{out}");
    assert!(!out.contains("setup --pinned"), "{out}");
    assert!(!out.contains("    | build "), "{out}");
    assert!(out.contains("    | release 1\n"), "{out}");
    assert!(
        out.contains("    | {\"artifacts\":[],\"total_count\":0}\n"),
        "{out}"
    );
}

#[test]
fn what_keeps_the_stage_from_running_is_named() {
    for (markers, said) in [
        (
            &["none"][..],
            "no unit of the case publishes to `crates.io` with a version of the run, so the \
             target never runs",
        ),
        (
            &["write-fails"][..],
            "the version writer `cargo` fails on the case",
        ),
        (
            &["build-fails"][..],
            "the build `cargo-package` of a fails on the case",
        ),
        (
            &["setup-fails"][..],
            "the programs of the build `cargo-package` cannot be set up for the case: \
             `nebensound-repo setup --pinned cargo-package` failed",
        ),
    ] {
        let (verdict, out) = run(markers, None, Expect::Pass);
        assert_eq!(verdict.unwrap().as_deref(), Some(said), "{out}");
    }
    for (markers, double, problem) in [
        (&["garbage"][..], None, "the plan of phase 0 is no JSON"),
        (&["other-writer"][..], None, "the version writer `other`"),
        (
            &["no-outputs"][..],
            None,
            "the build names no artifact and no path in its outputs",
        ),
        (&["no-file"][..], None, "cannot read "),
        (&["vanish-at-setup"][..], None, "cannot start"),
        (&["vanish-at-write"][..], None, "cannot start"),
        (&["vanish-at-build"][..], None, "cannot start"),
        (&["vanish-at-release"][..], Some(KNOWN), "cannot start"),
        (&[][..], Some("[crate"), "double.toml is no TOML"),
    ] {
        let (verdict, out) = run(markers, double, Expect::Pass);
        let error = verdict.unwrap_err().to_string();
        assert!(error.contains(problem), "{markers:?}: {error}\n{out}");
    }
}

#[test]
fn the_units_that_publish_are_read_off_the_plan() {
    let plan = r#"{"units":[{"kind":"repository","name":null,"path":".","build":"cargo-package"}],
                  "versions":[{"kind":"repository","name":null,"version":"1.0.0","writers":["cargo"],"targets":["crates.io"]},
                              {"kind":"component","name":"gone","version":"1.0.0","targets":["crates.io"]},
                              {"kind":"component","name":"pathless","version":"1.0.0","targets":["crates.io"]}]}"#;
    let plan = plan.replace(
        r#""build":"cargo-package"}],"#,
        r#""build":"cargo-package"},{"kind":"component","name":"pathless","build":"cargo-package"}],"#,
    );
    assert_eq!(
        publishing(&plan, "crates.io").unwrap(),
        [Publishing {
            path: ".".to_owned(),
            build: "cargo-package".to_owned(),
            writers: vec!["cargo".to_owned()],
        }]
    );
    assert!(publishing("{}", "crates.io").unwrap().is_empty());
    assert!(publishing("x", "crates.io").is_err());
}
