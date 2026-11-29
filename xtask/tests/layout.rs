//! The register, the building blocks, the test cases of the checks and
//! `nebensound.yml` say the same thing.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::path::Path;

use support::{Scene, write};
use xtask::Error;
use xtask::cases::{Case, Expect};
use xtask::layout::{self, Directory, Folder};

#[test]
fn this_repository_agrees() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let found = layout::check(&root).unwrap();
    assert_eq!(found.problems, Vec::<String>::new());
    assert!(
        found.blocks.contains(&"build-docker".to_owned()),
        "{:?}",
        found.blocks
    );
    assert!(
        !found.blocks.contains(&"phase0".to_owned()),
        "{:?}",
        found.blocks
    );
    // Every check the tool runs has its cases, and none of them a block.
    assert_eq!(
        found.checks,
        [
            "css",
            "dockerfile",
            "html",
            "json",
            "markdown",
            "python",
            "rust",
            "toml",
            "yaml"
        ]
    );
    assert!(
        !found.blocks.iter().any(|block| block.starts_with("check-")),
        "{:?}",
        found.blocks
    );
}

/// Two checks the tool runs, one on each side, and one it does not run.
const REGISTER: &str = r#"
[check.demo]
extensions = [".demo"]
kind = "reading"
[check.other]
extensions = [".other"]
kind = "executing"
[check.unwritten]
extensions = [".none"]
[version.cargo]
copy = "x"
[build.cargo-package]
produces = "crate"
[target."crates.io"]
accepts = ["crate"]
"#;

/// A case of each kind.
fn both() -> Vec<Case> {
    vec![case(Expect::Pass), case(Expect::Fail(vec!["x".to_owned()]))]
}

fn case(expect: Expect) -> Case {
    Case {
        name: "a".to_owned(),
        dir: "a".into(),
        expect,
        forbidden: Vec::new(),
    }
}

/// A block whose action.yml declares no input `plan`.
fn dir(name: &str, action: bool, cases: Result<Vec<Case>, Error>) -> Directory {
    Directory {
        name: name.to_owned(),
        action,
        plan: Ok(false),
        steps: Vec::new(),
        cases,
    }
}

/// The folder of the cases of a check.
fn folder(name: &str, cases: Result<Vec<Case>, Error>) -> Folder {
    Folder {
        name: name.to_owned(),
        cases,
    }
}

/// The folders of the two checks the tool runs, each with both kinds.
fn folders() -> Vec<Folder> {
    vec![folder("demo", Ok(both())), folder("other", Ok(both()))]
}

/// The keys of steps, each step's as written.
fn steps(keys: &[&[&str]]) -> Vec<Vec<String>> {
    keys.iter()
        .map(|step| step.iter().map(|key| (*key).to_owned()).collect())
        .collect()
}

/// A block with both kinds of cases whose action.yml declares the input
/// `plan`, or cannot be read.
fn planned(name: &str, plan: Result<bool, Error>) -> Directory {
    Directory {
        plan,
        ..dir(name, true, Ok(both()))
    }
}

/// The matrix of the jobs of the checks.
const ENTRIES: &str = "${{ fromJSON(needs.declare.outputs.entries) }}";

/// The matrix of the jobs of the builds.
const BUILDS: &str = "${{ fromJSON(needs.declare.outputs.builds) }}";

/// A workflow in the shape of `nebensound.yml`, with the list of written
/// builds `builds`, the steps `checking` in the job of the checks below its
/// call of the tool and the steps `building` in the job of the builds below
/// its `Not written yet`.
fn workflow(builds: &str, checking: &str, building: &str) -> String {
    format!(
        "jobs:\n  declare:\n    steps:\n      - uses: $/.github/actions/tool\n      - uses: actions/checkout@v7\n      - uses: $/.github/actions/phase0\n        id: phase0\n  checks:\n    strategy:\n      matrix:\n        include: {ENTRIES}\n    steps:\n      - name: Run the entry\n        run: nebensound-repo job \"$ENTRY\"\n{}  builds:\n    strategy:\n      matrix:\n        include: {BUILDS}\n    steps:\n      - name: Not written yet\n        env:\n          WRITTEN_BUILDS: '{builds}'\n{}",
        support::indent(checking, 6),
        support::indent(building, 6)
    )
}

