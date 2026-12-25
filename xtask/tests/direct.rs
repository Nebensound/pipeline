//! The cases of the checks, the version writers and the builds: run through
//! the tool, built with Cargo, on every system.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

use support::{Scene, program::executable, write};
use xtask::Setup;
use xtask::cases::{self, Case, Direct, Expect, Owner};

/// The check `json`, which the tool runs, the version writer `cargo` and the
/// build `cargo-package`.
const REGISTER: &str = "[check.json]\nextensions = [\".json\"]\nkind = \"reading\"\n[version.cargo]\ncopy \
                        = \"x\"\n[build.cargo-package]\nproduces = \"crate\"\n";

const WORKFLOW: &str = r#"
jobs:
  declare:
    steps:
      - uses: $/.github/actions/tool
      - uses: $/.github/actions/phase0
  checks:
    strategy:
      matrix:
        include: ${{ fromJSON(needs.declare.outputs.entries) }}
    steps:
      - name: Run the entry
        run: nebensound-repo job "$ENTRY"
  builds:
    strategy:
      matrix:
        include: ${{ fromJSON(needs.declare.outputs.builds) }}
    steps:
      - name: Run the entry
        run: nebensound-repo job "$ENTRY"
"#;

const TOOL: &str =
    "runs:\n  using: composite\n  steps:\n    - shell: bash\n      run: echo the tool\n";

const PHASE0: &str = r#"
outputs:
  plan:
    value: ${{ steps.plan.outputs.plan }}
runs:
  using: composite
  steps:
    - id: plan
      shell: bash
      run: echo 'plan={"units":[{"path":".","checks":["json"]}]}' >> "$GITHUB_OUTPUT"
"#;

/// A building block of a check, which a check never has.
const BLOCK: &str = "runs:\n  using: composite\n  steps: []\n";

/// The tool as far as the xtask calls it: `setup` on this repository, phase 0,
/// the plan, `run`, `write-versions` and `build` on the repository of a case,
/// each on the repository in the working directory, as the files there
/// decide. None of them is handed a plan.
const NEBENSOUND_REPO: &str = r#"#!/bin/sh
[ "$1" = "-C" ] && [ "$(cd "$2" && pwd -P)" = "$(pwd -P)" ] || { echo "not on the case: $*"; exit 2; }
shift 2
case "$1" in
  setup)
    shift
    echo "setup $* GITHUB_ACTIONS=$GITHUB_ACTIONS"
    [ -f setup-fails ] && { echo "cannot download"; exit 1; }
    exit 0 ;;
  check)
    echo "check $2 $3 $4 GITHUB_ACTIONS=$GITHUB_ACTIONS"
    [ -f phase0-fails ] && { echo "error[x]: wrong"; exit 1; }
    [ -f vanish-at-plan ] && rm -f "$0"
    exit 0 ;;
  plan)
    [ -f garbage-plan ] && { echo garbage; exit 0; }
    if [ -f no-unit ]; then echo '{"units":[]}'
    elif [ -f versioned ]; then echo '{"units":[{"kind":"component","name":"a","path":"a","checks":[],"build":"cargo-package"},{"kind":"component","name":"b","path":"b","checks":[],"build":"cargo-package"}],"versions":[{"kind":"component","name":"a","path":"a","version":"1.0.0","writers":["cargo"]},{"kind":"component","name":"b","path":"b","version":"1.0.0","writers":[]}]}'
    elif [ -f other-writer ]; then echo '{"units":[{"kind":"component","name":"a","path":"a","checks":[],"build":"cargo-package"}],"versions":[{"kind":"component","name":"a","path":"a","version":"1.0.0","writers":["other"]}]}'
    elif [ -f unversioned ]; then echo '{"units":[{"kind":"component","name":"a","path":"a","checks":[],"build":"cargo-package"}],"versions":[{"kind":"component","name":"a","path":"a","version":null,"writers":[]}]}'
    elif [ -f planned ]; then echo '{"units":[{"path":".","checks":["planned"]}]}'
    else echo '::stop-commands::t'; echo '{"units":[{"path":".","checks":["json"]}]}'; echo '::t::'; fi
    [ -f vanish-at-run ] && rm -f "$0"
    exit 0 ;;
  run)
    shift
    git ls-files | grep -q -e expected-finding -e forbidden-line && { echo "the finding is committed"; exit 1; }
    if [ "$1" = "--plan" ]; then echo "plan: $(cat "$2")"; shift 2; fi
    echo "run $*"
    [ -f bad ] && { echo "::error file=bad::bad: wrong"; exit 1; }
    exit 0 ;;
  write-versions)
    [ -z "$2" ] || { echo "handed: $*"; exit 2; }
    echo "write-versions"
    [ -e expected-files ] && { echo "sees the statements"; exit 1; }
    [ -f write-fails ] && { echo "cannot write"; exit 1; }
    [ -f writes-nothing ] || printf '1.0.0\n' > version
    [ -f writes-more ] && printf 'x\n' > more
    [ -f writes-deep ] && mkdir -p deep && printf 'y\n' > deep/file
    [ -f touches ] && printf 'x\n' >> touches
    [ -f removes ] && rm -f removes
    [ -f unreadable ] && printf 'x\n' > secret && chmod 000 secret
    [ -f chmods ] && chmod +x mode
    [ -f copies-link ] && rm -f link && cp target link
    [ -f makes-link ] && ln -s version made
    [ -f leaks ] && mkdir -p expected-files && printf 'x\n' > expected-files/version
    exit 0 ;;
  build)
    shift
    if [ "$1" = "--plan" ]; then echo "plan given"; shift 2; fi
    echo "build $*"
    [ -d "$RUNNER_TEMP" ] && [ "$(basename "$RUNNER_TEMP")" = runner ] && echo "in the case's temp"
    [ -f build-fails ] && { echo "::error::it fails"; exit 1; }
    product="$RUNNER_TEMP/product-$3"
    if [ -f product-missing ]; then exit 0
    elif [ -f product-folder ] || [ -f "product-folder-$3" ]; then mkdir -p "$product"
    elif [ -f product-link ]; then : > "$product.real"; ln -s "$product.real" "$product"
    else : > "$product"; fi
    echo "path=$product" >> "$GITHUB_OUTPUT"
    exit 0 ;;
