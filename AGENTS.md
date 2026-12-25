# Contribution Rules

This repository is Nebensound's central pipeline: one reusable workflow, the
actions it is built from, and the tool `nebensound-repo` that reads a
repository's declaration. Every repository that calls it runs its code, so a change here
changes what every caller runs. These rules apply to every change, whoever or
whatever writes it.

The organization's
[coding guidelines](https://github.com/Nebensound/coding-guidelines) hold here
as well; the rules below add what is particular to this repository.

## Principles

Every change is held against these six rules.
[The principles](docs/principles.md) give the reason for each, the trust model,
and what does not hold yet. Where a rule below or a page of the reference
describes something else, it describes the state of today, and that page names
the issue that changes it, or says that none exists yet.

1. **A simple flow.** A preparing job reads the declaration, decides which jobs
   start and hands on the matrix for that. Every job runs the tool itself and
   works out what it needs from the repository at the commit of the run; no plan
   is handed from job to job. The checks run as a matrix of the same call: one
   job for all checks that only read the repository's files, and one job for
   each check that runs code of the repository. What can be put together is
   put together. Adding a check does not add a special path to the workflow.
2. **Reading and executing are kept apart.** A reading check runs only programs
   of the pipeline on the repository's files, with configuration that is data.
   An executing check runs code of the repository: build scripts, tests, an
   image build. The two never share a job. Only "passed" or "failed" crosses
   from one job to another.
3. **All logic is Rust, in the tool, and tested.** A step of a workflow or of an
   action is one call of the tool. No logic in shell, in YAML expressions or in
   embedded scripts, beyond what a program that is a library needs to be
   called. Python only where nothing else is possible.
4. **External programs are the exception and are started from the tool.** What
   can sensibly be done in Rust inside the tool is done there. An external
   program is a standard tool: very widely used and maintained. Every external
   program, action and package stands in one list, with its exact version and
   a digest, in a form an automatic updater reads. For the language's own
   toolchain the installer's verification counts as the digest.
5. **One rule per kind of problem.** A case that was not thought of is answered
   by a rule that removes its kind, not by a special case on top. A pull
   request that adds a second exception to the same rule stops and asks for
   the rule.
6. **Secrets and write permissions reach only what has been merged.** No job
   that runs code of the repository gets a secret or a token that can write,
   and no step that holds a secret or such a token compiles or starts code of
   the repository. A check cannot protect its result against the code it
   checks; the review of the change does that. Annotations are a reading aid,
   not proof.

## Checks, builds and version writers

- A check, a build and a version writer are each an entry of the register,
  code of the tool and its test cases. None has a building block or a step of
  its own: the jobs of the checks and of the builds run the entries the
  preparing job hands on, each the same call of the tool, and the register
  says on which side a check is (`kind`). A check or a build added to the
  register and the tool changes no workflow file. A publish target is carried
  out by the tool's release stage, in the job `Publish`.
- A check that needs an exception uses one of the three forms of
  [the exceptions](docs/declaration.md#exceptions), a place in a file, a whole
  file or an entry of its policy file, each with its reason, and adds none.
- A check, a build, a version writer or a publish target that does not exist
  yet fails by name instead of being left out. A missing one reports nothing
  and leaves a pull request without a signal.
- A check, a build, a version writer and a publish target arrive with their
  test cases, in a folder of their own named after the register's category:
  at least one passing and one failing case under
  `cases/<category>/<name>/pass/` and `cases/<category>/<name>/fail/`, such as
  `cases/check/json/`, `cases/build/docker/` or `cases/target/crates.io/`. Each failing case names the finding it must produce,
  and each passing case of a version writer states the files the writer must
  leave (see
  [the README](README.md#test-cases-of-the-checks-the-builds-and-the-version-writers)).
  The gate runs them on every pull request through `cargo xtask check --all`,
  never through `cargo test`, so the cases are the proof that a check, a
  build, a version writer or a publish target works; a run linked once in the pull request that adds
  it is not needed. A change to what one of them finds changes its cases with
  it.

## The tool

The commands of `nebensound-repo` are limited to the tasks of a repository. The
tool has no external subcommands and never starts a program because a
subcommand's name matched it. Each program it starts is one of these, started
only by the calls named beside it:

| What                                                                                         | Who may start it                                                                                                 |
| -------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| Git, curl                                                                                    | every call of the tool                                                                                           |
| gh, the GitHub CLI                                                                           | only `new`                                                                                                       |
| A program of the register                                                                    | only the check or build the register names it for                                                                |
| The Rust toolchain that rustup provides (rustup, Cargo, rustc, rustfmt)                      | only the check for Rust and a build of Rust (and `nebensound-repo xtask`, which runs the repository's own xtask) |
| The Python that uv provides                                                                  | only the check for Python                                                                                        |
| Docker with its Buildx                                                                       | only the image build                                                                                             |
| ESPHome, with the frameworks, toolchains and components it fetches                           | only the build `esphome`                                                                                         |
| PlatformIO, with the platforms, toolchains and libraries it fetches                          | only the build `platformio`; the check `platformio` only its lint, which reads the configuration alone           |
| Clang (clang, clang++) and the llvm-profdata, llvm-cov and llvm-symbolizer it names          | only the check for C and C++                                                                                     |
| Code of the repository (its tests, its build scripts, the commands of the package it builds) | only executing checks and builds                                                                                 |

A reading check starts no toolchain of a language and no code of the
repository. A linter never looks for its configuration: the tool reads it in one
place, from one file per linter at the root of the repository, as data, carries
over only the keys it knows, fails on every other key and on every file it does
not read by name, and hands the linter what it wrote (see
[the tool](docs/tool.md#the-configuration-of-a-linter)). markdownlint,
Prettier, Stylelint and clang-format hold to that, and so does the link check, whose lychee
gets only the configuration the tool writes from the keys of `lychee.toml` it
knows, and the Rust check, whose cargo-deny gets only the configuration the
tool writes from the policy and the exceptions of `rust-dependencies.toml`. The other linters (Hadolint, actionlint, the Dockerfile formatter, Ruff,
Taplo's formatter and Pyright) still read the repository's configuration
themselves or follow a file it names, and some of their ways load code (see
[What does not hold yet](docs/principles.md#what-does-not-hold-yet)). uv is
pinned in the register; rustup, Docker, Clang and gh come from the machine, on
GitHub Actions from the runner image.

## Workflows and actions

- Workflows and jobs set minimal, explicit permissions, never wider than the
  caller granted.
- Third-party actions are pinned to a major version or to a full commit SHA.
- No workflow uses `pull_request_target`.
- The repository keeps no process of its own. It is checked by the pipeline it
  provides.

## Language and content

- Everything is English: identifiers, documentation, comments, logs, error
  messages, commit messages, issues and pull requests.
- Nothing private is named: no private repository, no internal host, no
  internal document. The repository is public, and so is its history.

## Titles of pull requests

The title of a pull request names, as its scope, the check or the part it
changes: `fix(rust): …`, `feat(python)!: …`. The notes of a release are
generated from the titles, and they are what a caller reads when its pin is
raised.

## Merging

While the repository is below `1.0.0`, a pull request may be merged into
`main` once all four hold:

1. The gate is green. Until every check of the base set is written, the gate
   cannot be green, and the rule reads instead: the only failures are the
   checks named as not written yet and the closing `Check` that sums them up.
   For the checks not written yet, the local check results stated in the pull
   request stand in: nothing fails, and every check that could not be run is
   named with its reason.
2. It was reviewed in a separate session that did not write it, with the
   findings as inline comments. Author and reviewer may act through the same
   GitHub account; what counts is that the reviewer starts without the
   author's context.
3. Every review thread is resolved.
4. It makes no decision its issue does not make. A decision is a choice that
   changes behaviour, an interface, a rule or the scope. Wording and details
   inside the issue's scope are not decisions: the pull request lists them and
   the review covers them. A pull request that needs a decision waits until
   its issue is amended.