/// The machinery of the workflow, which every comparison here holds.
fn machinery() -> Vec<Directory> {
    vec![
        dir("phase0", true, Ok(Vec::new())),
        dir("tool", true, Ok(Vec::new())),
    ]
}

/// The blocks `blocks` beside the machinery, in the order of their names.
fn with_machinery(blocks: Vec<Directory>) -> Vec<Directory> {
    let mut all = blocks;
    all.extend(machinery());
    all.sort_by(|left, right| left.name.cmp(&right.name));
    all
}

/// What a step that hands a build block other keys or inputs is told, when
/// the block declares no input `plan`.
const BUILD_FORM: &str = "other keys than `if`, `name`, `uses`, `with`, or that hands it other than `working-directory: ${{ matrix.path }}`";

/// The same when the block declares the input `plan`.
const PLANNED_FORM: &str = "other keys than `if`, `name`, `uses`, `with`, or that hands it other than `plan: ${{ needs.declare.outputs.plan }}` and `working-directory: ${{ matrix.path }}`";

/// The same when the block's action.yml cannot be read.
const EITHER_FORM: &str = "other keys than `if`, `name`, `uses`, `with`, or that hands it other than `working-directory: ${{ matrix.path }}`, or `plan: ${{ needs.declare.outputs.plan }}` and `working-directory: ${{ matrix.path }}`";

/// The line under `with` of a step that hands its block the plan of phase 0.
const WITH_PLAN: &str = "    plan: ${{ needs.declare.outputs.plan }}\n";

/// The step that calls the version writer `cargo`, as `nebensound.yml`
/// documents it.
const WRITER_STEP: &str = "- name: cargo\n  if: ${{ contains(matrix.writers, 'cargo') }}\n  uses: $/.github/actions/version-cargo\n  with:\n    plan: ${{ needs.declare.outputs.plan }}\n";

/// The step that calls the build `cargo-package`, as `nebensound.yml`
/// documents it.
const BUILD_STEP: &str = "- name: cargo-package\n  if: ${{ matrix.build == 'cargo-package' }}\n  uses: $/.github/actions/build-cargo-package\n  with:\n    working-directory: ${{ matrix.path }}\n";

/// The blocks of a version writer and a build, each with its cases, and the
/// machinery.
fn every_kind() -> Vec<Directory> {
    with_machinery(vec![
        dir("build-cargo-package", true, Ok(both())),
        dir("version-cargo", true, Ok(both())),
    ])
}

/// The workflow in which the writer and the build agree with their blocks.
fn agreeing() -> String {
    workflow(
        r#"["cargo-package"]"#,
        "",
        &format!("{WRITER_STEP}{BUILD_STEP}"),
    )
}

#[test]
fn agreeing_parts_find_nothing() {
    let found = layout::compare(REGISTER, &agreeing(), &every_kind(), &folders()).unwrap();
    assert_eq!(found.problems, Vec::<String>::new());
    assert_eq!(found.blocks, ["build-cargo-package", "version-cargo"]);
    assert_eq!(found.checks, ["demo", "other"]);
}