esac
"#;

/// A stand-in for `cargo` that names `tool` as the executable it built,
/// among messages of other kinds, and exits with `code`.
fn cargo(scene: &Scene, tool: &Path, code: u8) -> PathBuf {
    let path = scene.path().join(format!("cargo-{code}"));
    executable(
        &path,
        format!(
            "#!/bin/sh\necho \"$*\" > \"$(dirname \"$0\")/built\"\n\
             echo 'warning: from cargo' >&2\necho 'no JSON'\n\
             echo '{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\"other\"}},\"executable\":\"/x\"}}'\n\
             echo '{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\"nebensound-repo\"}},\"executable\":null}}'\n\
             echo '{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\"nebensound-repo\"}},\"executable\":\"{}\"}}'\n\
             exit {code}\n",
            tool.display()
        ),
    );
    path
}

/// A repository with the check `json`, which the tool runs, and the cases of
/// `json`, each naming what it expects. The version writer and the build of
/// its register bring no cases here.
fn repository(scene: &Scene) -> PathBuf {
    let root = scene.path().join("root");
    write(
        &root,
        &[
            ("register.toml", REGISTER),
            (".github/workflows/nebensound.yml", WORKFLOW),
            (".github/actions/tool/action.yml", TOOL),
            (".github/actions/phase0/action.yml", PHASE0),
            ("cases/check/json/pass/good/file", ""),
            ("cases/check/json/fail/bad/bad", ""),
            (
                "cases/check/json/fail/bad/expected-finding",
                "::error file=bad::bad: wrong\n",
            ),
            ("cases/check/json/fail/bad/forbidden-line", "::warning::*\n"),
        ],
    );
    root
}

/// A run on a developer's computer: without `GITHUB_ACTIONS`, even when the
/// tests themselves run on GitHub Actions.
fn setup(root: &Path, scratch: &Path, cargo: PathBuf) -> Setup {
    Setup {
        root: root.to_path_buf(),
        env: std::env::vars_os()
            .filter(|(name, _)| name != "GITHUB_ACTIONS")
            .collect(),
        scratch: scratch.to_path_buf(),
        cargo: cargo.into(),
    }
}

fn call(args: &[&str], setup: &Setup) -> (u8, String) {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let mut out = Vec::new();
    let code = xtask::run(&args, setup, &mut out);
    (code, String::from_utf8(out).unwrap())
}

#[test]
fn a_case_runs_phase_0_with_the_visibility_its_audience_fits() {
    let scene = Scene::new();
    let root = repository(&scene);
    let tool = scene.path().join("nebensound-repo");
    executable(&tool, NEBENSOUND_REPO);
    let setup = setup(&root, scene.path(), cargo(&scene, &tool, 0));
    let tests = root.join("cases/check/json");
    // A case whose declaration names the audience `internal` or `customer`
    // runs phase 0 as a private repository does; one that names `public`,
    // none or no readable one, as a public repository.
    write(
        &tests,
        &[
            (
                "pass/internal/.nebensound/repo.toml",
                "[repo]\naudience = \"internal\"\n",
            ),
            (
                "pass/customer/.nebensound/repo.toml",
                "[repo]\naudience = \"customer\"\n",
            ),
            (
                "pass/public/.nebensound/repo.toml",
                "[repo]\naudience = \"public\"\n",
            ),
            ("pass/none/.nebensound/repo.toml", "[repo]\n"),
            ("pass/unreadable/.nebensound/repo.toml", "[repo\n"),
        ],
    );
    let (code, out) = call(&["check", "--all"], &setup);
    assert_eq!(code, 0, "{out}");
    let private = "    | check --name=case --default-branch=main --visibility=private \
                   GITHUB_ACTIONS=true\n";
    let public = "    | check --name=case --default-branch=main --visibility=public \
                  GITHUB_ACTIONS=true\n";
    for (case, visibility) in [
        ("internal", private),
        ("customer", private),
        ("public", public),
        ("none", public),
        ("unreadable", public),
    ] {
        let group = out
            .split("::group::")
            .find(|group| group.starts_with(&format!("check json, passing case `{case}`")))
            .unwrap();
        assert!(group.contains(visibility), "{case}:\n{out}");
    }
}

#[test]
fn the_cases_of_a_check_run_through_the_tool() {
    let scene = Scene::new();
    let root = repository(&scene);
    let tool = scene.path().join("nebensound-repo");
    executable(&tool, NEBENSOUND_REPO);
    let setup = setup(&root, scene.path(), cargo(&scene, &tool, 0));

    let (code, out) = call(&["check", "--all"], &setup);
    assert_eq!(code, 0, "{out}");
    for line in [
        "::group::The tool, built with Cargo\n",
        "    | warning: from cargo\n",
        "::group::check json, the programs it calls\n",
        "  > nebensound-repo setup --pinned json\n",
        "    | setup --pinned json GITHUB_ACTIONS=true\n",
        "check json, passing case `good`: as expected\n",
        "check json, failing case `bad`: as expected\n",
        "  > nebensound-repo check --name=case --default-branch=main --visibility=public\n",
        "    | check --name=case --default-branch=main --visibility=public GITHUB_ACTIONS=true\n",
        "  > nebensound-repo run json -- .\n",
        "    | run json -- .\n",
        "Every check, version writer, build and publish target holds to its test cases.\n",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
    let built = fs::read_to_string(scene.path().join("built")).unwrap();
    assert!(
        built
            .starts_with("build --release --locked --quiet --message-format=json --manifest-path "),
        "{built}"
    );
    // A check is handed no plan: it works out its versions itself.
    assert!(!out.contains("run --plan"), "{out}");

    let tests = root.join("cases/check/json");
    // A case phase 0 refuses, and one whose plan starts the check nowhere.
    write(
        &tests,
        &[
            ("fail/phase0/phase0-fails", ""),
            ("fail/phase0/expected-finding", "x\n"),
            ("pass/nowhere/no-unit", ""),
        ],
    );
    let (code, out) = call(&["check", "--all"], &setup);
    assert_eq!(code, 1, "{out}");
    for line in [
        "::error::check json, failing case `phase0`: phase 0 fails on the case, so what it is a \
         case of never runs; a case has to pass phase 0\n",
        "::error::check json, passing case `nowhere`: no unit of the case starts the check \
         `json`, so the check never runs\n",
        "2 problem(s), each named above.\n",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
    // The programs of the check are set up before its first case.
    let set_up = out
        .find("  > nebensound-repo setup --pinned json\n")
        .unwrap();
    let first = out.find("::group::check json, passing case").unwrap();
    assert!(set_up < first, "{out}");

    // A setup that fails is a problem of its own, and the cases still run.
    write(&root, &[("setup-fails", "")]);
    let (code, out) = call(&["check", "--all"], &setup);
    assert_eq!(code, 1, "{out}");
    for line in [
        "    | cannot download\n",
        "::error::check json: `nebensound-repo setup --pinned json` failed, so its cases run \
         with the programs that are there\n",
        "check json, failing case `bad`: as expected\n",
        "3 problem(s), each named above.\n",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
}

#[test]
fn on_github_actions_the_setup_may_install_a_runtime() {
    let scene = Scene::new();
    let root = repository(&scene);
    let tool = scene.path().join("nebensound-repo");
    executable(&tool, NEBENSOUND_REPO);
    let mut setup = setup(&root, scene.path(), cargo(&scene, &tool, 0));
    setup.env.push(("GITHUB_ACTIONS".into(), "true".into()));

    let (code, out) = call(&["check", "--all"], &setup);
    assert_eq!(code, 0, "{out}");
    for line in [
        "  > nebensound-repo setup --pinned --with-runtimes json\n",
        "    | setup --pinned --with-runtimes json GITHUB_ACTIONS=true\n",
        "check json, passing case `good`: as expected\n",
        "check json, failing case `bad`: as expected\n",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }

    // A setup that fails names the call it made.
    write(&root, &[("setup-fails", "")]);
    let (code, out) = call(&["check", "--all"], &setup);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains(
            "::error::check json: `nebensound-repo setup --pinned --with-runtimes json` failed, \
             so its cases run with the programs that are there\n"
        ),
        "{out}"
    );
}

#[test]
fn only_github_actions_set_to_true_is_a_run_on_github() {
    let env = |value: &str| vec![("GITHUB_ACTIONS".into(), value.into())];
    assert!(cases::on_github(&env("true")));
    assert!(!cases::on_github(&env("false")));
    assert!(!cases::on_github(&env("")));
    assert!(!cases::on_github(&[("CI".into(), "true".into())]));
    assert!(!cases::on_github(&[]));
}

/// Takes the check `json` out of the repository at `root`, with its register
/// entry.
fn without_json(root: &Path) {
    fs::remove_dir_all(root.join("cases/check/json")).unwrap();
    let register = REGISTER.replace(
        "[check.json]\nextensions = [\".json\"]\nkind = \"reading\"\n",
        "",
    );
    write(root, &[("register.toml", &register)]);
}

#[test]
fn a_passing_case_of_a_build_that_hands_on_no_file_is_named() {
    let scene = Scene::new();
    let root = repository(&scene);
    let tool = scene.path().join("nebensound-repo");
    executable(&tool, NEBENSOUND_REPO);
    write(
        &root,
        &[
            ("cases/build/cargo-package/pass/one-file/versioned", ""),
            ("cases/build/cargo-package/pass/a-folder/versioned", ""),
            ("cases/build/cargo-package/pass/a-folder/product-folder", ""),
            ("cases/build/cargo-package/pass/nothing/versioned", ""),
            ("cases/build/cargo-package/pass/nothing/product-missing", ""),
            ("cases/build/cargo-package/fail/fails/versioned", ""),
            ("cases/build/cargo-package/fail/fails/build-fails", ""),
            (
                "cases/build/cargo-package/fail/fails/expected-finding",
                "::error::it fails\n",
            ),
        ],
    );
    let (code, out) = call(
        &["check", "--all"],
        &setup(&root, scene.path(), cargo(&scene, &tool, 0)),
    );
    assert_eq!(code, 1, "{out}");
    for line in [
        "build cargo-package, passing case `one-file`: as expected\n",
        "build cargo-package, failing case `fails`: as expected\n",
        "::error::build cargo-package, passing case `nothing`: the build of `a` names no output \
         `path`, so it hands on nothing; a build hands on one file\n",
        "2 problem(s), each named above.\n",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
    assert!(
        out.lines().any(|line| {
            line.starts_with(
                "::error::build cargo-package, passing case `a-folder`: the build of `a` names ",
            ) && line.ends_with(
                "/product-a as its output `path`, which is not one regular file; a build \
                     hands on one file",
            )
        }),
        "{out}"
    );
}

#[test]
fn when_every_case_holds_nothing_is_reported() {
    let scene = Scene::new();
    let root = repository(&scene);
    let tool = scene.path().join("nebensound-repo");
    executable(&tool, NEBENSOUND_REPO);

    let (code, out) = call(
        &["check", "--all"],
        &setup(&root, scene.path(), cargo(&scene, &tool, 0)),
    );
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("They agree.\n"), "{out}");
    assert!(
        out.contains("check json, failing case `bad`: as expected\n"),
        "{out}"
    );
    assert!(
        out.ends_with(
            "Every check, version writer, build and publish target holds to its test cases.\n"
        ),
        "{out}"
    );

    // Without room for the run, nothing runs.
    let file = scene.path().join("a file");
    fs::write(&file, "").unwrap();
    let (code, out) = call(
        &["check", "--all"],
        &setup(&root, &file, cargo(&scene, &tool, 0)),
    );
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("::error::cannot make a directory for the run in "),
        "{out}"
    );
    assert!(!out.contains("::group::"), "{out}");
    assert!(out.ends_with("1 problem(s), each named above.\n"), "{out}");
}

#[test]
fn a_disagreement_of_the_layout_alone_fails_the_run() {
    let scene = Scene::new();
    let root = repository(&scene);
    let tool = scene.path().join("nebensound-repo");
    executable(&tool, NEBENSOUND_REPO);
    // Every case holds; only the check has a block, which a check never has.
    write(&root, &[(".github/actions/check-json/action.yml", BLOCK)]);

    let (code, out) = call(
        &["check", "--all"],
        &setup(&root, scene.path(), cargo(&scene, &tool, 0)),
    );
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains(
            "::error::`check-json` is a building block of the check `json`, and a check has \
             none: "
        ),
        "{out}"
    );
    assert!(!out.contains("They agree.\n"), "{out}");
    for case in ["passing case `good`", "failing case `bad`"] {
        assert!(
            out.contains(&format!("check json, {case}: as expected\n")),
            "{out}"
        );
    }
    assert!(out.ends_with("1 problem(s), each named above.\n"), "{out}");
}