#[test]
fn a_check_has_no_block_and_no_step_of_its_own() {
    // A block of a check, even one the register knows, is named, and is no
    // block whose cases run.
    let mut blocks = every_kind();
    blocks.push(dir("check-demo", true, Ok(both())));
    blocks.push(dir("check-ghost", false, Ok(Vec::new())));
    let found = layout::compare(REGISTER, &agreeing(), &blocks, &folders()).unwrap();
    assert_eq!(
        found.problems,
        [
            "`check-demo` is a building block of a check, and a check has none: it is an entry of the register, code of the tool and its test cases under cases/check/demo/",
            "`check-ghost` has no action.yml",
            "`check-ghost` is a building block of a check, and a check has none: it is an entry of the register, code of the tool and its test cases under cases/check/ghost/",
        ]
    );
    assert_eq!(found.blocks, ["build-cargo-package", "version-cargo"]);

    // A step that calls one names a block that does not exist.
    let found = layout::compare(
        REGISTER,
        &workflow(
            r#"["cargo-package"]"#,
            "- name: demo\n  uses: $/.github/actions/check-demo\n",
            &format!("{WRITER_STEP}{BUILD_STEP}"),
        ),
        &every_kind(),
        &folders(),
    )
    .unwrap();
    assert_eq!(
        found.problems,
        ["nebensound.yml calls `check-demo`, which does not exist"]
    );
}

#[test]
fn every_check_the_tool_runs_has_its_cases_and_nothing_else_has_a_folder() {
    let found = layout::compare(
        REGISTER,
        &agreeing(),
        &every_kind(),
        &[
            folder("demo", Ok(vec![case(Expect::Pass)])),
            folder("ghost", Ok(both())),
            folder("unwritten", Ok(both())),
        ],
    )
    .unwrap();
    assert_eq!(
        found.problems,
        [
            "the check `other` has no test cases: they belong under cases/check/other/pass/ and cases/check/other/fail/",
            "the check `demo` has no failing test case under cases/check/demo/fail/",
            "cases/check/ghost/ belongs to no check the tool runs: the register has no check `ghost` that names its side",
            "cases/check/unwritten/ belongs to no check the tool runs: the register has no check `unwritten` that names its side",
        ]
    );
    // Only the cases of a check the tool runs run.
    assert_eq!(found.checks, ["demo"]);

    let found = layout::compare(
        REGISTER,
        &agreeing(),
        &every_kind(),
        &[
            folder("demo", Ok(vec![case(Expect::Fail(vec!["x".to_owned()]))])),
            folder("other", Err(Error::new("a broken case".to_owned()))),
        ],
    )
    .unwrap();
    assert_eq!(
        found.problems,
        [
            "the check `demo` has no passing test case under cases/check/demo/pass/",
            "a broken case",
        ]
    );
    assert_eq!(found.checks, ["demo", "other"]);
}

#[test]
fn a_step_of_a_block_carries_only_what_a_thin_block_needs() {
    let compare = |block: Directory, tool: Directory| {
        let mut blocks = vec![
            block,
            dir("phase0", true, Ok(Vec::new())),
            tool,
            dir("version-cargo", true, Ok(both())),
        ];
        blocks.sort_by(|left, right| left.name.cmp(&right.name));
        layout::compare(REGISTER, &agreeing(), &blocks, &folders())
            .unwrap()
            .problems
    };
    // The call of the tool and an action the block needs, with every key
    // they need.
    let thin = steps(&[
        &["name", "id", "shell", "env", "run"],
        &["name", "uses", "with"],
    ]);
    assert_eq!(
        layout::BLOCK_STEP_KEYS,
        ["name", "id", "shell", "env", "run", "uses", "with"]
    );
    // The workflow's machinery is no block, and is not held to the list.
    let machinery = Directory {
        steps: steps(&[&["if", "working-directory", "shell", "run"]]),
        ..dir("tool", true, Ok(Vec::new()))
    };
    let block = |keys: Vec<Vec<String>>| Directory {
        steps: keys,
        ..dir("build-cargo-package", true, Ok(both()))
    };
    assert_eq!(
        compare(block(thin.clone()), machinery),
        Vec::<String>::new()
    );

    // Any other key is named with its step, whatever else the step carries.
    let mut loose = thin;
    loose.extend(steps(&[
        &["shell", "run", "continue-on-error"],
        &["if", "uses", "working-directory"],
    ]));
    let allowed = "`name`, `id`, `shell`, `env`, `run`, `uses`, `with`";
    assert_eq!(
        compare(block(loose), dir("tool", true, Ok(Vec::new()))),
        [
            format!(
                "step 3 of `build-cargo-package` carries `continue-on-error`: a step of a block \
                 carries only {allowed}"
            ),
            format!(
                "step 4 of `build-cargo-package` carries `if`, `working-directory`: a step of a \
                 block carries only {allowed}"
            ),
        ]
    );
}