#[test]
fn without_any_case_no_tool_is_built() {
    let scene = Scene::new();
    let root = repository(&scene);
    without_json(&root);

    // Cargo is not even there: nothing needs it.
    let (code, out) = call(
        &["check", "--all"],
        &setup(&root, scene.path(), scene.path().join("no-cargo")),
    );
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("They agree.\n"), "{out}");
    assert!(!out.contains("::group::"), "{out}");
}

#[test]
fn without_a_tool_no_case_runs() {
    let scene = Scene::new();
    let root = repository(&scene);
    let tool = scene.path().join("nebensound-repo");
    executable(&tool, NEBENSOUND_REPO);

    // Cargo fails.
    let (code, out) = call(
        &["check", "--all"],
        &setup(&root, scene.path(), cargo(&scene, &tool, 101)),
    );
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("::error::Cargo built no tool `nebensound-repo`, so no case can run\n"),
        "{out}"
    );

    // Cargo names nothing it built.
    let silent = scene.path().join("silent-cargo");
    executable(&silent, "#!/bin/sh\nexit 0\n");
    let (code, out) = call(&["check", "--all"], &setup(&root, scene.path(), silent));
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("::error::Cargo built no tool"), "{out}");

    // There is no Cargo.
    let (code, out) = call(
        &["check", "--all"],
        &setup(&root, scene.path(), scene.path().join("no-cargo")),
    );
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("::error::cannot start `") && out.contains("to build the tool"),
        "{out}"
    );

    // What Cargo names cannot be started.
    let (code, out) = call(
        &["check", "--all"],
        &setup(
            &root,
            scene.path(),
            cargo(&scene, &scene.path().join("gone"), 0),
        ),
    );
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("::error::check json, passing case `good`: cannot be run: cannot start "),
        "{out}"
    );
    assert!(
        out.contains("::error::check json: the programs it calls cannot be set up: cannot start "),
        "{out}"
    );
}

#[test]
fn a_case_that_breaks_off_cannot_be_run() {
    let scene = Scene::new();
    let env = xtask::process::environment(std::env::vars_os().collect());
    let git = "git".into();
    let root = repository(&scene);
    let run = |marker: &str, scratch: &Path, owner: &Owner| {
        let dir = scene.path().join(format!("case-{marker}"));
        write(&dir, &[(marker, "")]);
        let tool = scene.path().join(format!("tool-{marker}"));
        executable(&tool, NEBENSOUND_REPO);
        let case = Case {
            name: marker.to_owned(),
            dir,
            expect: Expect::Pass,
            forbidden: Vec::new(),
            files: None,
        };
        let bench = Direct {
            tool: &tool,
            root: &root,
            env: &env,
            git: &git,
            scratch,
            with_runtimes: false,
        };
        let mut out = Vec::new();
        let verdict = cases::direct(bench, owner, &case, &mut out);
        (verdict, String::from_utf8(out).unwrap())
    };
    let check = |name: &str| Owner::Check(name.to_owned());

    let file = scene.path().join("a file");
    fs::write(&file, "").unwrap();
    let (verdict, out) = run("anything", &file, &check("json"));
    let error = verdict.unwrap_err().to_string();
    assert!(
        error.contains("cannot make a directory for the case"),
        "{error}"
    );
    assert!(out.ends_with("::endgroup::\n"), "{out}");

    let scratch = scene.path().join("scratch");
    fs::create_dir_all(&scratch).unwrap();
    for (marker, owner, message) in [
        ("vanish-at-plan", check("json"), "cannot start"),
        (
            "garbage-plan",
            check("json"),
            "the plan of phase 0 is no JSON",
        ),
        ("vanish-at-run", check("json"), "cannot start"),
    ] {
        let (verdict, out) = run(marker, &scratch, &owner);
        let error = verdict.unwrap_err().to_string();
        assert!(error.contains(message), "{marker}: {error}\n{out}");
    }

    // A case whose directory is gone cannot be copied.
    let tool = scene.path().join("tool-gone");
    executable(&tool, NEBENSOUND_REPO);
    let bench = Direct {
        tool: &tool,
        root: &root,
        env: &env,
        git: &git,
        scratch: &scratch,
        with_runtimes: false,
    };
    let gone = Case {
        name: "gone".to_owned(),
        dir: scene.path().join("gone"),
        expect: Expect::Pass,
        forbidden: Vec::new(),
        files: None,
    };
    let error = cases::direct(bench, &check("json"), &gone, &mut Vec::new()).unwrap_err();
    assert!(error.to_string().contains("`cp -R"), "{error}");

    // A check is handed no plan, whatever it is: a job of the checks works
    // out the versions itself.
    let (verdict, out) = run("planned", &scratch, &check("planned"));
    assert_eq!(verdict.unwrap(), None, "{out}");
    assert!(out.contains("    | run planned -- .\n"), "{out}");
    assert!(!out.contains("plan: "), "{out}");
    assert!(!out.contains("run --plan"), "{out}");
}

/// A repository of version writers and builds, and a way to run one of them
/// against a case of these markers.
struct Owners {
    scene: Scene,
    root: PathBuf,
    scratch: PathBuf,
    count: Cell<usize>,
}

impl Owners {
    fn new() -> Self {
        let scene = Scene::new();
        let root = repository(&scene);
        let scratch = scene.path().join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        Self {
            scene,
            root,
            scratch,
            count: Cell::new(0),
        }
    }

    /// Runs `owner` against a case of these markers. A passing case of a
    /// version writer states the file `version` as the stand-in writes it.
    fn run(
        &self,
        markers: &[&str],
        owner: &Owner,
        expect: Expect,
    ) -> (Result<Option<String>, xtask::Error>, String) {
        let stated: &[(&str, &str)] =
            if matches!(owner, Owner::Version(_)) && expect == Expect::Pass {
                &[("version", "1.0.0\n")]
            } else {
                &[]
            };
        self.run_stating(markers, stated, owner, expect)
    }

    /// Runs `owner` against a case of these markers that states these files
    /// in `expected-files`, or none when there are none.
    fn run_stating(
        &self,
        markers: &[&str],
        stated: &[(&str, &str)],
        owner: &Owner,
        expect: Expect,
    ) -> (Result<Option<String>, xtask::Error>, String) {
        let dir = self.fresh();
        let files: Vec<(&str, &str)> = markers.iter().map(|marker| (*marker, "")).collect();
        write(&dir, &files);
        if !stated.is_empty() {
            write(&dir.join(cases::EXPECTED_FILES), stated);
        }
        self.run_in(dir, owner, expect)
    }

    /// A folder for a case, one no other case of this repository has.
    fn fresh(&self) -> PathBuf {
        let count = self.count.get() + 1;
        self.count.set(count);
        self.scene.path().join(format!("case-{count}"))
    }

    /// Runs `owner` against the case in the folder `dir`, which states what
    /// its `expected-files` holds, when it holds that folder.
    fn run_in(
        &self,
        dir: PathBuf,
        owner: &Owner,
        expect: Expect,
    ) -> (Result<Option<String>, xtask::Error>, String) {
        let folder = dir.join(cases::EXPECTED_FILES);
        let files = folder.exists().then_some(folder);
        let tool = self.scene.path().join("tool");
        executable(&tool, NEBENSOUND_REPO);
        let case = Case {
            name: "case".to_owned(),
            dir,
            expect,
            forbidden: Vec::new(),
            files,
        };
        let env = xtask::process::environment(std::env::vars_os().collect());
        let bench = Direct {
            tool: &tool,
            root: &self.root,
            env: &env,
            git: &"git".into(),
            scratch: &self.scratch,
            with_runtimes: false,
        };
        let mut out = Vec::new();
        let verdict = cases::direct(bench, owner, &case, &mut out);
        (verdict, String::from_utf8(out).unwrap())
    }
}

fn writer(name: &str) -> Owner {
    Owner::Version(name.to_owned())
}

fn build(name: &str) -> Owner {
    Owner::Build(name.to_owned())
}