#[test]
fn a_version_writer_is_held_to_its_form_and_its_cases() {
    let blocks = |cases: Vec<Case>| {
        with_machinery(vec![
            dir("build-cargo-package", true, Ok(both())),
            dir("version-cargo", true, Ok(cases)),
        ])
    };
    let found = layout::compare(REGISTER, &agreeing(), &blocks(both()), &folders()).unwrap();
    assert_eq!(found.problems, Vec::<String>::new());

    let found = layout::compare(
        REGISTER,
        &workflow(r#"["cargo-package"]"#, "", BUILD_STEP),
        &blocks(vec![case(Expect::Pass)]),
        &folders(),
    )
    .unwrap();
    assert_eq!(
        found.problems,
        [
            "`version-cargo` is never called from nebensound.yml",
            "`version-cargo` has no failing test case under tests/fail/",
        ]
    );
}

#[test]
fn a_version_writer_is_called_only_in_its_form() {
    let problems = |step: &str| {
        layout::compare(
            REGISTER,
            &workflow(r#"["cargo-package"]"#, "", &format!("{step}{BUILD_STEP}")),
            &every_kind(),
            &folders(),
        )
        .unwrap()
        .problems
    };
    for step in [
        // Switched on the build, or with another condition.
        WRITER_STEP.replace(
            "contains(matrix.writers, 'cargo')",
            "matrix.build == 'cargo'",
        ),
        WRITER_STEP.replace("${{ contains", "${{ !cancelled() && contains"),
        WRITER_STEP.replace("name: cargo", "name: write"),
    ] {
        assert_eq!(
            problems(&step),
            [
                "nebensound.yml calls `version-cargo` from a step that is not named `cargo` and switched on it with `${{ contains(matrix.writers, 'cargo') }}`"
            ],
            "{step}"
        );
    }
    for step in [
        // The path instead of the plan, or both.
        WRITER_STEP.replace(
            "plan: ${{ needs.declare.outputs.plan }}",
            "working-directory: ${{ matrix.path }}",
        ),
        format!("{WRITER_STEP}    working-directory: ${{{{ matrix.path }}}}\n"),
        format!("{WRITER_STEP}  continue-on-error: true\n"),
    ] {
        assert_eq!(
            problems(&step),
            [
                "nebensound.yml calls `version-cargo` from a step with other keys than `if`, `name`, `uses`, `with`, or that hands it other than `plan: ${{ needs.declare.outputs.plan }}`"
            ],
            "{step}"
        );
    }
}

#[test]
fn a_build_is_held_to_its_list_its_form_and_its_cases() {
    let blocks = |cases: Vec<Case>| {
        with_machinery(vec![
            dir("build-cargo-package", true, Ok(cases)),
            dir("version-cargo", true, Ok(both())),
        ])
    };
    let found = layout::compare(
        REGISTER,
        &workflow(r#"["ghost"]"#, "", WRITER_STEP),
        &blocks(vec![case(Expect::Fail(vec!["x".to_owned()]))]),
        &folders(),
    )
    .unwrap();
    assert_eq!(
        found.problems,
        [
            "`build-cargo-package` is never called from nebensound.yml",
            "`build-cargo-package` exists, but `Not written yet` still fails for `cargo-package`",
            "`build-cargo-package` has no passing test case under tests/pass/",
            "`Not written yet` counts the build `ghost` as written, but it has no block",
        ]
    );

    let form = format!("a step with {BUILD_FORM}");
    for (step, problem) in [
        // A build that runs after a step that failed, or switched on another.
        (
            BUILD_STEP.replace("${{ matrix.build", "${{ !cancelled() && matrix.build"),
            "a step that is not named `cargo-package` and switched on it with `${{ matrix.build == 'cargo-package' }}`",
        ),
        (
            BUILD_STEP.replace("== 'cargo-package'", "!= ''"),
            "a step that is not named `cargo-package` and switched on it with `${{ matrix.build == 'cargo-package' }}`",
        ),
        // The plan alone, the plan from anywhere but phase 0, or the root
        // instead of the unit.
        (
            BUILD_STEP.replace(
                "working-directory: ${{ matrix.path }}",
                "plan: ${{ needs.declare.outputs.plan }}",
            ),
            form.as_str(),
        ),
        (format!("{BUILD_STEP}    plan: '{{}}'\n"), form.as_str()),
        (BUILD_STEP.replace("${{ matrix.path }}", "."), form.as_str()),
        // A key or value that is no text.
        (format!("{BUILD_STEP}  1: x\n"), form.as_str()),
        (BUILD_STEP.replace("${{ matrix.path }}", "1"), form.as_str()),
    ] {
        let found = layout::compare(
            REGISTER,
            &workflow(r#"["cargo-package"]"#, "", &format!("{WRITER_STEP}{step}")),
            &blocks(both()),
            &folders(),
        )
        .unwrap();
        assert_eq!(
            found.problems,
            [format!(
                "nebensound.yml calls `build-cargo-package` from {problem}"
            )],
            "{step}"
        );
    }
}

#[test]
fn a_build_gets_the_plan_exactly_when_its_block_takes_it() {
    let problems = |step: &str, plan: Result<bool, Error>| {
        layout::compare(
            REGISTER,
            &workflow(r#"["cargo-package"]"#, "", step),
            &with_machinery(vec![planned("build-cargo-package", plan)]),
            &folders(),
        )
        .unwrap()
        .problems
    };
    let with_plan = format!("{BUILD_STEP}{WITH_PLAN}");
    let elsewhere = format!("{BUILD_STEP}    plan: '{{}}'\n");
    assert_eq!(problems(&with_plan, Ok(true)), Vec::<String>::new());
    assert_eq!(
        problems(BUILD_STEP, Ok(true)),
        [
            "the step `cargo-package` of nebensound.yml hands `build-cargo-package` no plan, though its action.yml declares the input `plan`: the step hands it `plan: ${{ needs.declare.outputs.plan }}` as well"
        ]
    );
    assert_eq!(
        problems(&with_plan, Ok(false)),
        [
            "the step `cargo-package` of nebensound.yml hands `build-cargo-package` the plan, though its action.yml declares no input `plan`: the step hands it no `plan`"
        ]
    );
    // A step with another key is told the whole form, plan or not.
    assert_eq!(
        problems(&format!("{with_plan}  timeout-minutes: 1\n"), Ok(true)),
        [format!(
            "nebensound.yml calls `build-cargo-package` from a step with {PLANNED_FORM}"
        )]
    );
    assert_eq!(
        problems(&format!("{BUILD_STEP}  timeout-minutes: 1\n"), Ok(true)),
        [format!(
            "nebensound.yml calls `build-cargo-package` from a step with {PLANNED_FORM}"
        )]
    );

    // An action.yml that cannot be read is named, and leaves the plan open.
    let broken = || Err(Error::new("a broken action".to_owned()));
    for step in [BUILD_STEP, with_plan.as_str()] {
        assert_eq!(problems(step, broken()), ["a broken action"]);
    }
    assert_eq!(
        problems(&elsewhere, broken()),
        [
            "a broken action".to_owned(),
            format!("nebensound.yml calls `build-cargo-package` from a step with {EITHER_FORM}")
        ]
    );
}

#[test]
fn a_version_writer_below_a_build_is_named() {
    // The build would package the manifest Git holds, not the version of the
    // run.
    let found = layout::compare(
        REGISTER,
        &workflow(
            r#"["cargo-package"]"#,
            "",
            &format!("{BUILD_STEP}{WRITER_STEP}"),
        ),
        &every_kind(),
        &folders(),
    )
    .unwrap();
    assert_eq!(
        found.problems,
        [
            "nebensound.yml calls `version-cargo` below `build-cargo-package` in the job `builds`: every version writer stands before every build"
        ]
    );
}

#[test]
fn a_block_called_from_another_job_is_named() {
    for (checking, building, problems) in [
        // A copy of the build in the job of the checks: it would build in
        // every job of the checks, before Check passed and without any
        // writer. Above the writer, but in another job, so no order is
        // broken.
        (
            BUILD_STEP.to_owned(),
            format!("{WRITER_STEP}{BUILD_STEP}"),
            vec![format!(
                "nebensound.yml calls `build-cargo-package` from a job whose matrix is not `{BUILDS}`"
            )],
        ),
        // A version writer in the job of the checks only.
        (
            WRITER_STEP.to_owned(),
            BUILD_STEP.to_owned(),
            vec![format!(
                "nebensound.yml calls `version-cargo` from a job whose matrix is not `{BUILDS}`"
            )],
        ),
    ] {
        let found = layout::compare(
            REGISTER,
            &workflow(r#"["cargo-package"]"#, &checking, &building),
            &every_kind(),
            &folders(),
        )
        .unwrap();
        assert_eq!(found.problems, problems, "{checking}\n{building}");
    }

    // A job without a matrix, or one that is no text.
    for matrix in ["", "    strategy:\n      matrix:\n        include: [1]\n"] {
        let workflow = format!(
            "jobs:\n  builds:\n{matrix}    steps:\n      - name: Not written yet\n        env:\n          WRITTEN_BUILDS: '[]'\n{}",
            support::indent(WRITER_STEP, 6)
        );
        let found = layout::compare(
            REGISTER,
            &workflow,
            &[dir("version-cargo", true, Ok(both()))],
            &folders(),
        )
        .unwrap();
        assert_eq!(
            found.problems,
            [
                format!(
                    "nebensound.yml lists the written builds in `Not written yet` of a job whose matrix is not `{BUILDS}`: the units that run the builds would not fail for one without a block"
                ),
                format!(
                    "nebensound.yml calls `version-cargo` from a job whose matrix is not `{BUILDS}`"
                ),
            ],
            "{matrix}"
        );
    }
}

#[test]
fn the_list_of_written_builds_stands_in_the_job_of_the_builds() {
    // The list in a step of the job of the checks, and the job of the builds
    // without its own: a build without a block would pass there.
    let step = "      - name: Not written yet\n        env:\n          WRITTEN_BUILDS: '[\"cargo-package\"]'\n";
    let moved = agreeing().replace(step, "").replace(
        "      - name: Run the entry\n",
        &format!("{step}      - name: Run the entry\n"),
    );
    assert_ne!(moved, agreeing());
    let found = layout::compare(REGISTER, &moved, &every_kind(), &folders()).unwrap();
    assert_eq!(
        found.problems,
        [format!(
            "nebensound.yml lists the written builds in `Not written yet` of a job whose matrix is not `{BUILDS}`: the units that run the builds would not fail for one without a block"
        )]
    );
}

#[test]
fn every_disagreement_of_the_blocks_is_named() {
    let found = layout::compare(
        REGISTER,
        &workflow(
            r#"["cargo-package", "ghost"]"#,
            "",
            "- name: wrong\n  if: ${{ matrix.build == 'cargo-package' }}\n  uses: $/.github/actions/build-cargo-package\n  with:\n    working-directory: ${{ matrix.path }}\n- uses: $/.github/actions/build-gone\n",
        ),
        &[
            dir(
                "build-cargo-package",
                false,
                Ok(vec![case(Expect::Pass)]),
            ),
            dir("build-preset", true, Ok(both())),
            dir("phase0", true, Ok(Vec::new())),
            dir("publish-crates-io", true, Ok(both())),
            dir("tool", true, Ok(Vec::new())),
            dir(
                "version-cargo",
                true,
                Err(Error::new("a broken case".to_owned())),
            ),
        ],
        &folders(),
    )
    .unwrap();
    assert_eq!(
        found.problems,
        [
            "`build-cargo-package` has no action.yml",
            "nebensound.yml calls `build-cargo-package` from a step that is not named `cargo-package` and switched on it with `${{ matrix.build == 'cargo-package' }}`",
            "`build-cargo-package` has no failing test case under tests/fail/",
            "`build-preset` belongs to no register entry, and it is no machinery of the workflow (phase0, tool)",
            "`publish-crates-io` is a block for the target `crates.io`, and the xtask knows only how a version writer and a build are called and tested; it has to learn the other kind first",
            "`version-cargo` is never called from nebensound.yml",
            "a broken case",
            "nebensound.yml calls `build-gone`, which does not exist",
            "`Not written yet` counts the build `ghost` as written, but it has no block",
        ]
    );
    assert_eq!(
        found.blocks,
        ["build-cargo-package", "publish-crates-io", "version-cargo"]
    );

    // The machinery is called from the workflow too.
    let found = layout::compare(
        REGISTER,
        "jobs:\n  builds:\n    strategy:\n      matrix:\n        include: ${{ fromJSON(needs.declare.outputs.builds) }}\n    steps:\n      - name: Not written yet\n        env:\n          WRITTEN_BUILDS: '[]'\n",
        &machinery(),
        &folders(),
    )
    .unwrap();
    assert_eq!(
        found.problems,
        [
            "`phase0` is never called from nebensound.yml",
            "`tool` is never called from nebensound.yml",
        ]
    );
}

#[test]
fn entries_that_share_a_block_name_are_named() {
    let found = layout::compare(
        "[target.\"a.b\"]\naccepts = []\n[target.a-b]\naccepts = []\n",
        &workflow("[]", "", ""),
        &machinery(),
        &[],
    )
    .unwrap();
    assert_eq!(
        found.problems,
        ["the target `a-b` and the target `a.b` would both be the block `publish-a-b`"]
    );
}

#[test]
fn the_list_of_written_builds_has_to_be_there_once_and_readable() {
    let twice = "- name: Not written yet\n  env:\n    WRITTEN_BUILDS: '[]'\n";
    for (workflow, message) in [
        (
            "jobs:\n  a:\n    steps: []\n".to_owned(),
            "has 0 steps named `Not written yet` that list the written builds in `WRITTEN_BUILDS`",
        ),
        (
            "jobs:\n  a:\n    steps:\n      - name: Not written yet\n        env:\n          OTHER: '[]'\n"
                .to_owned(),
            "has 0 steps named `Not written yet` that list the written builds",
        ),
        (
            workflow("[]", "", twice),
            "has 2 steps named `Not written yet` that list the written builds",
        ),
        (
            workflow("not json", "", ""),
            "the list of written builds in `Not written yet` is no JSON list of names",
        ),
    ] {
        let found = layout::compare(REGISTER, &workflow, &[], &[]).unwrap();
        assert!(
            found
                .problems
                .iter()
                .any(|problem| problem.contains(message)),
            "{workflow}\n{:?}",
            found.problems
        );
    }
}

#[test]
fn parts_that_cannot_be_read_are_errors() {
    for (register, workflow, message) in [
        ("not = = toml", "jobs: {}\n", "the register is no TOML"),
        (REGISTER, "jobs: [unclosed", "nebensound.yml is no YAML"),
        (REGISTER, "name: no jobs\n", "nebensound.yml has no jobs"),
        (REGISTER, "", "nebensound.yml has no jobs"),
    ] {
        let error = layout::compare(register, workflow, &[], &[]).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }

    let scene = Scene::new();
    let root = scene.path();
    let missing = |root: &Path| layout::check(root).unwrap_err().to_string();
    assert!(missing(root).contains("register.toml"));
    write(root, &[(layout::REGISTER, REGISTER)]);
    assert!(missing(root).contains("nebensound.yml"));
    write(root, &[(layout::WORKFLOW, &workflow("[]", "", ""))]);
    assert!(missing(root).contains("cannot list"));

    // Without a folder of cases every check the tool runs misses its cases;
    // a folder that cannot be listed is an error.
    write(root, &[(".github/actions/tool/action.yml", "")]);
    let found = layout::check(root).unwrap();
    assert!(
        found
            .problems
            .contains(&"the check `demo` has no test cases: they belong under cases/check/demo/pass/ and cases/check/demo/fail/".to_owned()),
        "{:?}",
        found.problems
    );
    write(root, &[("cases/check", "")]);
    let error = missing(root);
    assert!(
        error.contains("cannot list") && error.contains("check"),
        "{error}"
    );
}

#[test]
fn every_directory_is_listed_with_its_cases() {
    let scene = Scene::new();
    let actions = scene.path().join("actions");
    write(
        &actions,
        &[
            ("build-b/action.yml", ""),
            ("build-b/tests/pass/a/file", ""),
            ("build-a/README.md", ""),
            (
                "build-c/action.yml",
                "inputs:\n  Plan:\n    required: true\nruns:\n  using: composite\n  steps: []\n",
            ),
            (
                "build-d/action.yml",
                "inputs:\n  working-directory:\n    required: true\nruns:\n  using: composite\n  steps:\n    - name: call\n      continue-on-error: true\n      run: x\n",
            ),
            ("a file", ""),
        ],
    );
    let found = layout::directories(&actions).unwrap();
    let names: Vec<(&str, bool, usize, Result<bool, String>)> = found
        .iter()
        .map(|dir| {
            (
                dir.name.as_str(),
                dir.action,
                dir.cases.as_ref().unwrap().len(),
                dir.plan.as_ref().copied().map_err(ToString::to_string),
            )
        })
        .collect();
    let empty = format!("{} is empty", actions.join("build-b/action.yml").display());
    assert_eq!(
        names,
        [
            ("build-a", false, 0, Ok(false)),
            ("build-b", true, 1, Err(empty)),
            // GitHub reads input names without regard to case.
            ("build-c", true, 0, Ok(true)),
            ("build-d", true, 0, Ok(false)),
        ]
    );
    // The keys of each step, as written; none where nothing could be read.
    let keys: Vec<&Vec<Vec<String>>> = found.iter().map(|dir| &dir.steps).collect();
    assert_eq!(
        keys,
        [
            &Vec::<Vec<String>>::new(),
            &Vec::new(),
            &Vec::new(),
            &steps(&[&["name", "continue-on-error", "run"]]),
        ]
    );
}

#[test]
fn every_folder_of_cases_is_listed_with_its_cases() {
    let scene = Scene::new();
    let checks = scene.path().join("check");
    // No folder, no cases.
    assert!(layout::folders(&checks).unwrap().is_empty());
    write(
        &checks,
        &[
            ("b/pass/one/file", ""),
            ("b/fail/two/file", ""),
            ("b/fail/two/expected-finding", "x\n"),
            ("a/README.md", ""),
            ("c/pass/stray", ""),
            ("a file", ""),
        ],
    );
    let found = layout::folders(&checks).unwrap();
    let names: Vec<(&str, Result<usize, String>)> = found
        .iter()
        .map(|folder| {
            (
                folder.name.as_str(),
                folder
                    .cases
                    .as_ref()
                    .map(Vec::len)
                    .map_err(ToString::to_string),
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            ("a", Ok(0)),
            ("b", Ok(2)),
            (
                "c",
                Err(format!(
                    "{} is no case: a case is a directory",
                    checks.join("c/pass/stray").display()
                ))
            ),
        ]
    );
}