#[test]
fn a_version_writer_writes_once_without_a_plan() {
    let owners = Owners::new();
    let (verdict, out) = owners.run(&["versioned"], &writer("cargo"), Expect::Pass);
    assert_eq!(verdict.unwrap(), None, "{out}");
    assert!(
        out.contains("  > nebensound-repo write-versions\n"),
        "{out}"
    );
    assert!(out.contains("    | write-versions\n"), "{out}");
    let (verdict, out) = owners.run(
        &["versioned", "write-fails"],
        &writer("cargo"),
        Expect::Fail(vec!["cannot write".to_owned()]),
    );
    assert_eq!(verdict.unwrap(), None, "{out}");
    let (verdict, out) = owners.run(&["unversioned"], &writer("cargo"), Expect::Pass);
    assert_eq!(
        verdict.unwrap().as_deref(),
        Some("no unit of the case selects the version writer `cargo`, so it never writes"),
        "{out}"
    );
}

#[test]
fn a_build_runs_after_the_writers_of_its_unit() {
    let owners = Owners::new();
    // A build runs once per unit with a version of the run, after the
    // writers that unit selects, and only when they passed; none of them is
    // handed the plan.
    let (verdict, out) = owners.run(&["versioned"], &build("cargo-package"), Expect::Pass);
    assert_eq!(verdict.unwrap(), None, "{out}");
    assert_eq!(out.matches("    | write-versions\n").count(), 1, "{out}");
    let written = out.find("    | write-versions\n").unwrap();
    let built = out.find("    | build cargo-package -- a\n").unwrap();
    assert!(written < built, "{out}");
    assert!(out.contains("    | build cargo-package -- b\n"), "{out}");
    assert!(!out.contains("plan given"), "{out}");
    // What a build leaves for the step after it lies in the case's folder.
    assert!(out.contains("    | in the case's temp\n"), "{out}");
    let (verdict, out) = owners.run(
        &["versioned", "write-fails"],
        &build("cargo-package"),
        Expect::Fail(vec!["cannot write".to_owned()]),
    );
    assert_eq!(verdict.unwrap(), None, "{out}");
    assert!(!out.contains("build cargo-package -- a"), "{out}");
    let (verdict, out) = owners.run(
        &["versioned", "build-fails"],
        &build("cargo-package"),
        Expect::Fail(vec!["::error::it fails".to_owned()]),
    );
    assert_eq!(verdict.unwrap(), None, "{out}");
    let (verdict, out) = owners.run(&["versioned"], &build("other"), Expect::Pass);
    assert_eq!(
        verdict.unwrap().as_deref(),
        Some(
            "no unit of the case starts the build `other` with a version of the run, so the \
             build never runs"
        ),
        "{out}"
    );
    let (verdict, out) = owners.run(&["unversioned"], &build("cargo-package"), Expect::Pass);
    assert!(verdict.unwrap().is_some(), "{out}");
}

#[test]
fn a_passing_case_of_a_build_hands_on_one_regular_file() {
    // Every build is held to the same rule: each call names as its output
    // `path` one regular file, else the passing case fails, whatever the
    // build.
    let owners = Owners::new();
    let (verdict, out) = owners.run(&["versioned"], &build("cargo-package"), Expect::Pass);
    assert_eq!(verdict.unwrap(), None, "{out}");
    let (verdict, out) = owners.run(
        &["versioned", "product-folder"],
        &build("cargo-package"),
        Expect::Pass,
    );
    let problem = verdict.unwrap().unwrap();
    assert!(
        problem.starts_with("the build of `a` names ")
            && problem.ends_with(
                "product-a as its output `path`, which is not one regular file; a build hands on \
             one file"
            ),
        "{problem}\n{out}"
    );
    let (verdict, out) = owners.run(
        &["versioned", "product-missing"],
        &build("cargo-package"),
        Expect::Pass,
    );
    assert_eq!(
        verdict.unwrap().as_deref(),
        Some(
            "the build of `a` names no output `path`, so it hands on nothing; a build hands on \
             one file"
        ),
        "{out}"
    );
    // A symbolic link is no regular file, even to one.
    let (verdict, out) = owners.run(
        &["versioned", "product-link"],
        &build("cargo-package"),
        Expect::Pass,
    );
    let problem = verdict.unwrap().unwrap();
    assert!(
        problem.starts_with("the build of `a` names ")
            && problem.ends_with(
                "product-a as its output `path`, which is not one regular file; a build hands \
                 on one file"
            ),
        "{problem}\n{out}"
    );
    // Every call of the build is held to it, not only the first: of the two
    // units of the case, only the second hands on a folder.
    let (verdict, out) = owners.run(
        &["versioned", "product-folder-b"],
        &build("cargo-package"),
        Expect::Pass,
    );
    let problem = verdict.unwrap().unwrap();
    assert!(
        problem.starts_with("the build of `b` names ")
            && problem.ends_with(
                "product-b as its output `path`, which is not one regular file; a build hands \
                 on one file"
            ),
        "{problem}\n{out}"
    );
    // A failing case is judged by its findings alone.
    let (verdict, out) = owners.run(
        &["versioned", "product-missing", "build-fails"],
        &build("cargo-package"),
        Expect::Fail(vec!["::error::it fails".to_owned()]),
    );
    assert_eq!(verdict.unwrap(), None, "{out}");
}

#[test]
fn a_writer_the_tool_does_not_know_cannot_be_run() {
    let owners = Owners::new();
    // A writer the tool does not write for cannot be run, on its own or
    // before a build.
    for owner in [writer("other"), build("cargo-package")] {
        let (verdict, out) = owners.run(&["other-writer"], &owner, Expect::Pass);
        let error = verdict.unwrap_err().to_string();
        assert!(
            error.contains("the version writer `other`"),
            "{error}\n{out}"
        );
    }

    // A plan that is none, and a tool that is gone before the writers run.
    for (markers, owner, message) in [
        (
            &["no-unit"][..],
            writer("cargo"),
            "the plan of phase 0 names no versions",
        ),
        (
            &["garbage-plan"][..],
            build("cargo-package"),
            "the plan of phase 0 is no JSON",
        ),
        (
            &["versioned", "vanish-at-run"][..],
            build("cargo-package"),
            "cannot start",
        ),
    ] {
        let (verdict, out) = owners.run(markers, &owner, Expect::Pass);
        let error = verdict.unwrap_err().to_string();
        assert!(error.contains(message), "{markers:?}: {error}\n{out}");
    }
}

#[test]
fn a_check_with_a_stray_case_stops_the_run() {
    let scene = Scene::new();
    let root = repository(&scene);
    let tool = scene.path().join("nebensound-repo");
    executable(&tool, NEBENSOUND_REPO);
    write(&root, &[("cases/check/json/pass/stray", "")]);
    let (code, out) = call(
        &["check", "--all"],
        &setup(&root, scene.path(), cargo(&scene, &tool, 0)),
    );
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("stray is no case"), "{out}");
    // The layout names the stray entry and the run stops at it: each is
    // counted.
    assert!(out.ends_with("2 problem(s), each named above.\n"), "{out}");
}

#[test]
fn a_version_writer_needs_no_programs_set_up_and_a_check_or_a_build_gets_its_own() {
    let scene = Scene::new();
    let env = Vec::new();
    let git = "git".into();
    let tool = scene.path().join("tool");
    executable(&tool, NEBENSOUND_REPO);
    let root = repository(&scene);
    let bench = Direct {
        tool: &tool,
        root: &root,
        env: &env,
        git: &git,
        scratch: scene.path(),
        with_runtimes: false,
    };
    let mut out = Vec::new();
    assert_eq!(
        cases::set_up(bench, &root, &writer("cargo"), &mut out),
        None
    );
    assert!(out.is_empty());
    for (owner, name) in [
        (Owner::Check("json".to_owned()), "json"),
        (build("cargo-package"), "cargo-package"),
        (build("docker"), "docker"),
    ] {
        let mut out = Vec::new();
        assert_eq!(cases::set_up(bench, &root, &owner, &mut out), None);
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.contains(&format!(
                "::group::{}, the programs it calls\n",
                owner.label()
            )),
            "{out}"
        );
        assert!(
            out.contains(&format!("  > nebensound-repo setup --pinned {name}\n")),
            "{out}"
        );
    }
}

#[test]
fn a_passing_case_of_a_version_writer_holds_to_the_files_it_states() {
    let owners = Owners::new();
    let cargo = writer("cargo");
    let pass = || Expect::Pass;
    let problem = |markers: &[&str], stated: &[(&str, &str)]| {
        let (verdict, out) = owners.run_stating(markers, stated, &cargo, pass());
        verdict.unwrap().unwrap_or_else(|| panic!("{out}"))
    };
    let lead = "what the writer leaves differs from what the case states in expected-files: ";

    // The writer leaves the file the case states, beside a committed one it
    // changes into what the case states, deep below the root too; a file
    // a desktop leaves behind is no statement.
    let (verdict, out) = owners.run_stating(
        &["versioned", "version", "writes-deep"],
        &[
            ("version", "1.0.0\n"),
            ("deep/file", "y\n"),
            (".DS_Store", "x"),
        ],
        &cargo,
        pass(),
    );
    assert_eq!(verdict.unwrap(), None, "{out}");

    // A writer that writes nothing fails the case, whether the file it should
    // have written is committed empty or not there at all.
    assert_eq!(
        problem(
            &["versioned", "version", "writes-nothing"],
            &[("version", "1.0.0\n")]
        ),
        format!(
            "{lead}`version` is not as the case states it: it ends before line 1, which the \
             case states as \"1.0.0\\n\""
        )
    );
    assert_eq!(
        problem(&["versioned", "writes-nothing"], &[("version", "1.0.0\n")]),
        format!("{lead}`version` is gone")
    );

    // A writer that writes the wrong thing fails it, a line too many as well.
    assert_eq!(
        problem(&["versioned"], &[("version", "2.0.0\n")]),
        format!(
            "{lead}`version` is not as the case states it: line 1 reads \"1.0.0\\n\", where the \
             case states \"2.0.0\\n\""
        )
    );
    assert_eq!(
        problem(&["versioned"], &[("version", "")]),
        format!(
            "{lead}`version` is not as the case states it: line 1 reads \"1.0.0\\n\", past the \
             end the case states"
        )
    );

    // So does a writer that writes, changes or removes a file the case states
    // nothing of, each named.
    assert_eq!(
        problem(
            &["versioned", "writes-more", "touches", "removes"],
            &[("version", "1.0.0\n")]
        ),
        format!(
            "{lead}`removes` is gone, and the case states no change to it; `touches` is not as \
             the case states it, and the case states no change to it: line 1 reads \"x\\n\", \
             past the end the case states; `more` was written, and the case states no such file"
        )
    );

    // A file the writer leaves that cannot be read stops the case.
    let (verdict, out) = owners.run_stating(
        &["versioned", "unreadable"],
        &[("version", "1.0.0\n")],
        &cargo,
        pass(),
    );
    let error = verdict.unwrap_err().to_string();
    assert!(
        error.starts_with("cannot read ") && error.contains("secret"),
        "{error}\n{out}"
    );

    // The mode counts as well as the bytes: a writer that makes a committed
    // file executable fails the case.
    assert_eq!(
        problem(&["versioned", "mode", "chmods"], &[("version", "1.0.0\n")]),
        format!(
            "{lead}`mode` is not as the case states it, and the case states no change to \
             it: it is an executable file, where the case states a file"
        )
    );

    // The statements never reach the writer: one that sees them fails the
    // case, and so does a repository that holds the folder afterwards, which
    // the writer could have read.
    assert_eq!(
        problem(&["versioned", "leaks"], &[("version", "1.0.0\n")]),
        format!("{lead}`expected-files/version` was written, and the case states no such file")
    );
    let (verdict, out) =
        owners.run_stating(&["versioned"], &[("version", "1.0.0\n")], &cargo, pass());
    assert_eq!(verdict.unwrap(), None, "{out}");
    assert!(!out.contains("sees the statements"), "{out}");

    // A failing case is judged by its findings alone.
    let (verdict, out) = owners.run(
        &["versioned", "writes-nothing", "write-fails"],
        &cargo,
        Expect::Fail(vec!["cannot write".to_owned()]),
    );
    assert_eq!(verdict.unwrap(), None, "{out}");
}

#[test]
fn only_a_passing_case_of_a_version_writer_states_files_and_it_has_to() {
    let owners = Owners::new();
    // A passing case of a version writer that states nothing fails before the
    // writer runs.
    let (verdict, out) = owners.run_stating(&["versioned"], &[], &writer("cargo"), Expect::Pass);
    assert_eq!(
        verdict.unwrap().as_deref(),
        Some(
            "the passing case states no file the writer leaves, so a writer that writes nothing \
             or the wrong thing would pass it; a passing case of a version writer states them \
             in expected-files"
        ),
        "{out}"
    );
    assert!(!out.contains("  > nebensound-repo"), "{out}");
    // The case of another owner that states files fails by name instead of
    // being passed without a look at them.
    for owner in [
        build("cargo-package"),
        Owner::Check("json".to_owned()),
        Owner::Target("crates.io".to_owned()),
    ] {
        let (verdict, out) = owners.run_stating(
            &["versioned"],
            &[("version", "1.0.0\n")],
            &owner,
            Expect::Pass,
        );
        assert_eq!(
            verdict.unwrap().as_deref(),
            Some(
                "the case holds expected-files, and only a passing case of a version writer \
                 states the files it leaves"
            ),
            "{out}"
        );
    }
}

#[test]
fn a_symbolic_link_counts_as_a_link_and_is_never_followed() {
    use std::os::unix::fs::symlink;
    let owners = Owners::new();
    let cargo = writer("cargo");
    let lead = "what the writer leaves differs from what the case states in expected-files: ";
    // A case that commits a link to a file and one to a folder.
    let case = |markers: &[&str], stated: &[(&str, &str)]| {
        let dir = owners.fresh();
        let mut files: Vec<(&str, &str)> = vec![
            ("versioned", ""),
            ("target", "t\n"),
            ("folder/inside", "i\n"),
        ];
        files.extend(markers.iter().map(|marker| (*marker, "")));
        write(&dir, &files);
        symlink("target", dir.join("link")).unwrap();
        symlink("folder", dir.join("to-a-folder")).unwrap();
        let folder = dir.join(cases::EXPECTED_FILES);
        write(&folder, &[("version", "1.0.0\n")]);
        for (path, target) in stated {
            symlink(target, folder.join(path)).unwrap();
        }
        dir
    };

    // The links stay as they are committed, the one to a folder included.
    let (verdict, out) = owners.run_in(case(&[], &[]), &cargo, Expect::Pass);
    assert_eq!(verdict.unwrap(), None, "{out}");

    // A writer that puts a copy of its target where a link was fails the case.
    let (verdict, out) = owners.run_in(case(&["copies-link"], &[]), &cargo, Expect::Pass);
    assert_eq!(
        verdict.unwrap().as_deref(),
        Some(
            format!(
                "{lead}`link` is not as the case states it, and the case states no change to it: \
                 it is a file, where the case states a link to `target`"
            )
            .as_str()
        ),
        "{out}"
    );

    // A link the case states is held to its target.
    let (verdict, out) = owners.run_in(
        case(&["makes-link"], &[("made", "version")]),
        &cargo,
        Expect::Pass,
    );
    assert_eq!(verdict.unwrap(), None, "{out}");
    let (verdict, out) = owners.run_in(
        case(&["makes-link"], &[("made", "other")]),
        &cargo,
        Expect::Pass,
    );
    assert_eq!(
        verdict.unwrap().as_deref(),
        Some(
            format!(
                "{lead}`made` is not as the case states it: it is a link to `version`, where the \
                 case states a link to `other`"
            )
            .as_str()
        ),
        "{out}"
    );
}

#[test]
fn what_a_writer_left_is_compared_byte_for_byte() {
    // Bytes that are no UTF-8 differ even where their text reads the same.
    assert_eq!(
        cases::difference(b"\xff\n", b"\xfe\n"),
        "the two differ only in bytes that are no UTF-8"
    );
    assert_eq!(
        cases::difference(b"a\r\n", b"a\n"),
        "line 1 reads \"a\\n\", where the case states \"a\\r\\n\""
    );

    // A case or a folder of statements that is gone cannot be read.
    let scene = Scene::new();
    write(scene.path(), &[("case/file", ""), ("workspace/file", "")]);
    for (case, stated) in [("case", "gone"), ("gone", "case")] {
        let error = cases::left(
            &scene.path().join(case),
            &scene.path().join(stated),
            &scene.path().join("workspace"),
        )
        .unwrap_err();
        assert!(error.to_string().starts_with("cannot list "), "{error}");
    }
}
