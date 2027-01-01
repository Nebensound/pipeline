# pipeline

Nebensound's central pipeline. A repository describes itself once, in
`.nebensound/repo.toml`, and calls the pipeline; the pipeline checks, builds and
publishes what that declaration says.

Work on it follows the organization's
[coding guidelines](https://github.com/Nebensound/coding-guidelines) and the
rules of its own in [AGENTS.md](AGENTS.md).

## What it is

- **One reusable workflow**, which a repository calls.
- **The checks, the builds and the version writers.** Each is an entry of the
  register, code of the tool and its test cases. The workflow names none: its
  jobs of the checks and of the builds each run one entry the tool hands on.
- **The tool `nebensound-repo`.** It reads a repository's declaration, checks
  it against the tree, tells the workflow which jobs to start for which part of
  the repository, and runs the checks and the builds.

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
| Clang (clang, clang++) and the llvm-profdata, llvm-cov and llvm-symbolizer it names          | only the check for C and C++                                                                                     |
| Code of the repository (its tests, its build scripts, the commands of the package it builds) | only executing checks and builds                                                                                 |

A reading check starts no toolchain of a language and no code of the
repository. uv is pinned in the register; rustup, Docker, Clang and gh come
from the machine, on GitHub Actions from the runner image.

## Status

`v0.1.0` is the first version meant for callers. From `v0.1.0` until `1.0.0` a
breaking change raises the minor version and every other change the patch (see
[How a version is resolved](docs/declaration.md#how-a-version-is-resolved)).
The code arrives piece by piece; the open issues and milestones show what comes
next.

## The tool on a computer

Every release of this repository carries the tool as a binary, one archive per
system, holding the binary and the licence: `nebensound-repo-<target>.tar.gz`,
with `<target>` one of `x86_64-unknown-linux-musl` (Linux on x86_64, linked
statically), `aarch64-apple-darwin` and `x86_64-apple-darwin`. The archive of
the newest release has a fixed address:

```text
https://github.com/Nebensound/pipeline/releases/latest/download/nebensound-repo-<target>.tar.gz
```

To verify a download against the attestation of its release, name the release
it came from and check it with gh 2.93.0 or later, logged in:

```sh
tag=v0.1.0
target=aarch64-apple-darwin
curl -fsSLO "https://github.com/Nebensound/pipeline/releases/download/$tag/nebensound-repo-$target.tar.gz"
gh release verify-asset "$tag" "nebensound-repo-$target.tar.gz" --repo Nebensound/pipeline
tar -xzf "nebensound-repo-$target.tar.gz" nebensound-repo
./nebensound-repo --version
```

Verify against the tag, not against the newest release: the newest can change
between the download and the check. The check proves that the file is an asset
of exactly that release and that its tag stood on its commit, not what the
binary was built from. The binary prints the version of the pipeline it
belongs to. On macOS it carries only the linker's ad-hoc signature: curl and gh
set no quarantine flag, so it starts, while one downloaded with a browser does
not until the flag is removed.

## Reference

- [The principles](docs/principles.md): the six rules every change is held
  against, what the pipeline protects, and what does not hold yet.
- [The declaration](docs/declaration.md): every field of
  `.nebensound/repo.toml`, its default and effect, and every finding phase 0
  reports.
- [The register](docs/register.md): the presets, checks, builds, publish
  targets, version writers and ecosystems a declaration can name, generated
  from the register compiled into the tool.
- [The phases](docs/phases.md): what runs, under which name, on a pull request
  and on a push.
- [Calling the workflow](docs/calling.md): how to pin, when the caller
  starts the workflow, which permissions it grants and why, why the
  schema line can run ahead of the pin, and how to change one linter rule in
  one place.
- [The tool](docs/tool.md): every call of `nebensound-repo`, the package at the
  root of this repository, and how to build and run it.

## Calling the pipeline

A repository describes itself in `.nebensound/repo.toml` and adds one caller
file, for example `.github/workflows/gate.yml`. This is the whole file:

```yaml
name: gate

on:
  pull_request:
    types:
      - opened
      - synchronize
      - reopened
      - edited
  push:
    branches:
      - main
      - pre
      - pre-*
  schedule:
    - cron: "23 4 * * 1"
  workflow_dispatch:

permissions:
  contents: read

jobs:
  nebensound:
    uses: Nebensound/pipeline/.github/workflows/nebensound.yml@<release tag>
    permissions:
      contents: write
      pull-requests: read
      id-token: write
      packages: write
      attestations: write
      deployments: write
      pages: write
      actions: read
    secrets: inherit
```

One job, no inputs: what the repository is stands in its declaration, and the
workflow reads it there. The reference is pinned to an exact version, so that a
change to the pipeline never reaches a repository as a silent switch: the tag of
a release of this repository, `vX.Y.Z`, which names one commit for good. A
caller pinned to the full SHA of a commit keeps working as it is (see
[Calling the workflow](docs/calling.md#pinning)).

`nebensound-repo init` writes the first draft of a repository's switch: the
declaration from what it recognises in the tree, this file as
`.github/workflows/nebensound.yml`, named `nebensound` and pinned to the tag of
the release the tool belongs to, the Dependabot configuration and the minimum
files every repository holds, such as the README and `LICENSE`. It writes each
file only where it is missing. The decisions a person takes, such as the
audience, the licence and the owners, it takes as arguments, and on a terminal
it asks for those not given. Every decision left open it marks with
`TODO(init)`, which `check` reports until it is taken (see <!-- nebensound:allow(todo) names the marker init writes -->
[the tool](docs/tool.md#switching-a-repository-to-the-pipeline)).
`nebensound-repo new <owner>/<name> --visibility <visibility>` starts a new
repository in one call: it creates it on GitHub, sets its merge settings, runs
`init` in its clone with the same answers and opens the pull request that adds
the pipeline (see [the tool](docs/tool.md#starting-a-new-repository)).

The file already holds what the parts planned after `v0.1.0` need, pre-branches
among them, so that they need no change to it. It starts the workflow on every
pull request, also when its title or description is edited, since the version
shown is read from them, on every push to `main`, `pre` and `pre-*`, every
Monday at 04:23 UTC on the head of `main`, and by hand. A push to a pre-branch
is checked as one to `main` is, but versions and pre-releases of pre-branches
are not built yet: such a run shows no version, builds nothing and publishes
nothing, and says so. A scheduled run checks and builds as a push to `main`
does, publishes nothing and never holds up a release; a run started by hand is
a scheduled run of the branch it is started on (see
[the phases](docs/phases.md#the-events-of-a-run)).

The job grants `contents: write`, `pull-requests: read`, `id-token: write`,
`packages: write`, `attestations: write`, `deployments: write`,
`pages: write` and `actions: read`, and hands on the repository's secrets
(`secrets: inherit`): what the planned parts of the pipeline need, not only
what today's jobs ask for. One job reads one secret: `Publish`, the key that signs
release assets (see [Calling the workflow](docs/calling.md#secrets)). Today
only the job `Publish` asks for more than a read token, `contents: write` to
write tags and releases after a push to `main`, `id-token: write` for the
publish targets `crates.io` and `pages`, `pages: write` for the publish target
`pages`, `packages: write` for the publish target `ghcr`, and `actions: read`
to fetch the artifacts of the run's builds and to
read the environment of `crates.io`; every other job, and
every job of a pull request, keeps a read token. Why the caller grants more is in
[Calling the workflow](docs/calling.md#permissions).

A run reports as `nebensound / Declare` (the preparing job: phase 0, the
declaration read and checked against the tree, and the version of every unit,
as a table in the summary of the run; when it fails, nothing after it starts),
then the jobs of the checks: `nebensound / Check files`, which runs every check
that only reads the repository's files, in every unit, and writes a table of
check by unit into the summary of the run; one job for each check that runs
code of the repository, once per unit it runs in
(`nebensound / Check rust (repository)`,
`nebensound / Check python (component <name>)`); and `nebensound / Check xtask`
where the repository has an xtask. When every job of the checks passed, one
job per unit that builds and has a version of the run, that is, one the commit
touches (`nebensound / Build repository`, `nebensound / Build component
<name>`), for a build with targets one per target with the target behind the
name. `nebensound / Check` sums up Declare, the jobs of the checks and the jobs
of the builds. After a push to `main`, `nebensound / Publish` tags and releases
every unit with a version of the run, attaches the archives of its build to
the release of a unit that publishes to `release-assets`, deploys the site of
its build to GitHub Pages for a unit that publishes to `pages`, uploads the
crate of its build for a unit that publishes to `crates.io`, and pushes the
image of its build to the container registry for a unit that publishes to
`ghcr`, before that release is published (see
[the phases](docs/phases.md#publish); the one-time setup is in
[Calling the workflow](docs/calling.md#publishing-to-cratesio) for crates.io
and in [Calling the workflow](docs/calling.md#publishing-to-github-pages) for
GitHub Pages, and the image names and their visibility in
[Calling the workflow](docs/calling.md#publishing-to-the-container-registry)). A ruleset requires
`nebensound / Check` alone. A check the register knows that the tool does not
run yet, and a build, a version writer or a publish target the run asks for
that nobody has written, fails by name in `nebensound / Check files`.

This repository calls the workflow the same way, with one difference: its own
[`gate.yml`](.github/workflows/gate.yml) calls the workflow at the commit that
is running, so a change to the pipeline is checked by the pipeline it changes.
The tool `nebensound-repo` is the package at the root of this repository, and
the xtask the other member of its one Cargo workspace, so the repository unit is
the tool and its version the tool's: its declaration selects the version writer
`cargo`, the Rust check over the workspace, the build `cargo-release` and
Dependabot for Cargo, the parts of the preset `rust-binary` that are written. Its tags `vX.Y.Z` are the only ones. Every pull request and
every push to `main` builds the tool for each target of `cargo-release`, and
each binary has to print the version of the run. Every merge to `main` touches
the repository and is released in full, as `vX.Y.Z`, the latest release, with
nothing attached yet. The build `cargo-package` is held to its test cases
instead.

## The checks

A check is an entry of the register, code of the tool and its test cases; it
has no step of its own. The preparing job hands on one
entry per job of the checks, and every such job is the same call of the tool
with its entry, `nebensound-repo job <entry>`, which works out everything else
from the repository at the commit of the run (see
[the tool](docs/tool.md#the-entries-of-the-checks)). The register says on which
side a check is: a reading check runs only programs of the pipeline on the
repository's files and runs in `Check files`, with every other reading check of
every unit; an executing check runs code of the repository and runs in a job of
its own for each unit it runs in. The two never share a job, and only passed or
failed leaves one. A check added to the register and the tool changes no
workflow file.

Every check checks one unit, and exactly the files `nebensound-repo files
<check> <unit path>` names: the files Git tracks below the unit's path whose
extension the register gives that check, less what an `[[exclude]]` entry of
the declaration takes out. A file nobody committed is not judged, and a
committed one is not missed. Each finding is an annotation on its file.

What the tool itself reads of the repository for a reading check, and what it
hands a program the check starts, is a file only as it stands there: a path
that is a symbolic link, lies behind one, or is no regular file is neither
opened by the tool nor handed on, the same test the preparing job reads the
declaration with. Such a file among those `files` names is left out, with a
line in the log that names it, and is no finding; what a link points to is
checked under its own path, where that is a file of the repository. A file the
check reads by name, such as `lychee.toml`, `.lycheeignore`, Hadolint's
configuration or a linter's configuration the tool reads, fails the check with
a finding on it instead: it is never taken as absent, since a check that went
on without it would pass with rules nobody chose. The same holds for the Cargo
files the key of a cache is made from: a refused one is left out of what is
read, with the same line in the log.

A program the check starts can still come to a file of the repository by
itself, and it follows a link there to wherever it points. lychee opens the
target of a local link with a fragment, such as `[x](out.md#heading)`, to look
for the heading, and asks whether the target of a local link exists. actionlint
opens the metadata of a local action (`uses: ./x` reads `x/action.yml`) and a
local reusable workflow, and finds `.github/actionlint.yaml` itself.
`taplo lint` loads the schema a TOML file names in its first line
(`#:schema <address>`) and every `$ref` of that schema. Taplo's formatter finds
`taplo.toml` at the root, and dockerfmt reads `.editorconfig`. Asciidoctor
opens a file a document includes and an image it embeds, and Typst a file a
document includes, imports or reads and an image it shows. Phase 0 failing
every tracked link that leaves the repository changes that
([#279](https://github.com/Nebensound/pipeline/issues/279)). lychee and `taplo lint` also open a file that a checked
file names by an absolute address (`file:///…`), which needs no link
([#280](https://github.com/Nebensound/pipeline/issues/280)).

Every job of the checks gets the tool the same way `Declare` does
([`.github/actions/tool`](.github/actions/tool)): the verified binary of the
release on the pinned commit, or, where there is none, a build from source that
comes from the cache phase 0 fills and is built only when the cache misses. So
do the jobs of the builds and the closing job `Check`, whose steps are calls of
the tool as well. The list of files does not travel through a job
output, which is limited in size. A job of the checks checks out the commit at
hand, and the whole history only for an entry that resolves the versions from
it: the Rust check, whose package test writes them.

For each check it runs, the call does two things:
`nebensound-repo setup --pinned --with-runtimes <check>` puts the pinned
version of every program the check calls into the tool's folder in the cache
directory, with a runtime one of them needs where the runner has none that is
new enough, and `nebensound-repo run <check> <unit path>` runs the check over
exactly the files `files` names. `run` starts the programs the register pins
with the flags described below, each part even when one before it failed, and
reports every finding with its file, and its line and column where the program
gives them: as an annotation in a workflow run, whose message starts with
`file:line:col:`, so that the log names the place too, and as a line that starts
with it elsewhere. A finding that fails nothing, such as a Hadolint
finding below the failure threshold, is a warning. What the programs print
stands in the output as well. `Check files` groups its log by check and writes
a table of check by unit into the log and into the summary of the run, and
below it the list of every finding.

The same `run` checks on a developer's computer, on Linux and macOS alike,
once `nebensound-repo setup` has put the programs in place. `run` installs
nothing: it takes the pinned copy of a program first and the computer's
otherwise, and fails with a pointer to `setup` where there is neither, while
the parts of the check whose programs are there still run.
markdownlint and Stylelint are run through their internals, so that the
repository's rules are laid over the pipeline's default, and Asciidoctor
through its library; of those three `run` takes only the pinned copy, and
markdownlint and Asciidoctor are libraries with no command. Whether
a JSON or a YAML file parses, whether the Dependabot configuration matches its
schema, and whether an HTML page carries what a page must carry, the tool
judges itself and starts no program for it. What `run` hands the programs, the
schemas for Taplo and for the Dependabot configuration and the pipeline's
linter defaults, is compiled into the tool.

### `asciidoc`

The check `asciidoc` reads; it checks every `.adoc` and `.asciidoc` file of the
unit through `nebensound-repo run asciidoc`, with Asciidoctor.js, the
JavaScript build of Asciidoctor, the reference implementation of the format:

- Every document that no other document includes whole is loaded in the safe
  mode `safe`, with its own folder as the base directory, as Asciidoctor loads
  a document it is called on, and converted to HTML in memory; nothing is
  written. A document that another includes whole is checked where it is
  included, with the attributes and the place it has there, since on its own
  it is often not a whole document. A document that another includes only in
  part (`tag=`, `tags=` or `lines=`) is checked on its own as well, since the
  rest of it is checked nowhere else. Where documents include each other and
  no document outside them includes any of them, the first of them is checked
  as if nothing included it, so that every document is checked.
- Every message Asciidoctor logs at the level of a warning or above while it
  loads and converts a document fails the check, as an annotation at the file
  and line the message names, which can be a file the document includes, or
  at the document where it names no file. A document Asciidoctor cannot load
  fails the check at that document. A path in a message is written from the
  root. A file that is not UTF-8 fails the check at that file and is not
  handed to Asciidoctor, which would read every invalid byte as a replacement
  character without a message, where a build of the document stops.
- An include is resolved as a build of the document resolves it: from the
  folder of the file that holds it. Safe mode keeps every include inside the
  folder of the document that is loaded, so an include that leaves that folder
  is a finding, also when the file it names lies elsewhere in the repository,
  and with it every path outside the repository: Asciidoctor brings the path
  back inside the folder with a warning, and so it does with the path of an
  image the document embeds. An include of an address reads nothing from the
  network and is a finding.
- No extension is registered and no package is loaded on behalf of a
  document. The tool sets three attributes in a way no line of the document,
  in its header or its body, and no `{set:…}` can change: `allow-uri-read`
  stays unset, so no include reads from the network; `source-highlighter`
  stays unset, so a highlighter that runs while the document is converted is
  never loaded; and `backend` stays `html5`, the built-in HTML converter, so a
  document that names another backend, such as `docbook5` or `manpage`,
  neither fails to load nor selects another converter.
- Asciidoctor has no configuration file, and the check reads none. The format
  has no standard formatter, so the check formats nothing.

Asciidoctor.js is pinned in the register, with its library, `@asciidoctor/core`,
as its companion, and `setup` installs nothing else. `run` takes only the pinned
copy, since it calls the library, and starts it on its runtime, Node.js. The
build [`asciidoctor`](#asciidoctor) calls the same copy through the same
script.

### `cpp`

The check `cpp` executes, in a job of its own per unit; it checks the C and C++
files of the unit (`.c`, `.h`, `.cpp`, `.hpp`, `.cc`, `.hh`, `.cxx`, `.ino`)
and builds and runs the unit's tests through `nebensound-repo run cpp`, which
runs the steps below in this order, each in a group of the log (see
[the tool](docs/tool.md#the-c-and-c-check)). clang-format 23.1.5, CMake 4.5.1,
with the CTest beside it, and Ninja 1.13.2 are the programs
[the register](docs/register.md#programs) pins, each by its version and
digests. The compiler is Clang from the machine, `clang` and `clang++` on the
`PATH`, on GitHub Actions from the runner image, as Docker is for the image
build; `llvm-profdata`, `llvm-cov` and `llvm-symbolizer` are taken only from
the folder that Clang lies in, as Clang names it when it prints its version
(`InstalledDir`), since another version may not read what this one wrote. A
Clang without `llvm-profdata` and `llvm-cov` there fails the check with that
as its finding.

- Formatted the way clang-format writes it: every file of the list, also one no
  test builds. clang-format gets each file on its standard input, with its path
  as the name it assumes, and the configuration the tool read, and it is
  started outside the repository, so it looks for no configuration and finds
  no `.clang-format-ignore`. A file that differs is a finding at the first
  place it differs.
- The tool reads `.clang-format` at the root as data, every document of it,
  carries over the keys the pinned clang-format reads, and fails by name on
  every other key. `BasedOnStyle: InheritParentConfig`, which takes the base
  from a file above, fails by name as well. The only way to leave code
  unformatted is the switch in the file with its allowance (below), so every
  setting that leaves code as it is written fails by name at any value but the
  one that switches it off: `DisableFormat` (`false`), `BasedOnStyle: none`
  (another style), `OneLineFormatOffRegex` (empty text),
  `SkipMacroDefinitionBody` (`false`) and `WhitespaceSensitiveMacros` (an
  empty list). A macro whose body must stay as written gets the switch and
  its allowance. Without the file,
  clang-format's own default holds, the LLVM style. A `.clang-format` in a
  folder below the root, `_clang-format` and `.clang-format-ignore` are not
  read and fail phase 0 (`unread-configuration`) and the check, unless an
  `[[exclude]]` entry takes them out. `.clang-format` is YAML, so the check
  `yaml` formats it with Prettier, as it does `.prettierrc`.
- A stretch switched off for clang-format (`// clang-format off`, which may go
  on after a `:`, or `/* clang-format off */`) is an
  [exception](docs/declaration.md#exceptions) at a place in a file: the
  allowance `nebensound:allow(format)` and its reason, in a comment on the line
  of the switch or the line directly above it. A switch without one, an
  allowance without a reason and an allowance with no switch on its line or
  the line below are findings, and phase 0 lists every stretch an allowance
  lets stay. The tool reads the comments line by line and does not parse the
  language, so a string or a block comment that reads like a switch needs an
  allowance as well.

  ```c
  // nebensound:allow(format) the weights stand in rows of four
  // clang-format off
  ```

- The tests build: the unit builds its tests in one way, CMake, with a
  `CMakeLists.txt` at the unit's path that registers them with CTest. A unit
  without that file fails at the unit, and the steps below do not run. The
  tool configures into a folder outside the repository with Ninja, Clang for C
  and C++, the build type `Debug` and these flags in `CMAKE_C_FLAGS` and
  `CMAKE_CXX_FLAGS`: AddressSanitizer and UndefinedBehaviorSanitizer without
  recovery, source-based coverage and the option that lays the code of a
  system header's macro into that header (below). A build that fails is a
  finding at each place the compiler or CMake names. The check sets no warning
  flags; warnings and static analysis are not part of it.
- The tests pass: CTest runs every test the unit registers, and a unit that
  registers none fails at its `CMakeLists.txt`. A test that fails is a finding;
  where its output holds the report of a sanitizer, the finding names it and
  stands at the place the report names, where that is a file of the
  repository; a leak stands at the first frame of its report in the
  repository, with the bytes and allocations LeakSanitizer counted.
- Every line, region and function is covered, each at 100 %, counted with
  `llvm-cov export` from the profiles of the test run. Each test program is
  read alone, with the profiles of its own runs, and what ran in any of them is
  covered; a program whose profile does not fit its code, which llvm-cov only
  warns about, fails the check. A region counts for the
  file it lies in, and the tool counts every measure from the regions
  themselves, never from llvm-cov's summary of a file. The code of a macro
  lies in the file that defines it, so the branch of `assert` a passing test
  never takes lies in a header of the system and is not counted, while an
  assertion macro the unit defines itself, with a branch no passing test
  takes, is counted and fails. Counted is every file of the list: a file
  outside the unit is not, and code of others kept in the unit, such as a test
  framework, is taken out with an `[[exclude]]` entry and its reason. A source
  file of the list (`.c`, `.cc`, `.cpp`, `.cxx`) the report does not name fails
  at the file: no test builds it. A header counts only where the report names
  it. A function counts once wherever it is compiled, such as a `static
inline` one in a header, and is covered when any test ran it. The programs
  measured are the ones the tests name first in their command, where CMake
  built them: a test started through another program, such as `cmake -E env`
  or a script, is not followed, and code built only into a shared library is
  not measured, so it is built into the tests as a static library.

A file an `[[exclude]]` entry takes out is neither formatted nor counted, and
it does not fail for being built by no test: that is the way for a file that
only builds for the device. `CMakeLists.txt` stands among
[the files nobody checks](docs/register.md#excluded-everywhere), as `Makefile`
does. A unit whose `CMakeLists.txt` drops the flags the tool set gets no
profile, and so fails on coverage; the sanitizers cannot be proven that way,
and the review of the change answers for them
([principle 6](docs/principles.md#6-what-the-pipeline-protects)).

Clang lays the code of a system header's macro into that header only with
`-mllvm -system-headers-coverage`, an option of LLVM's code generation that is
no part of Clang's documented interface. A Clang that no longer knows it
builds no unit at all, with a finding that says so, and the check has to
change with it; the passing case `assert`, whose test calls `assert`, shows in
every run of the gate that the option still does what the check relies on.

Every step runs even when one before it failed, so one run shows every
finding; the tests need the build, and the coverage needs the tests
registered. The build, the tests and the programs they start run without the
variables of the machine that would choose the compiler, add flags or change
how a sanitizer, the coverage or CMake and CTest act: `CC`, `CXX`, `CFLAGS`,
`CXXFLAGS`, `CPPFLAGS`, `LDFLAGS`, `LLVM_PROFILE_FILE`, the variables Clang
reads itself (`CCC_OVERRIDE_OPTIONS`, `CPATH`, `C_INCLUDE_PATH`,
`CPLUS_INCLUDE_PATH`, `OBJC_INCLUDE_PATH`, `OBJCPLUS_INCLUDE_PATH`,
`MACOSX_DEPLOYMENT_TARGET`, `LIBRARY_PATH` and `COMPILER_PATH`) and every
variable whose name starts with `CMAKE_`, `CTEST_`, `ASAN_`, `UBSAN_` or
`LSAN_`.

### `css`

The check `css` reads; it checks every `.css` and `.scss` file of the unit
through `nebensound-repo run css`:

- Formatted the way Prettier writes it, run as in [`json`](#json).
- No Stylelint finding, with the repository's configuration laid over the
  pipeline's default, `stylelint-config-standard`, and for `.scss`
  `stylelint-config-standard-scss` read with `postcss-scss` (see
  [Linter rules](#linter-rules)). Its `ignoreFiles` and `.stylelintignore`
  take nothing out. Every finding is an annotation at its line and column: an
  error fails the check, a warning fails nothing.

Stylelint and the packages the default extends are pinned in the register,
Stylelint's companions beside it, and `setup` installs nothing else. The tool
reads the repository's configuration and hands Stylelint a configuration
object, so Stylelint looks for none, and hands it each pinned package by its
place in the pinned install, so a package of the same name in the repository,
in a committed `node_modules` for one, is never loaded. A configuration that
would load anything (`extends`, `plugins`, `customSyntax`, `processors`, a
configuration in JavaScript) fails by name instead. `run` takes only the
pinned Stylelint, since it calls Stylelint's internals, and starts it on its
runtime, Node.js. Both parts run even when the other failed, so one run shows
every finding.

### `dockerfile`

The check `dockerfile` reads; it checks every `Dockerfile`, `Containerfile` and `.dockerfile` file of the unit with
dockerfmt 1.0.0 and Hadolint 2.15.1, the release binaries the register pins by
SHA-256, through `nebensound-repo run dockerfile`. Building the image, scanning
it and running it belong to the build.

- Formatted the way dockerfmt writes it (`dockerfmt --check`). dockerfmt has no
  configuration file, and `run` hands it no style flag: the repository's
  `.editorconfig` decides the indentation, tabs, the final newline and
  dockerfmt's own `space_redirects`. An instruction dockerfmt leaves as written
  because it cannot format it safely, which it only warns about, fails the
  check on its line: it was not checked. `# dockerfmt-ignore` on the line
  before an instruction leaves it as written on purpose. A setting of
  `.editorconfig` dockerfmt cannot use, for which it takes its default, is a
  warning.
- No Hadolint finding at or above the failure threshold, by default `info`. A
  finding below it, such as a style finding by default, is a warning and fails
  nothing. The pipeline has no Hadolint default (see
  [Linter rules](#linter-rules)). Hadolint's JSON report is read by the tool,
  and every finding becomes an annotation at its line and column.

Both parts run even when the other failed, so one run shows every finding.

### `html`

The check `html` reads; it checks every `.html` and `.htm` file of the unit through `nebensound-repo run html`. HTML that a
build generates is checked like written HTML once it is committed; the build
output of a run is not.

- Formatted the way Prettier writes it, run as in [`json`](#json).
- Every page carries a title (`page/title`), a description
  (`<meta name="description">`, `page/description`), exactly one `h1`
  (`page/one-h1`), and alternative text on every image (`page/image-alt`; an
  empty `alt=""` counts, for an image that only decorates). A page is a file
  that holds a doctype, or whose `<html>` root is written as a tag; any other
  HTML file, such as a fragment or header a generator includes, gets the other
  checks without these. The page rules are code of the tool
  ([`src/run/html/page.rs`](src/run/html/page.rs)): it parses each file with
  html5ever, by the HTML standard, as a browser does, and reads the rules off
  the document. No configuration of the repository and no comment in a page
  switches them off: only an `[[exclude]]` entry takes a page out. Each
  finding is an error at the line and column of the element it is about (the
  `<head>` for a missing title or description, the `<body>` for a missing
  `h1`), with the rule and what is missing.
- Every link into the repository leads to a file and an `id` that exist,
  lychee run as in [`markdown`](#markdown), with the same `lychee.toml` handling: a
  stylesheet or an image counts as much as an anchor. A link from the root of a
  site, such as `/style.css` or `/login`, is not checked, since where the site
  is served is not in the declaration; links to the outside are not checked in
  a pull request. lychee's report stands in the output, and every broken link
  in it is a finding on the page that holds it, at the line and column lychee
  names.

The check starts no linter for HTML: a configuration of html-validate in the
repository (`.htmlvalidate.*`, `.htmlvalidateignore`, `html-validate.config.*`)
is read by nothing, and phase 0 names it with the warning
[`unread-configuration`](docs/declaration.md#unread-configuration). A template
Prettier cannot read needs an `[[exclude]]` entry with its reason. Every part
runs even when one before it failed, so one run shows every finding.

### `json`

The check `json` reads; it checks every `.json`, `.jsonc` and `.geojson` file of the unit, every `composer.lock`,
`flake.lock` and `Pipfile.lock`, and every `.prettierrc.json5`, but no
`flows.json` and no `flows_<hostname>.json`, the flow files of Node-RED, which
are the check [`node-red`](#node-red)'s:

- `.json` and `.geojson` are strict JSON, exactly one value per file, except the
  four files of `.vscode` below. The tool judges it itself, with the JSON parser
  it links (`serde_json`), and names the line and column where a file stops being
  JSON. A byte order mark at the start is passed over.
- `.jsonc` is strict JSONC as [jsonc.org](https://jsonc.org) defines it: JSON
  plus comments, trailing commas allowed, exactly one value per file. The tool
  judges it with the JSONC parser it links (`jsonc-parser`), which refuses what
  JSON5 would add: unquoted keys, single quotes, missing commas, hexadecimal
  numbers, `NaN`, `Infinity`. It reports the first place a file breaks.
- `extensions.json`, `launch.json`, `settings.json` and `tasks.json` directly in
  a folder `.vscode`, at the root or below it, are JSONC as well: Visual Studio
  Code reads them with comments, and the files it and its extensions write carry
  comments. Every other `.json` file stays strict JSON, in `.vscode` too.
- `extensions.json` and `launch.json` in the `.vscode` of a unit with the build
  `platformio` have the layout PlatformIO writes, not Prettier's (see
  [below](#the-files-platformio-writes-for-visual-studio-code)).
- `.prettierrc.json5` is JSON5, judged with the same parser and the options
  the tool reads Prettier's configuration with: comments, unquoted keys, single
  quotes, trailing commas and the rest of what JSON5 adds, but no missing comma.
  Prettier formats it with its parser `json5`, which it guesses from the
  extension. At the root the tool reads the file as Prettier's configuration
  before it formats, so what it cannot read fails the check by name there too.
- `composer.lock`, `flake.lock` and `Pipfile.lock` are strict JSON like
  `.json`, but not format-checked: the tool that writes them
  decides their layout (Composer and pipenv indent with four spaces). Every file
  of the check whose name ends in `.lock` is such a lockfile, as the register
  gives `json` no other.
- Every file of the check but a lockfile and what PlatformIO writes is formatted
  the way Prettier writes it, with the
  options the tool reads from the repository's Prettier file and
  `.editorconfig` at the root and hands Prettier, which looks for no
  configuration and no ignore file itself (see
  [the configuration of a linter](docs/tool.md#prettier)). `requirePragma`,
  `checkIgnorePragma`, `rangeStart` and `rangeEnd` fail the check by name at
  any value but the one that changes nothing, since they would pass a whole
  file or a part of it unchecked; `parser` fails it by name where it names a
  parser only a plugin would bring.
- Every file holds at most 127 lists or objects inside one another. A file
  that opens a 128th inside them, an empty one as well, is one finding,
  `128 collections inside one another, and the tool reads at most 127`, at
  the line and column where it opens the 128th, and nothing of it is used.
  That is where `serde_json` refuses by default. The finding is for a file
  that is well-formed and too deep: a file the parser cannot read for
  another reason gets the parser's error instead, wherever in the file that
  error lies, also after the 128th. Only a JSONC or `.prettierrc.json5`
  file deeper than the JSONC parser's own limit, 512, gets this finding
  whatever follows, since the parser stops there. The check reads a strict JSON file without building its value, which
  `serde_json` does without its limit, so the tool counts the lists and
  objects of a file that parses itself, on its bytes; a JSONC or
  `.prettierrc.json5` file it counts on the tokens once the JSONC parser has
  read it or stopped at its own limit, 512. Every other reader of JSON in the
  tool holds the same limit: a linter's configuration, a schema and a file
  held against it.
- A file that names its schema by a string `$schema` at its top level matches
  that schema, as in [the schema a file names](#the-schema-a-file-names). A
  file whose `$schema` is the address of a JSON Schema draft is a schema
  itself and is held against that draft's meta-schema. A linter's
  configuration the tool reads, such as `.markdownlint.json`, is judged by its
  reader, and its `$schema` is passed over. The key is found however the text
  spells it, an escaped `\u0024schema` as well, and it stays part of the value
  that is held, as an editor holds it.

Every part runs even when one before it failed, so one run shows every finding.

#### The files PlatformIO writes for Visual Studio Code

PlatformIO writes two files into the `.vscode` beside `platformio.ini`:
`extensions.json` and `launch.json`. It writes them anew when it sets up the
project for the editor (`pio project init --ide vscode`) and when its extension
rebuilds the index of the code, which it does by itself after a change of
`platformio.ini`. A file formatted with Prettier would fail again after that. So
in a unit whose pipeline has the build `platformio`, the check holds these two to
the layout PlatformIO writes, and everywhere else to Prettier's. `settings.json`
and `tasks.json` PlatformIO never writes, so Prettier's layout holds for them in
such a unit too.

What PlatformIO does differently:

| Layout                | PlatformIO                                 | Prettier, without a configuration            |
| --------------------- | ------------------------------------------ | -------------------------------------------- |
| Indentation           | four spaces                                | two spaces                                   |
| A list                | every entry on a line of its own, even one | on one line where it fits                    |
| An object             | every entry on a line of its own           | on one line where it fits and was written so |
| A comment             | whole lines starting with `//`             | any, kept where it stands                    |
| A comment of your own | lost when PlatformIO writes the file anew  | kept                                         |

The check judges the layout alone: the finding names the first line that departs
from it. A comment that is not a whole line starting with `//` departs from it as
well, since PlatformIO writes none and cannot read the file with one: it drops
what the file held and starts from its default. The order of the entries is not
judged, although PlatformIO sorts the two lists of `extensions.json`.

The layout cannot be set. PlatformIO's templates fix it (seen in PlatformIO Core
5.2.5 to 6.2.0), and neither `platformio.ini`, `pio settings` nor the settings of
the extension hold an option for it. The extension's setting
`platformio-ide.autoRebuildAutocompleteIndex`, set to `false`, only stops the
rebuilding that starts by itself; the completion of code then stays behind until
someone rebuilds the index by hand, which writes the two files again.

### `markdown`

The check `markdown` reads; it checks every `.md` and `.markdown` file of the
unit:

- Formatted the way Prettier writes it, run as in [`json`](#json).
- No Markdownlint finding, with the repository's rules laid over the
  pipeline's default (see [Linter rules](#linter-rules)). markdownlint's library
  gets the files and the configuration the tool reads from one file at the
  root, and reads nothing else. Its `ignores`, `globs` and `gitignore` take
  nothing out. A file GitHub reads as a template is not held to MD041, the
  rule that a file starts with a top-level heading: its text becomes the body
  of a page whose title stands elsewhere, so it rightly starts with a
  second-level heading or plain text. Such a file is `pull_request_template.md`
  or a Markdown file directly in `PULL_REQUEST_TEMPLATE/` or `ISSUE_TEMPLATE/`,
  in `.github/`, at the root or in `docs/`, the names in any letter case. The
  tool lays `MD041: false` over the file's rules last, so no configuration
  takes it back, and `explain` names it for such a file.
- Every link into the repository leads to a file and a heading that exist
  (lychee, `--offline`). Links to the outside are not checked in a pull
  request: it should not turn red because someone else's server does not
  answer. Excluded addresses, accepted status codes and timeouts stay the
  repository's configuration, but lychee never reads it itself: the tool reads
  `lychee.toml` at the root key by key and writes the configuration lychee
  gets, carrying over the keys it knows as plain settings. A key that would
  make lychee start a command (`preprocess`), end or pass without checking
  (`dump`, `dump_inputs`, `generate`, `skip_missing`), send a link to an
  address the offline check does not check (`base_url`, `remap`), read or
  write another file (`cache`, `cookie_jar`, `exclude_file`, `files_from`,
  `glob_ignore_case`, `output`, `root_dir`) or ask a web archive (`suggest`)
  fails the check by name, and so does a key the tool does not know; the
  other parts of the check still run. The keys that choose which addresses
  are checked (`exclude`, `include`, `scheme`) are carried over as the
  repository's stated choice of what it leaves out, so they can still leave a
  link into the repository unchecked, as an `[[exclude]]` entry leaves a file
  out. The tool reads `.lycheeignore` at the root as well and adds its
  patterns to `exclude`; either file, where it is a symbolic link, fails the
  check by name. It starts lychee in a folder of its own, where it
  finds no `.lycheeignore` to read. It hands
  lychee every file as an absolute path and takes out itself what
  `exclude_path` matches, against the path from the root, as phase 0 matches
  it and holds it against the declaration, like every setting that takes
  files out (see [Exclusions](#exclusions)). A lychee table in `Cargo.toml`,
  `pyproject.toml` or `package.json` is not read. lychee's report stands in
  the output, and every broken link in it is a finding on the file that holds
  it, at the line and column lychee names.

### `node-red`

The check `node-red` reads; it checks every flow file of the unit, the file
Node-RED keeps its flows in: `flows.json`, the name the settings of a current
installation give it, and `flows_<hostname>.json`, the name Node-RED uses
without that setting, as in older installations. The tool reads the file itself
and starts no Node-RED. The register gives both names to this check, so the
check [`json`](#json) leaves them alone. A flow file passes when all of this holds:

- It is strict JSON and an array of nodes, each an object with an `id` and a
  `type`. No `id` stands twice.
- Every reference leads to a node of the file: the tab or subflow a node lies
  on, its group and the members of a group, the wires, the links between link
  nodes, and the nodes a catch, status or complete node watches. A subflow in
  use is defined in a flow file of the unit. Which property names a
  configuration node is up to the author of each node, so the check knows the
  usual names, such as `broker`, `server` and `tls`, and judges a value there
  only when it has the form of an `id`.
- No node carries a credential. Node-RED writes the credentials into a file of
  its own, and one in the flow file was put there by hand. The text `__PWRD__`,
  which the editor leaves in place of a global credential, is none.
- The file is formatted the way Node-RED writes it with its setting
  `flowFilePretty`, JSON with an indent of four spaces, so that a deploy on a
  device changes only the lines it is about. A line break at the end of the
  file passes, since editors add one.

`flows_cred.json` or `flows_<hostname>_cred.json`, the credentials file Node-RED
writes beside the flow file, is a finding wherever Git tracks it, encrypted or not. A password in the code
of a function node, or in a property its node does not treat as a credential,
is not found.

### The check `platformio`

The check `platformio` reads; it checks every `platformio.ini` of the unit, the
file that decides what the build [`platformio`](#platformio) compiles, with the
lint of PlatformIO itself, `platformio project config --lint`:

- Every error is a finding: a line that does not read, a section or an option
  that stands twice, a value PlatformIO does not take, a default environment
  that is not defined, a reference to a section that is not there.
- Every warning is one as well. PlatformIO passes over an option it does not
  know, so `lib_dep` in place of `lib_deps` leaves the libraries out without a
  word when it builds. It takes an option of the project's own whose name starts
  with `custom_` or `board_`.

The lint reads the configuration alone, with the files it names in
`extra_configs`: it fetches nothing and starts no script of the project. Whether
a board or a library exists shows when the firmware is built. A file of
`extra_configs` is covered by no check of its own, so an `[[exclude]]` with that
reason takes it out. A repository with a `platformio.ini` needs the check in the
unit that holds the file, whether it builds the firmware or not; the preset
`platformio-firmware` selects it.

### `python`

The check `python` executes, in a job of its own per unit; it checks one uv
project, the unit's path: its `pyproject.toml` lies there, and its `uv.lock`
there or at the root of the uv workspace above it. Its job sets up the
programs the register pins for the check and calls `nebensound-repo run
python`, which runs the steps below in this order, each in a group of the log
(see [the tool](docs/tool.md#the-python-check)). The
interpreter is the one `.python-version` names, at the unit or at that root,
installed by uv from its own downloads and never taken from the machine; like
the toolchain of the Rust check, it is no input. uv, Ruff, Pyright and
coverage.py are the programs [the register](docs/register.md#programs) pins,
each by its version and digests, and nowhere else; coverage.py is laid over the
project's environment as the wheel the register pins, which the tool fetches
and holds to its digest. pytest and its plugins are the project's own, from its
lockfile, since they import its code. coverage.py runs on Python 3.11 or later,
so the project's interpreter has to be one.

- The project installs as its `uv.lock` pins it (`uv sync --locked`), with its
  default dependency groups. A missing `pyproject.toml`, `uv.lock` or
  `.python-version` fails by name.
- Formatted the way Ruff writes it (`ruff format --check`).
- No Ruff finding, with the repository's configuration laid over the
  pipeline's default (see [Linter rules](#linter-rules)).
- No Pyright error in strict mode, with the repository's configuration laid
  over it (see [Linter rules](#linter-rules)). Pyright is handed every file of
  the list by name, and leaves out one in a folder whose name starts with a dot
  all the same, without a word: the check compares how many files Pyright
  analysed with how many it handed over, and names each one Pyright left out.
- The tests pass: the project's pytest, run by coverage.py. Each failed test is
  an annotation on its file and line, and a project without pytest fails by
  name.
- Every line and every branch is covered, of every Python file of the list,
  tests and scripts included and stubs (`.pyi`) not. A file coverage.py never
  saw, which no test imports, counts as not covered at all; one without a
  statement has nothing to cover. The repository's `# pragma: no cover` and
  `exclude_also` stay its choice, like `#[coverage(off)]`; its `fail_under`
  decides nothing.
- The wheel builds (`uv build --wheel`) and installs into a clean environment of
  the same interpreter, with the project's locked runtime dependencies
  (`uv export --frozen --no-default-groups`, no dependency group); there every
  command of `[project.scripts]` answers `--help` within 60 seconds, and every
  package and module at the top of the wheel imports, each with nothing on its
  standard input. A project without a `[build-system]`, or with
  `tool.uv.package = false`, fails: every Python unit is an installable
  package. No version is stored in the tree, so the wheel gets the placeholder
  version `0.0.0` for this step alone, and `pyproject.toml` is put back as
  committed afterwards. The wheel is never handed on. The build backend
  `[build-system]` names is installed from the package index, as its
  `requires` asks for it, without a lock: `uv.lock` pins no build dependency.

A file an `[[exclude]]` entry takes out is handed to no tool: Ruff and Pyright
get the list, pytest does not collect such a file, and coverage does not judge
it. An entry that takes out the unit's whole folder leaves nothing to check.
Ruff runs with `--no-force-exclude`, so its `exclude` takes no listed file out;
Pyright's `ignore` and `exclude` are set aside; coverage.py's `omit` counts for
nothing, since a file it leaves out counts as not covered.

Every step runs even when one before it failed, so one run shows every finding;
a step that needs the installed project is left out when installing it failed.
uv's cache, the interpreter and the project's environment lie in the tool's
folder in the temporary directory, which it removes again, and Ruff, pytest and
Python write no cache and no bytecode into the checkout.

### `rust`

The check `rust` executes, in a job of its own per unit; it checks one Cargo
workspace, the unit's path. Its job sets up cargo-deny and cargo-llvm-cov as
the register pins them and calls `nebensound-repo run rust`, which runs the steps below in this
order, each in a group of the log, and names each one that fails (see
[the tool](docs/tool.md#the-rust-check)). Every step runs even when one before it
failed, so one run shows every finding; only without the toolchain of the
workspace or its packages does the check end early, and the coverage is left out
when its tools are missing. The toolchain is
the one the workspace pins in its `rust-toolchain.toml`; the oldest supported
version is the `rust-version` its packages claim; coverage is measured on the
nightly toolchain [the register](docs/register.md#checks) pins for the check.
The tool installs all three through rustup. None is an input, so no repository
can tell the check to look away:

- Formatted the way `cargo fmt` writes it: every member, and every path
  dependency that is no member, as `cargo fmt --all` reaches it. Such a
  dependency is formatted only; the steps below never reached it.
- No attribute and no configuration of Clippy lowers the lints for `todo!`,
  `unimplemented!` and `dbg!`, except `#[expect(…, reason = "…")]` on the one
  item it exempts (see
  [the tool](docs/tool.md#todo-unimplemented-and-dbg)).
- The dependencies hold to the policy of
  [the defaults](docs/register.md#rust-dependency-policy), with all features
  (`cargo-deny`): every package comes from crates.io, none by git and none by
  path from outside the repository; every package stands under a licence the
  policy allows for the repository's audience, the repository's own
  unpublished packages aside; no package
  carries a known vulnerability or is yanked, and an unmaintained or unsound
  one is a warning. A repository cannot change the policy. It adds exceptions
  only, each with a reason, in `rust-dependencies.toml` at its root: an
  advisory it ignores, a package whose licence it excepts or clarifies. The
  tool reads that file and writes the configuration cargo-deny gets; a file
  cargo-deny would read by itself, such as `deny.toml` or
  `deny.exceptions.toml`, fails the check (see
  [the tool](docs/tool.md#dependencies)). The advisory database is fetched in
  every run, so a pull request can fail for an advisory published since its
  last run.
- Clippy without a warning, with all features and with no default features,
  and without a call of `todo!`, `unimplemented!` or `dbg!`, tests included.
- Tests pass with all features and with no default features.
- Documentation builds without a warning.
- A release build succeeds.
- The workspace builds with the oldest `rust-version` any package claims.
- Regions, lines and functions are 100% covered (`cargo-llvm-cov`, on the
  pinned nightly toolchain, where `#[coverage(off)]` takes effect).
- Every published package builds and passes its tests from its own packaged
  contents, outside the source tree. The versions are written first, as
  [the version writer `cargo`](#the-version-writer-cargo) writes them, from the
  history of the run's
  checkout, which the job of the check holds whole, for the pull request the
  run names, and every manifest and lockfile is put back as it is committed when
  the step ends: a package without a version is not published, so only a unit with a
  version is verified here, on a pull request with the version its merge would
  get. The writing starts from the units of the workspace alone, as Cargo
  finds it, and follows their path dependencies wherever they lie, so what
  another workspace of the repository needs cannot fail this one, also a
  workspace of its own in a folder below it. The packages are packaged in one
  call, with each of them in place of crates.io from its folder, and each is
  tested with the packages of its siblings in place of crates.io: a version
  just written is on no registry yet, and a crate of the same name on
  crates.io must not stand in for it. A local package they depend on that is
  not packaged with them, a path dependency that is no member or a member an
  `[[exclude]]` entry takes out, is put in place of crates.io from its folder.

Rust code is excluded by the package, never by the file. Phase 0 fails on an
`[[exclude]]` entry that takes a `.rs` file out of a package without taking out
the folder that holds its `Cargo.toml` (`partial-package-exclusion`), and names
the language's own means instead: `#[rustfmt::skip]`, `#[coverage(off)]` with a
justification, `#[allow(...)]`. A package excluded as a whole, code of others
such as a vendored copy, is out of every step: not formatted, not
linted, not tested, not documented, not counted for coverage, and its
`rust-version` and `publish` play no part. It is only compiled where another
package depends on it, and rustc still prints its own warnings for it then,
which fail nothing. That holds for a workspace member and for a path dependency
outside the workspace alike: Clippy runs with `--no-deps`, since it would
otherwise lint a member it compiles as a dependency of another one, and it never
lints a path dependency that is no member. Every excluded package is named in
the summary of the run with its reason, as a notice. Each package is judged on
its own: one that lies inside an excluded package and that the declaration
keeps in with an `[[include]]` is checked in every step, coverage included.

### `shell`

The check `shell` reads; it checks every `.sh` and `.bash` file of the unit
with ShellCheck 0.12.0 and shfmt 3.15.0, the release binaries the register
pins by SHA-256, through `nebensound-repo run shell`. No script runs. A script
without one of the two extensions, such as one that carries only a shebang,
is not covered, and the `run:` scripts of a workflow belong to
[`yaml`](#yaml).

- Formatted the way shfmt writes it (`shfmt --list`), with the one style of
  the pipeline: indented by two spaces, as the pipeline's own `.editorconfig`
  has it, and shfmt's defaults beyond that. The style is handed over as a
  flag, and with a flag of its style shfmt reads no `.editorconfig`, so the
  repository's does not change it. shfmt picks the dialect from the shebang
  and the extension. A script it cannot parse is a finding at the line and
  column it names.
- No ShellCheck finding, whatever its level: `error`, `warning`, `info` and
  `style` each fail the check, as an annotation at the line and column with
  the code, such as `SC2086 (info): …`. ShellCheck runs with `--norc`, so a
  `.shellcheckrc` in the repository, above it or in a user's home folder is
  not read, and without every `SHELLCHECK_*` variable of the computer, so
  `SHELLCHECK_OPTS` is not read either. Every script of the unit is handed to
  the same call, so ShellCheck follows a `source` to another script the check
  covers and to no other file: a `source` it does not follow, such as one of
  a file outside the unit or one an `[[exclude]]` entry takes out, is its own
  finding, `SC1091`. Where the path of a `source` is worked out when the
  script runs, `# shellcheck source=<path> # <reason>` on the line before it
  names the file, from the repository root.
- A script tells ShellCheck something about itself only with ShellCheck's own
  directive, and every directive gives its reason behind a second `#` on the
  same line, whatever its kind: `disable=`, which says that a check does not
  hold at a place, `source=` and `source-path=`, which say where a sourced
  file lies or, as `source=/dev/null`, that it is not followed, `shell=` and
  `enable=` alike. This is how a script departs from a rule of ShellCheck, as
  every [exception](docs/declaration.md#exceptions) gives its reason:

  ```sh
  # shellcheck disable=SC2086 # the flags are meant to split into words
  exec tool $flags "$@"
  ```

  A directive without a reason is a finding at its line and column. Whether
  the reason is a good one is judged in review. ShellCheck honours a directive
  on a line of its own and behind `then`, `do`, `{`, `(`, `$(` or `;` on the
  same line, so the tool reads one at every `#` of a line; it does not parse
  the shell, so a line of a here-document or of a string that reads like a
  directive needs a reason as well.

- Every script is UTF-8. One that is not is a finding at it and is handed to
  neither program: shfmt refuses it, and ShellCheck would read it without a
  word.

Every part runs even when another failed, so one run shows every finding.

### `toml`

The check `toml` reads; it checks every `.toml` file and every `Pipfile` of the unit, and `Cargo.lock`, `uv.lock`,
`poetry.lock` and `pdm.lock`, with Taplo 0.10.0, the release binary the register
pins by SHA-256:

- Taplo reads each file from standard input. Given a path, it silently skips
  every `.lock` file and every `Pipfile` (all of them are fed through standard
  input all the same) and every file the `include` or `exclude` of the
  repository's `taplo.toml` leaves out, and reports success.
- `.toml` files are formatted the way Taplo writes them, with the repository's
  `taplo.toml`, and so is `Pipfile`, TOML without an extension that the register
  gives `toml` by name. Since `taplo format Pipfile` skips the file, a
  `Pipfile` is formatted by hand through standard input,
  `taplo format --stdin-filepath Pipfile - < Pipfile > Pipfile.new`, then moved
  over the original; or the `include` of `taplo.toml` names `**/Pipfile` beside
  `**/*.toml`. Lockfiles are not format-checked: the tool that writes them
  (Cargo, uv, Poetry, PDM) decides their layout. Every file of the check whose
  name ends in `.lock` is such a lockfile, as the register gives `toml` no
  other.
- Every file passes `taplo lint`, run without the repository's configuration so
  that it cannot switch the schema validation off.
- Schemas are assigned by the tool, so far to `Cargo.toml` by file name and
  to `.nebensound/repo.toml` by path (below). The schemas for `Cargo.toml` are
  copies of SchemaStore's schemas that the tool compiles in from
  `schemas/`, where they lie with their licence notice
  (see [their README](schemas/README.md)), so the check
  makes no request to SchemaStore. Apart from the declaration, a
  file whose leading comments hold its own `#:schema` directive with an
  absolute URL keeps that schema. A schema that cannot be read fails the check
  instead of being skipped.
- `.nebensound/repo.toml` is always checked against the schema of the
  declaration the tool compiles in, the one of the same pipeline version as
  phase 0, directive or not. `nebensound-repo schema` derives it from
  the types phase 0 reads the file with, so an unknown key fails with its line
  and column. The schema is looser than phase 0, never stricter.

The schema of the declaration on `main` has a public address, for editors:

```text
https://raw.githubusercontent.com/Nebensound/pipeline/main/schemas/nebensound-declaration.json
```

An editor that reads Taplo's directive finds it through this line before the
first key or table of `.nebensound/repo.toml`:

```toml
#:schema https://raw.githubusercontent.com/Nebensound/pipeline/main/schemas/nebensound-declaration.json
```

### `typst`

The check `typst` reads; it checks every `.typ` file of the unit with the
Typst compiler 0.15.1 and typstyle 0.15.4, the formatter the common editor
tooling for Typst builds on, the release binaries the register pins by
SHA-256, through `nebensound-repo run typst`. Building the document and
attaching it to a release is [the build `typst`](#the-build-typst).

- Formatted the way typstyle writes it (`typstyle --check`), with its own
  defaults: typstyle reads no configuration file, so its style is the one of
  the pinned version. Nothing is rewritten; `typstyle --inplace` formats a
  document. A `// @typstyle off` comment leaves the part that follows it as
  written, as `# dockerfmt-ignore` does for an instruction. A document
  typstyle cannot parse is a finding at it; the compiler says where it is
  broken.
- Every document compiles on its own, with the unit's folder as the root, so
  that it reads no file outside the unit, even one that lies elsewhere in the
  repository: a path that leaves the folder is Typst's error. What it writes
  goes into a folder outside the repository that is thrown away. A part that
  only works inside another document and does not compile on its own is not
  supported.
- Every diagnostic of Typst fails the check, a warning as an error does, as an
  annotation at the file, line and column it names; a diagnostic in a part
  that several documents include is reported once.
- Fonts are the same on every computer: Typst gets the fonts it carries itself
  (Libertinus Serif, New Computer Modern, New Computer Modern Math and DejaVu
  Sans Mono) and copies of the font files Git tracks in the unit (`.ttf`,
  `.otf`, `.ttc` and `.otc`), and none of the computer's. A font a document
  names and Typst does not find is Typst's warning, `unknown font family`, and
  so a finding: commit the font file to the unit, under a licence that allows
  it. A font file the tool does not read, such as one behind a link, is left
  out with a line in the log.
- Nothing is fetched. Typst fetches a package from `@preview` from the
  network, and offers no flag against it, so it runs behind a proxy of the
  tool's own on the loopback address, which refuses every request before it
  leaves the computer; with a proxy set, Typst asks the proxy for the
  connection and does not even look the address up. A document that imports a
  package fails with Typst's error at the import and a finding of the tool that
  names the address Typst asked for, whether the document names the package or
  works its name out while it is compiled. Typst gets an empty folder of local
  packages and an empty cache, so that no package of the computer resolves an
  import either.
- Neither program takes configuration from the repository or the computer.
  Each runs with fixed flags; Typst without any `TYPST_*` variable, without
  `SOURCE_DATE_EPOCH` and without any proxy setting of the computer
  (`no_proxy` included), typstyle without `CLICOLOR` and `CLICOLOR_FORCE`.
  Neither looks for a file of its own: Typst reads a `typst.toml` only in a
  package, and typstyle reads `.gitignore` and `.ignore` only when it walks a
  folder itself, and is handed every file by name.
- Every document is UTF-8. One that is not is a finding at it and is handed to
  neither program.
- What a document can do. Typst's language is a programming language: the
  compiler interprets the document, and a WebAssembly plugin the document
  loads from the repository (`plugin("…")`), inside its own sandbox, and no
  flag of the pinned version turns plugins off. Compiled this way, a document
  can read every file below its root, tracked or not, for the root unit the
  folder `.git` included, and what it reads it can print into the log and the
  annotations. It writes nothing but the one output, outside the repository,
  reaches no network and starts no program. The job that compiles it,
  `Check files`, holds a token that only reads and no secret, and its checkout
  keeps no credentials. Neither the time nor the memory a document takes is
  limited yet ([#333](https://github.com/Nebensound/pipeline/issues/333),
  [#342](https://github.com/Nebensound/pipeline/issues/342)).

Every part runs even when another failed, so one run shows every finding.

### `yaml`

The check `yaml` reads; it checks every `.yml` and `.yaml` file of the unit,
and every `.prettierrc` and `.stylelintrc`: the tool reads a configuration
without an extension as YAML, which holds JSON as well, and Prettier guesses its
parser `yaml` from both names. A `.prettierrc` written as JSON the way
Prettier's parser `json` writes it, an object over several lines with two
spaces, passes unchanged; a tab or an object squeezed onto one line without
spaces is reported as unformatted. The YAML parser reads every document of a
file, while the tool reads such a configuration only when it holds one: a
`.prettierrc` of several documents at the root fails this check all the same,
since the tool reads Prettier's configuration before it formats, while a
`.stylelintrc` of several documents fails only in the check `css`, which reads
it. Elsewhere than at the root either file is not read at all, and phase 0
names it ([`unread-configuration`](docs/declaration.md#unread-configuration)).

- Formatted the way Prettier writes it, run as in [`json`](#json).
- Valid YAML, judged by the tool with the YAML parser it links (`yaml-rust2`):
  the first error that stops the parser, such as a syntax error or an alias
  that names no anchor declared before it in its document, and every key that
  a mapping holds twice, each at its line and column. Keys are compared by
  their text, so `1` and `"1"` are the same key; the merge key `<<` may stand
  more than once. The pipeline reads no configuration of yamllint any more:
  phase 0 names a `.yamllint`, `.yamllint.yaml` or `.yamllint.yml` at the root
  as unread (see
  [`unread-configuration`](docs/declaration.md#unread-configuration)).
- Every file holds at most 127 collections inside one another, as in
  [`json`](#json): a file that opens a 128th inside them is the same one
  finding, at the line and column where it opens it. The tool counts while
  it reads, so a file broken before its 128th collection gets the parser's
  error, and one broken only after it gets this finding. Block and flow
  collections count alike, and
  so does the value an alias stands for, with as many collections as the
  node its anchor names, at the place of the alias. The tool counts them on
  the parser's events before it builds a value of the file, so neither
  building the value, nor walking it, nor freeing it can run out of stack.
  Every other reader of YAML in the tool holds the same limit: the
  Dependabot configuration and a linter's configuration.
- The aliases of a file expand to at most 100000 values and 1000000 bytes of
  scalar text in total, counted in the same pass: each scalar, list and
  mapping counts as one value and its text as bytes, and an alias counts what
  the node its anchor names holds, the aliases inside that node with what they
  expand to. A file whose aliases expand to more, such as one of a few lines
  whose anchors hold aliases of the anchors before them, or one long scalar
  named by many aliases, is one finding at the alias that passes the bound:
  `aliases expand to more than 100000 values, which the tool does not read; write the values out instead of using aliases.`
  or
  `aliases expand to more than 1000000 bytes of text, which the tool does not read; write the values out instead of using aliases.`
  The aliases of every document of a file count together, and the value an
  anchor names counts nothing itself. Every other reader of YAML in the tool
  holds the same bounds
  ([the configuration of a linter](docs/tool.md#the-configuration-of-a-linter)).
- Every workflow directly under `.github/workflows` passes actionlint, with
  ShellCheck reading every `run:` script and pyflakes every Python one where
  they are on the search path, as ShellCheck is on GitHub's Linux runners; the
  output says whether each was found. actionlint 1.7.12 does not know `$/`
  yet and reports every such call as invalid; `run` drops exactly these two
  messages, and only for a `uses:` that begins with `$/`. Nor does it know
  the key `queue` of a `concurrency` section, which GitHub documents; `run`
  drops the message about that one key, and every other unknown key of the
  section is still a finding. Nor does it know the properties
  `job.workflow_sha` and `job.workflow_repository`, which GitHub documents;
  `run` drops the message about those two, and every other unknown property
  of `job` is still a finding.
- `.github/dependabot.yml` matches the Dependabot schema, which the tool
  compiles in ([`schemas/dependabot-2.0.json`](schemas/dependabot-2.0.json),
  from SchemaStore) and validates against itself, without a request. Merge keys
  `<<` are applied first, as YAML 1.1 defines them, so a mapping brought in
  with `<<` counts as part of the mapping that merges it. An unknown
  key fails the check with the file, the path of the key and its line and
  column named, instead of surfacing only after the merge. The Dependabot
  configuration is held against this schema whatever schema it names itself,
  with its first document, the same way as every other file is held against
  the schema it names.
- Every other file that names its schema by the comment
  `# yaml-language-server: $schema=<reference>`, among the comment lines
  before its first key, matches that schema, as in
  [the schema a file names](#the-schema-a-file-names). Each document of the
  file is held against it, with merge keys `<<` applied as for the Dependabot
  configuration; a finding about a document of several names it, such as
  `document 2, $.name: …`. A document marker `---`, also with a comment behind
  it, and directives such as
  `%YAML 1.2` before the comment are passed over, and so are a byte order mark
  and line ends written as CRLF. A linter's configuration the tool reads, such as
  `.markdownlint.yaml` or `.prettierrc`, is judged by its reader, and its
  comment is passed over.

### The schema a file names

The checks `yaml` and `json` hold a file that names its schema against it,
with one resolver, which the tool links (`jsonschema`); a file that names none
is checked as before. A YAML file names its schema the way an editor reads it,
by the comment `# yaml-language-server: $schema=<reference>`; a JSON file by
its key `$schema`. So a repository writes no mapping anywhere, and the editor
reads the same line as the check. The reference resolves without the network,
and so does every `$ref` in the schema:

- A relative path is the file at that path, seen from the file that names it;
  a `$ref` inside a schema is seen from the schema file it stands in. A path
  that leaves the repository, in whatever spelling (`..`, an encoded
  `..%2F`, an absolute path, a `file:` address), is a finding decided from the
  path alone: nothing outside the repository is touched, not even to see
  whether it exists. A schema is a file Git tracks: a path that is none, such
  as a file under `.git` or one a step of the job left behind, is a finding
  and is not opened.
- Links are not followed. A reference whose path is a symbolic link or goes
  through one is a finding that says so, inside the repository or out of it,
  and a `.json` file that is a link is no source of a `$id`. A file that is
  itself a link, or lies behind one, is not read by the check at all (see
  [The checks](#the-checks)), so it is not held against a schema either; what
  it points to is held under its own path, where that is a file of the
  repository.
- A URL is the `.json` file of the repository that carries it as the `$id` at
  its top level, or the meta-schema of a JSON Schema draft the tool carries
  (draft 4, 6, 7, 2019-09 and 2020-12). The `.json` files of the repository
  are read for their `$id` once per run of a check, and only those whose text
  holds `"$schema"`, `"$id"` or a `\u` escape are parsed for it, so a large
  lockfile costs nothing more. When two files carry the `$id` a file names,
  that file gets a finding that names both; two files with one `$id` that
  nothing names are no finding. A `file:` address is a path, as above, and
  never looked up among the `$id`s.
- A URL nothing resolves is not fetched. The file gets a warning that it was
  not held against that schema, and no other finding; a copy of the schema in
  the repository, a `.json` file with that `$id`, holds the file against it.

The schema's draft is the one its `$schema` names, and draft 2020-12 for a
schema without one; patterns are ECMA-262 regular expressions, lookahead
included. What fails the check, each finding on the file that names the schema:
a schema file that is missing, unreadable or no usable JSON Schema; a `$ref`
that resolves to nothing, a URL nothing resolves among them; a reference to a
part of a schema file (`#/…`), since a file names a whole one; a number the
tool cannot carry, at its place, since the file is never held with another
value in its stead; and a value that breaks the schema, named by its JSON path
with the validator's message, at its line and column where the parser marks
the value, an empty list or mapping included. A whole number, written without
fraction and exponent, is carried exactly as a 64-bit integer, in YAML as in
JSON, and one outside that range is a finding; a number written with a
fraction or an exponent is a floating-point number, as every reader of JSON
takes it, and a finding only where it is not finite. The place of a value is
found by its exact path, so a key with a dot in its name is not taken for a
nested one. A value a merge key brings in or an alias stands for
has no place of its own and is named by its path alone. A pattern the engine
gives up on, after 1,000,000 steps of backtracking for one value, is a finding
that names the pattern and where it stands, not a run that hangs, also when
it stands in a schema reached through a `$ref`. The work of the check grows
with the size of the files and not faster: a schema many files name is
prepared once per run of a check.

`.github/dependabot.yml` is held against the Dependabot schema and
`.nebensound/repo.toml` against the declaration's, whatever the file names. An
`[[exclude]]` entry takes a file out of being checked, not out of being read:
an excluded file is not held against anything, and it can still be the schema
another file names, by its path or by its `$id`.

A file that names no schema can be held against one all the same: a
`[[schema]]` entry of the declaration assigns a schema file to a file or to
every file of a folder (see [the declaration](docs/declaration.md#schema)).
Such a file is held against it with the same resolver, and also when it names
a schema of its own; a schema reached twice, named and assigned, is held once.
Where a file is held against more than one schema, each finding starts with
the schema it comes from, `against schemas/rule.json, which the declaration
assigns: $.name: …` or `against its schema ../schemas/level.json: …`; a file
held against the schema it names alone keeps the wording above. A draft's
meta-schema the tool carries is always that one, whatever file of the
repository carries its address as its `$id`. A JSON
file an entry covers is parsed for it whatever its text holds. The Dependabot
configuration under either of its names, the declaration and a linter's
configuration keep the schema or the reader they have, whatever an entry for
their folder assigns.

### Linter rules

Markdownlint and Stylelint run with a default of the pipeline:
[`rules/markdownlint.jsonc`](rules/markdownlint.jsonc)
(`MD013` off, since Prettier does not wrap prose) and
[`rules/stylelint.yaml`](rules/stylelint.yaml)
(`stylelint-config-standard`, for `.scss` `stylelint-config-standard-scss`).
`run` hands each linter the default
compiled into the tool of the pipeline version that runs. A repository's own
configuration is laid over that default rule by rule: its file names only the
rules it wants different, every rule it does not name keeps the default's value,
and a later change of the default reaches it without a change of its own.
`nebensound-repo check` shows, per check, every rule the repository sets and how
it stands to the default (see
[the tool](docs/tool.md#the-rules)).

A repository whose pull request template begins on a second-level heading
needs one Markdownlint rule changed, for that folder only. Instead of an inline
`<!-- markdownlint-disable-file MD041 -->` in the template, the one file of its
Markdownlint configuration at the root, `.markdownlint-cli2.jsonc`, holds the one
rule for the folder, as a pattern:

```jsonc
{
  "overrides": [
    {
      "filter": [".github/**"],
      "combine": "merge",
      "config": {
        "MD041": false,
      },
    },
  ],
}
```

`MD013` stays off there and everywhere else, as the default has it. Where the
rule is to hold in the whole repository, it stands under `config` in the same
file. markdownlint never looks for its configuration: the tool reads the first
of `.markdownlint-cli2.jsonc`, `.markdownlint-cli2.yaml`, `.markdownlint.jsonc`,
`.markdownlint.json`, `.markdownlint.yaml` and `.markdownlint.yml` at the root,
as data, and hands markdownlint the rules of each file. Another of them at the
root, one in a folder below it and one written in JavaScript are not read, and
fail phase 0 (`unread-configuration`) and the check, unless an `[[exclude]]`
entry takes them out. A key the tool does not know or one that names code or
another file, such as `customRules` or `extends`, fails the check (see
[the configuration of a linter](docs/tool.md#the-configuration-of-a-linter)).
A file may also switch a rule of the default off or loosen it; the rules report
shows every difference. markdownlint, Prettier, Stylelint and clang-format
are under this rule, beside lychee, whose `lychee.toml` the tool reads key by
key; clang-format's `.clang-format` follows in [`cpp`](#cpp). The tool
reads Prettier's options from Prettier's one file and `.editorconfig` at the
root and hands them over as flags (see [the tool](docs/tool.md#prettier));
Stylelint follows below. The other linters still find and read the
repository's configuration themselves, or follow a file it names: Hadolint,
actionlint, the Dockerfile formatter, Ruff, Taplo's
formatter and Pyright (see
[what does not hold yet](docs/principles.md#what-does-not-hold-yet)).
ShellCheck and shfmt read no configuration at all (see [`shell`](#shell)), and
neither do Typst and typstyle (see [`typst`](#typst)).

Stylelint never looks for its configuration either: the tool reads the first
of `.stylelintrc`, `.stylelintrc.json`, `.stylelintrc.yaml` and
`.stylelintrc.yml` at the root, as data, and hands Stylelint the rules of each
stylesheet. It carries over `rules`, `overrides` entries that hold `files` and
`rules`, their patterns counted from the root, and options that are data, such
as `reportNeedlessDisables`; every rule is one of the pinned Stylelint or of
its plugin for SCSS, whose rules count for the `.scss` files only. Another of
the files at the root, one in a folder below it (`.config` too), one written in
JavaScript and the `stylelint` key of a `package.json` are not read and are
named, and every key that names a module or another file (`extends`,
`plugins`, `customSyntax`, `processors`, `referenceFiles`, `formatter`),
`fix` and `quiet` at any value but `false`, `defaultSeverity: warning` and
every key the tool does not know fail the check by name (see
[the tool](docs/tool.md#stylelint)). The HTML check runs no linter with rules
of its own: its page rules are code of the tool and cannot be switched off.

Ruff runs with a default of the pipeline as well:
[`rules/ruff.toml`](rules/ruff.toml),
every rule (`ALL`) less the ones Ruff names as conflicting with its formatter,
one of each of two pairs of docstring rules that contradict each other, the
copyright notice in every file (`CPY001`), since the licence stands in the
`LICENSE` every repository holds, and `S101` in tests, since pytest asserts
with `assert`. The repository's own
configuration is the one Ruff finds for the unit: `.ruff.toml`, `ruff.toml` or
the `[tool.ruff]` table of a `pyproject.toml`, in the unit's folder or the
nearest one above it. The Python check lays it over the default the way Ruff
lays a configuration over the one its `extend` names: its `ignore`,
`extend-select` and `extend-per-file-ignores` change single rules and keep the
rest of the default, its `select` and `per-file-ignores` start over, and every
other setting it names wins. What its own `extend` names comes along, over the
default as well. A rule switched off for one line (`# noqa: <code>`) or one
file (`# ruff: noqa: <code>`) stays the repository's choice.
`nebensound-repo check` shows every rule and prefix the repository's
configuration and the files its `extend` names switch on or off, as each file
writes it, against the same entry of the default, and for an
`extend-select` entry the entries of the default's `ignore` it switches back
on (see [the tool](docs/tool.md#the-rules)).

Pyright runs in strict mode, with the repository's configuration laid over it:
the one Pyright finds for the unit, `pyrightconfig.json` or the
`[tool.pyright]` table of a `pyproject.toml`. Its rule severities, Python
version and platform, execution environments and stub paths stay the
repository's choice, and so does `# pyright: reportX=false` in a file. A lower
mode is a finding, as `typeCheckingMode` in the configuration and as
`# pyright: basic` or `# pyright: standard` in a file; strict mode holds all
the same. A `# type: ignore` without rules before a file's first statement,
which takes the whole file out of Pyright, is a finding as well; on a line of
its own it stays the repository's choice.

Hadolint runs without a default of the pipeline: its own rules contradict no
other tool of the pipeline, so there is nothing to lay beneath them, and
`nebensound-repo check` reports nothing for it. `nebensound-repo run dockerfile`
hands it the repository's `.hadolint.yaml` or `.hadolint.yml` at the root, and
without one an empty configuration, so that no configuration in a user's home
folder counts. One that is a symbolic link fails the check by name.
`ignored`, `override`, the trusted registries, the label schema, a failure
threshold and the inline and global ignore pragmas stay the repository's rule
configuration. What would pass every finding is set aside: `no-fail`, a
`failure-threshold` of `none` or `ignore` (Hadolint's default, `info`, holds
then), and every `HADOLINT_*` variable. A configuration Hadolint cannot read
fails the check, where Hadolint itself would run without it.

Settings that take whole files out stay what they are: set aside by the check
and held against the declaration by phase 0 (see [Exclusions](#exclusions)).

### Exclusions

`.nebensound/repo.toml` is the only place where a repository takes a file out
of a check, with an `[[exclude]]` entry and its reason. `nebensound-repo tree`
shows such a file as excluded, with the reason. Rust code is excluded only as a
whole package (see [`rust`](#rust)).

No check lets a tool's own way of leaving files out take a file out: an ignore
file needs no reason and can turn a check green that checked nothing.
`.gitignore` takes nothing out either. The checks read none of these settings,
except lychee's `exclude_path`, which `markdown` and `html` apply
from the `lychee.toml` they read, and rustfmt's `ignore`, which comes
along with the repository's rustfmt configuration and takes effect on a nightly
toolchain, and Ruff's `# ruff: noqa`, which a Python file holds itself.
Settings in a tool's configuration that pass a whole file unchecked are set
aside on the command line: rustfmt's `disable_all_formatting`, and Prettier's
`requirePragma`, `checkIgnorePragma`, `rangeStart` and `rangeEnd`, which the
tool also fails by name in the configuration it reads at any value but the one
that changes nothing;
the Python check runs Pyright without its `ignore` and `exclude` and Ruff with
`--no-force-exclude`, and judges coverage itself, so that coverage.py's `omit`
takes nothing out. Run by
hand, the tools read all of them, so phase 0
holds them against the declaration and fails on every file one of them takes
out that no `[[exclude]]` entry takes out (`unexcused-ignore`). For lychee,
that also keeps `exclude_path` from taking a file out in the check: phase 0
matches it against the path from the root, such as `docs/a.md`, as the check
does. A setting that takes out less is fine. Phase 0 reads:

| Tool              | Setting                                                                                                  |
| ----------------- | -------------------------------------------------------------------------------------------------------- |
| Prettier          | `.prettierignore` at the root                                                                            |
| Taplo             | `include` and `exclude` in `.taplo.toml` or `taplo.toml` at the root                                     |
| markdownlint-cli2 | `ignores` in `.markdownlint-cli2.jsonc` or `.markdownlint-cli2.yaml`, in every folder                    |
| lychee            | `exclude_path` in `lychee.toml` at the root                                                              |
| Pyright           | `include`, `ignore`, `exclude` in `pyrightconfig.json` or `[tool.pyright]`, in every folder              |
| coverage.py       | `omit` in `.coveragerc`, `.coveragerc.toml`, `setup.cfg`, `tox.ini` or `pyproject.toml`, in every folder |
| Ruff              | `# ruff: noqa` or `# flake8: noqa` without rule codes, in the Python file itself                         |
| Ruff              | `exclude`, `extend-exclude` in `.ruff.toml`, `ruff.toml` or `[tool.ruff]`, in every folder               |
| Ruff              | `include`, `lint.exclude`, `format.exclude` in the configuration that governs a file                     |
| rustfmt           | `ignore` in `.rustfmt.toml` or `rustfmt.toml`, in every folder                                           |
| Stylelint         | `.stylelintignore` at the root; `ignoreFiles` in the configuration of every folder                       |

Only the files the tool reads in a check count: a `.prettierignore` that takes
out a Rust file takes out nothing Prettier would have looked at. Taplo's
`include` counts only against `.toml` files, the ones Taplo reads without it; a
`Pipfile` or a lockfile of the `toml` check (`Cargo.lock`, `uv.lock`,
`poetry.lock`, `pdm.lock`) is taken out of Taplo only by `exclude`. A setting
that takes out nothing but lockfiles the register names, such as a
`.prettierignore` naming `composer.lock` or an `exclude` naming `Cargo.lock`,
takes nothing out of a check: no check hands a lockfile to Prettier, and Taplo
lints without its configuration. Nor does a `.prettierignore` that names the files
of `.vscode` the [`json`](#json) check holds to the
[layout of PlatformIO](#the-files-platformio-writes-for-visual-studio-code). One that takes
out another file as well is reported at that file only. rustfmt's `ignore` is read in
every folder, relative to that folder, since which configuration rustfmt applies
to a file depends on where it runs; a `.rs` file it takes out cannot be excused
by an `[[exclude]]` entry of its own, only by one that takes out its whole
package. Stylelint's `ignoreFiles` is read in the configuration Stylelint
finds in each folder, relative to that folder, in order with its negated
patterns, and counts for the files below it that no nearer configuration
governs; a configuration in JavaScript is not judged. The CSS check reads none
of it: it hands Stylelint no `ignoreFiles`, and a file Stylelint still leaves
out fails in the check. coverage.py takes its settings from the first of
`.coveragerc` (or the file `--rcfile` or `COVERAGE_RCFILE` names),
`.coveragerc.toml`, `setup.cfg`, `tox.ini` and `pyproject.toml` in the folder it
runs in that exists, where `setup.cfg`, `tox.ini` and `pyproject.toml` count
only when they hold settings of its own; since that depends on where it runs,
phase 0 reads `omit` of the run and report sections in every one of them in
every folder, relative to that folder. In `.coveragerc` the sections are
`[coverage:run]` and `[coverage:report]`, or `[run]` and `[report]` where the
prefixed section is missing; in `setup.cfg` and `tox.ini` `[coverage:run]` and
`[coverage:report]`; in `pyproject.toml` `[tool.coverage.run]` and
`[tool.coverage.report]`; and in `.coveragerc.toml` the latter, or `[run]` and
`[report]` where the prefixed table is missing, as coverage.py looks them up.
coverage.py picks the section before it reads `omit`, so a prefixed section
without `omit` hides the plain one. In the INI files, an `omit` under
`[DEFAULT]` counts as set in the section picked, since Python's configparser
hands it on to every section, and a section name keeps the spaces inside its
brackets, so `[ run ]` is not `[run]`.
Ruff's `exclude` and `extend-exclude` are read in the configuration
Ruff finds in each folder (the first of `.ruff.toml`, `ruff.toml` and a
`pyproject.toml` with a `[tool.ruff]` table), relative to that folder, `*`
crossing a `/` and a pattern without a `/` naming a file or folder of that name
anywhere below, as Ruff matches them; each counts for what lies below its
folder that no nearer configuration governs, and for the folder of a nearer one
itself, which Ruff checks with the configuration above it. Ruff's `include`,
`lint.exclude` and `format.exclude` are read in the configuration that governs
a file, the nearest one above it, and matched as Ruff matches them: against
the file's path and, for `lint.exclude` and `format.exclude`, its name, but not
against the folders above it, so a folder's name there takes nothing out.
`lint.exclude` takes a file out of `ruff check` alone and `format.exclude` out
of `ruff format` alone, and the finding names the step. Ruff's default
`include` takes every `.py` and `.pyi` file, all the check covers, so only an
`include` of the configuration's own can leave one out; `extend-include` only
adds to `include` and is never a finding. Where a configuration names another
in `extend`, the settings of that one count beneath its own, as Ruff lays
them, each pattern relative to the folder of the file that writes it; an
`extend` is followed inside the repository only, and one that comes back round
is a loop, which Ruff refuses (`unreadable-ignore-file`). Pyright's `exclude`
is read like its `ignore`; its `include` takes out every file below the folder
of its configuration that none of its entries names. Ruff's `exclude` takes the
place of its default list, Pyright's adds to its own; what those lists leave
out (Ruff's `.venv`, `node_modules`, `dist` and the like; Pyright's
`**/node_modules`, `**/__pycache__` and `**/.*`) is no finding, whether a
setting names it again or not. A setting phase 0 cannot read fails as well (`unreadable-ignore-file`). A JavaScript options file of markdownlint-cli2
(`.markdownlint-cli2.cjs` or `.mjs`) is not judged here, since phase 0 cannot read it
without running it; it fails as a file the tool does not read (`unread-configuration`). A setting
that switches a rule off for some files, such as markdownlint-cli2's
`overrides`, takes no file out of the tool and stays the
repository's rule configuration. lychee's `.lycheeignore` leaves out addresses,
not files, so phase 0 does not judge it. dockerfmt and Hadolint have no setting
that takes a file out: `# dockerfmt-ignore` leaves one instruction as written,
and Hadolint's `ignored` and ignore pragmas switch rules off. Neither has
ShellCheck, whose `.shellcheckrc` is not read, nor shfmt, which reads the
`ignore` of an `.editorconfig` only when it walks a folder itself, and is
handed every file by name; nor typstyle, which reads `.gitignore` and
`.ignore` only when it walks a folder itself, nor Typst.

## The builds and the version writers

A build and a version writer are entries of the register, code of the tool and
their test cases, as a check is; neither has a step of its own. The preparing
job hands on one entry per job of the builds: one per unit that builds in the
run, and for a build with targets one per target. Every such job is the same
call of the tool with its entry, `nebensound-repo job <entry>`, which works out
the unit's version of the run from the history of its checkout, on a pull
request for its squash merge, as Declare does, sets up the programs the
register names for the build, writes the version with each version writer the
unit selects, and builds (see
[the tool](docs/tool.md#the-entries-of-the-checks)). The call names what it
built as the outputs `artifact` and `path` of its step, and one generic step
after it uploads that file with `actions/upload-artifact` under that name: a
build hands on one file, whatever it built. A build added to
the register and the tool changes no workflow file. The builds are
[`asciidoctor`](#asciidoctor), [`cargo-package`](#cargo-package),
[`cargo-release`](#cargo-release), [`docker`](#docker),
[`esphome`](#esphome), [`node-red`](#the-build-node-red),
[`platformio`](#platformio), [`static`](#static) and
[`typst`](#the-build-typst).

### The version writer `cargo`

No manifest in the tree carries a version: the history is the truth, and Cargo
cannot take a version from outside. So the version is written into the checkout
of the run, immediately before something builds with it, and never committed,
as `nebensound-repo write-versions` writes it: from the history of the
checkout, for the pull request the run names. Every unit of the plan with the
writer `cargo` that
the commit at hand touches gets the version of the commit, on a pull request
the one its merge would get with `-pr.<number>` behind it (such as
`0.4.2-pr.17`). A unit the commit does not touch gets a version only where a
package that gets one depends on it by path, followed through further path
dependencies: its current version, the highest one the history gives a commit
up to the commit at hand, a pre-release included, and on a pull request without
`-pr.<number>`, since the pull request does not touch it. No tag is read for
it, so a repository without any tag passes from its first commit on. With that
version:

- `package.version` in the unit's `Cargo.toml` becomes that version.
- Every path dependency on the package, wherever in the repository it is
  written, gets that version as its requirement, in `[dependencies]`,
  `[dev-dependencies]`, `[build-dependencies]`, their `[target.*]` forms and
  `[workspace.dependencies]`: a package whose dependency names no version
  cannot be published. In the manifest of a unit that gets nothing, only the
  entries of its `[workspace.dependencies]` that a member that gets a version
  inherits.
- The workspace's `Cargo.lock` is brought in line: the package's own entry, and
  every entry that names it with a version. No other entry changes, so
  `cargo build --locked` passes. The same goes for the `Cargo.lock` of every
  other workspace that reaches the package through path dependencies, directly
  or through another package: one that excludes the package, one beside it, or
  the `fuzz/` folder `cargo fuzz init` creates.

Every change keeps the rest of the file as it is written, and a second call
changes nothing. Any other unit with the writer gets nothing, and neither does
one that no commit has touched yet, which has no current version: its manifest
stays as it is, and the package test of the Rust check does not package it.

The path dependencies followed are those in `[dependencies]`,
`[dev-dependencies]` and `[build-dependencies]`. A dependency of the tests
counts too: Cargo drops one without a version from the package, and the
packaged tests that use it would not compile. A path dependency on a package
that carries no version at all (a unit with `versioning = "none"`, or one that
does not select the writer `cargo`) is left to Cargo: the package test fails
with Cargo's message. The release stage tags and releases only the units the
commit touches, and what a release needs has a release already, or the pull
request fails: a package the pull request would publish to a registry (a
target with `dependencies-by-version` in the register) may require by path,
followed through, only units it touches or whose current version has a tag.
Otherwise the preparing job `nebensound / Declare` fails with
[`unreleased-requirement`](docs/declaration.md#unreleased-requirement), which
names the way out: touch the required unit in the same pull request; no check
or build starts, and `nebensound / Check` fails. Whether the registry itself
holds the version is for the publish target of that registry to check before
it publishes, as `crates.io` does.
Only `Cargo.toml` and `Cargo.lock` files change. The Rust check writes the
versions the same way for its package test, starting from the units of its
workspace (`--workspace`). The job of every unit that builds in the run and
selects the writer writes them before it builds. A version writer the tool does
not carry out fails by name in `nebensound / Check files`, and with it
`nebensound / Check`, and no build starts.

### The version writer `asciidoc`

AsciiDoc keeps the version of a document in the attribute `revnumber`, which
Asciidoctor shows in the header of a page. As with
[`cargo`](#the-version-writer-cargo), no document in the tree has to carry one:
the version is written into the checkout of the run, immediately before
something builds with it, and never committed, as
`nebensound-repo write-versions` writes it. Every unit of the plan with the
writer `asciidoc` that the commit at hand touches gets the version of the
commit, on a pull request with `-pr.<number>` behind it. Any other unit gets
nothing.

- The documents of a unit are the files below its path that the check
  [`asciidoc`](#asciidoc) checks, as the build [`asciidoctor`](#asciidoctor)
  takes them: a file an `[[exclude]]` takes out of the check is no document,
  and a symbolic link is left out with a line in the log. A document below
  two units that get a version belongs to the innermost of them alone: it gets
  that unit's version and counts for no other.
- Every document in which the writer reads a title gets the version: the first
  line after blank lines, comments and attribute entries is the title,
  `= Title` or `# Title`. A title of two lines, its text underlined, is not
  read as one, nor is one below a line of block metadata such as `[[top]]`. A
  document without a title gets nothing, and the log names it: it is a part
  other documents include, or a document with no place where a version is
  shown. Whether another document includes it is not looked at, since only
  Asciidoctor knows that, and the writer starts no program.
- The header is read by the rules of Asciidoctor: the title, an author line
  and a revision line, attribute entries, comments and preprocessor
  directives, up to the first blank line outside a comment block. The lines
  between a condition (`ifdef::`, `ifndef::`, `ifeval::`) and its end are not
  the writer's: an entry there is not counted, and no line is added there. A
  header with an attribute entry of `revnumber` outside every condition gets
  the version as the value of its last such entry, `:revnumber!:` and
  `:!revnumber:` included. A header without one gets `:revnumber: <version>`
  as a new line at its end; where the header ends inside a condition, above
  that condition.

The entry holds over a revision line that states another number; the revision
line, its date and its remark stay as they are. Nothing else in the file
changes, the line endings stay the ones the file has, and a second call changes
nothing. A document that cannot be read, or that is not UTF-8, fails with a
finding at that document, and a unit that holds no document of its own in
which the writer reads a title fails by its name, since there is nothing to
write the version to; then no document is written. The job of every unit that
builds in the run and selects the writer writes the versions before it builds.

Where a header ends and which entry holds is Asciidoctor's to say, and the text
cannot settle it everywhere: an entry of `revnumber` inside a condition or
after a condition that holds a blank line, an `include::` in the header, an
entry whose continued value is still open where the header ends, and a title
the writer does not read as one can each leave a page with another version or
none. The build [`asciidoctor`](#asciidoctor) of a unit that selects the
writer therefore asks Asciidoctor what it read and fails at every such
document, so none of them passes in silence.

### `asciidoctor`

The build `asciidoctor` builds the pages of one unit's AsciiDoc documents, and
a PDF of each beside its page, in the unit's job of the Build phase, after the
version writers the unit selects, with the unit's version of the run resolved
from the history. The call sets up
the programs the register pins for the build first, Asciidoctor.js and the
Node.js it runs on, and Asciidoctor PDF with every gem it depends on, whose
Ruby comes from the computer, as `nebensound-repo setup --pinned --with-runtimes
asciidoctor` does, then runs each of the steps below in a group of the log, up
to the first that fails, and names the artifact and its one file, the tar of
the site, as outputs of its step, as `nebensound-repo build asciidoctor <unit>`
does (see
[the tool](docs/tool.md#running-a-build)). The tool refuses a unit the plan
starts no `asciidoctor` build for. The preset `asciidoc-site` selects it, and
the version writer [`asciidoc`](#the-version-writer-asciidoc) beside it, which
writes the version of the run into the header of each document before the
build, so that its page shows it.

- The documents are the files below the unit's path that the check
  [`asciidoc`](#asciidoc) checks, the ones `nebensound-repo files asciidoc`
  lists: a file an `[[exclude]]` takes out of the check is no document and gets
  no page, so what is published has been checked. Each is read as that check
  reads it: a symbolic link is left out, and a file that is not UTF-8 fails the
  build at that file. A unit without a document fails. A unit that selects the
  build where no unit around it runs the check has no checked document: its
  AsciiDoc files fail phase 0 as files no check covers, and without any the
  build fails by saying it has no document.
- Asciidoctor.js loads and converts them with the script of the check
  `asciidoc`, under the same limits: the safe mode `safe` with the document's
  own folder as the base, no extension, and `allow-uri-read`,
  `source-highlighter` and `backend` held as the check holds them, so nothing
  is read from the network.
- A page is built of every document that no other document of the unit
  includes whole, as the check tells a document from a part; of documents that
  include each other, the first. Each becomes a page at its own path below the
  unit, with `.html` in place of its extension: `guide/setup.adoc` becomes
  `guide/setup.html`. A file that is only included in part, by `tag=`,
  `tags=` or `lines=`, is a document of its own and becomes a page as well: a
  file of snippets, such as `snippets.adoc`, that one document includes by tag
  becomes `snippets.html`, and with it the unit builds two documents and needs
  `index.adoc`.
- The site has `index.html` at its root. A unit that builds exactly one
  document gets that document as `index.html`, whatever it is called. Of
  several, `index.adoc` at the unit's root becomes `index.html`, and without it
  the build fails and says so. Two documents that would become the same page,
  such as `notes.adoc` and `notes.asciidoc`, fail the build as well.
- Each page stands alone: the stylesheet the document names and every image it
  shows are embedded in it, since the tool sets `data-uri` and leaves
  `linkcss` unset in a way the document cannot change. So the site holds pages
  and nothing else. A stylesheet or an image that is not found, or that lies
  where the document may not read, such as above its folder, is a message of
  Asciidoctor.
- A page loads nothing by an address. Whatever a browser would fetch by itself
  to show the page, a stylesheet, a font, an image or a frame, has to be
  embedded; a page that names one by an address instead fails the build at its
  document, whether the address is on the network or beside the page, where
  the site holds nothing but pages. The build judges the page it built, so
  what reaches it through a passthrough block or a docinfo file counts as
  well. It counts a `<link>` that loads what it names, such as a stylesheet or
  an icon, in its `href` and its `imagesrcset`, but not one the reader
  follows; the address of `<img>`, `<source>`, `<video>`, `<audio>`,
  `<track>`, `<iframe>`, `<frame>`, `<embed>`, `<object>` and `<input>`, every
  candidate of a `srcset`, a `background` attribute, and the `href` of the SVG
  elements `image`, `use` and `feImage`; every `@import` and `url()` in a
  `<style>` element and a `style` attribute, read outside comments and strings,
  where a line break ends a string and the `url()` of an `@namespace` loads
  nothing; and what the document of a frame's `srcdoc` would load. A `data:`
  address is embedded and passes, and so does a fragment of the page itself
  (`#…`); a link the reader follows, `<a href>`, is no address the page loads.
- A page runs no script. A script can load whatever it likes, and the build
  cannot judge what it does, so every `<script>`, in HTML and in SVG, with an
  address or without, and every event-handler attribute, one whose name starts
  with `on`, fails the build at the document.
- Not judged:

  - what the search of the style does not see: it searches the style rather
    than parsing it, so a name written with an escape, such as `u\72l(`, and
    an address in a function other than `url()`, such as a string in
    `image-set()`, are missed;
  - an SVG presentation attribute with `url()`, such as `fill`, `stroke`,
    `filter`, `mask`, `clip-path` or `marker-start`;
  - what is embedded as `data:`, which is not opened: a stylesheet or an SVG
    image embedded that way may itself name an address;
  - `<meta http-equiv="refresh">`, which takes the reader elsewhere;
  - the `ping` attribute of a link;
  - a `javascript:` address of a link.

- What Asciidoctor adds itself counts too. The tool leaves `webfonts` unset in
  the same way, so a page with Asciidoctor's default stylesheet loads no web
  fonts. A document that asks for icons from a font (`:icons: font`) or for
  formulas (`:stem:`), which a page can only load from the network, fails with
  a finding that says what it asked for and what to do instead; its page is
  judged once it asks for neither, so that the stylesheet and the scripts
  Asciidoctor adds for them do not repeat the cause.
- Every message Asciidoctor logs for a document that becomes a page fails the
  build, whatever its level, at the file and line it names, or else at the
  document; so does a document it cannot load.
- A unit that selects the version writer
  [`asciidoc`](#the-version-writer-asciidoc) holds every page to the version
  of the run. Every document that becomes a page and to which Asciidoctor
  gives a header with a title has to carry that version in its attribute
  `revnumber` twice: once the document is loaded, which is the version the
  header of its page shows, and once it is converted, which is the version
  the footer shows. A document that carries another version, or none, at
  either point fails the build at the document with a finding that names
  which place of the page would show which version, and the version of the
  run. So a header the writer reads differently from Asciidoctor, one of those
  the text cannot settle, fails the build instead of leaving a page with
  another version or none, and so does a body that sets `revnumber` again,
  through an entry, a `{set:revnumber:…}` or an include, since the footer is
  converted after the body. The build expects the versions written: in a job
  the writers run before it, and outside one `nebensound-repo write-versions`
  writes them. A document without a header with a title is not held to a
  version, since the writer writes none into it, and neither is any page of a
  unit that does not select the writer.
- Every document that becomes a page gets a PDF beside it, named as the
  document with `.pdf` in place of its extension: the one document of a unit
  becomes `index.html` and `<name>.pdf`, and of several `guide/setup.adoc`
  becomes `guide/setup.html` and `guide/setup.pdf`. Asciidoctor PDF, the
  converter of the Asciidoctor project, builds it on Ruby from the gems the
  register pins, under the limits of the page: the safe mode `safe` with the
  document's own folder as the base, no extension, `allow-uri-read` and
  `source-highlighter` unset, and `optimize` unset and `backend` held at `pdf`
  in the same way, so nothing is read from the network and no other program
  starts. Each document is converted from the folder it lies in, so a relative
  path in `pdf-theme`, `pdf-themesdir` or `pdf-fontsdir` reads from there.
- The theme of a PDF is data of the unit: a document names its theme file
  with `pdf-theme` and `pdf-themesdir`, as Asciidoctor PDF reads them
  elsewhere, and the theme uses the fonts the converter carries, among them
  those every PDF reader carries, or font files beside it. A theme that
  cannot be loaded is a message of the converter, and a font the theme names
  that is not found, in its catalog or among the fonts the converter carries,
  fails the build at the document.
- A PDF shows every character of its document, or the build fails. The fonts
  every PDF reader carries, Helvetica, Times-Roman and Courier, hold only the
  characters of Windows-1252: the Latin letters with the accents and umlauts
  of Western European languages, typographic quotes and dashes, `€` and a few
  more signs. A document with any other character, such as an arrow, a check
  mark or a Greek letter, sets it in a font that holds it, from a font file
  tracked in the repository that its theme names. Where a font has no glyph
  for a character, the converter puts another character in its place in a
  font every reader carries, mostly `¬`, and draws the empty glyph of the
  font, a box or nothing, in a font from a file, both without a message. The
  build reads each character that is not drawn as itself and fails at the
  document with a finding that names the character, its code point, the font
  it is set in and, for a font from a file, the file.
- A character that shows nothing or is a space counts as drawn when the
  converter leaves it out or sets only what shows nothing or is a space in
  its place: in a font every reader carries, it leaves out the zero-width
  space, sets a soft hyphen for the invisible separator and plain spaces for
  the thin and the narrow space. So a dash written `--` between two spaces,
  which Asciidoctor turns into an em dash between two thin spaces, passes in
  Helvetica. A visible character replaced by another visible one fails,
  wherever it comes from.
- That holds for the markers of nested lists as well. The converter marks
  the second and the third level of a list with `◦` and `▪`, which lie
  outside Windows-1252, so a theme that sets its text in a font every reader
  carries and has lists nested that deep names markers the font holds:

  ```yaml
  ulist:
    marker:
      circle:
        content: "–"
      square:
        content: "·"
  ```

- A fallback font the theme names (`font-fallbacks`) draws a character that a
  font from a file lacks, and the character counts as drawn; one that no font
  holds is named at the font it is set in. The converter never turns to a
  fallback font for a font every reader carries.
- Every file the converter reads for a PDF has to lie below the folder of its
  document, where safe mode lets the document read, or in the pinned gems,
  with every link in its path followed. A theme, a font or an image elsewhere,
  such as in the folder above the document or behind a symbolic link that
  leads out of it, fails the build at the document. A file counts when Ruby
  opens it by its path; what Ruby loads as code does not.
- What a Ruby carries, its standard library, its default gems and the gems
  bundled with it such as `bigdecimal` and `logger`, is part of the runtime,
  as with Node.js; only the gems the tool fetches are pinned. Before anything
  is loaded, RubyGems is limited to that Ruby's own gem folder beside its
  default gems, so a gem in the user's folder or in the folder a distribution
  gives to `gem install` is not found: on a computer with gems installed for
  other work, such as a runner image with a tool written in Ruby, the build
  runs on Ruby's own gems. A Ruby built with ruby-build or from source
  installs further gems into its own gem folder, so the build then fails,
  naming the gem, its version and the file of its specification, when
  RubyGems loaded one that is not that Ruby's own: a default gem counts in the
  version the Ruby ships, and a bundled gem only as the one version in that
  folder of a gem on the list of gems that became bundled. A version installed
  in place of the shipped one, with the shipped one removed, cannot be told
  from it and passes (see [the tool](docs/tool.md#setting-up-the-programs)).
  A library Ruby finds in the folders of the site or of the vendor, without
  RubyGems, is not judged yet (#379).
- Every message Asciidoctor PDF logs fails the build, whatever its level, as
  for the page, and so does a document it cannot convert.
- In a unit that selects the version writer `asciidoc`, every PDF is held to
  the version of the run as its page is, at the two points a PDF can show it:
  once the document is loaded, the version its title page shows, which the
  converter draws before the body and only for a book or a document that sets
  `title-page`; and once it is converted, the version the running content of
  its pages shows, the header and the footer a theme can make show
  `revnumber`, which the converter draws after the whole body. The default
  theme's running content shows no version, and neither does the title of a
  document without a title page, nor the document information of the PDF.
- A site, the product of the build, is one plain tar file, `artifact.tar`, in
  the form GitHub Pages documents for a site. The tool packs the pages and the
  PDFs into it itself and starts no program for it. It holds them at their
  paths below the root of the site, each folder before what it holds, and
  nothing but files and folders: no link of either kind, and anything else
  among the pages fails
  the build by its path. Every entry has the modification time 0, the owner and
  group 0 without names, and the mode `644` for a file and `755` for a folder,
  so the same pages give the same bytes. Since the tool packs the pages, a page
  below a folder whose name starts with a dot is in the tar, and so is a page
  whose name holds a character the upload of a folder refuses, such as `:`.
  The build leaves that one file and nothing else in its folder.
- The tar is uploaded as an artifact of the run named
  `site-<path>@<version>@<sha>`, the path percent-encoded as for a crate,
  stored as it is like every other product: a site is small and kept for
  seven days. A second attempt of the same job replaces it.

Nothing is cached, for the same reason as for a crate.

### `cargo-package`

The build `cargo-package` builds one unit, the one Cargo package whose
`Cargo.toml` stands at the unit's path, a member of a workspace or a workspace
of its own, in the unit's job of the Build phase after the version writer
`cargo` has written the version of the run into the manifest: on a pull request
the one its merge would get, with `-pr.<number>` behind it. The tool runs each
of the steps below in a group of the log, up to the first that fails, and names
the artifact and the file as outputs of its step, as
`nebensound-repo build cargo-package <unit>` does. The tool refuses a unit the
plan starts no `cargo-package` build for.

- The toolchain is the one the workspace pins in its `rust-toolchain.toml`.
- A unit path without a `Cargo.toml`, or one whose `Cargo.toml` is a workspace
  without a package of its own, fails: there is no one crate to build.
- `cargo package --locked` packages the crate once, with `--allow-dirty` for
  the version Git does not have, and builds what it packed, so a file the
  package leaves out that the build needs fails here.
- A local package it depends on by path, directly or through another one, is
  patched in from its folder for crates.io: its dependency names the version
  the writer gave it, which is on no registry yet.
- The `.crate` is unpacked outside the source tree, where neither the workspace
  nor its `rust-toolchain.toml` reaches, and its tests run there with all
  features, with the same toolchain and the same patches. A file the package
  leaves out that a test needs fails the build, and so does a dev-dependency
  with a `path` and no `version`, such as a workspace-only test helper:
  `cargo package` drops it from the manifest. The error names both causes.
- The `.crate` is uploaded as an artifact of the run named
  `crate-<path>@<version>@<sha>`: the unit's path percent-encoded (`.` for the
  repository itself, `tools%2Ffoo` for `tools/foo`), the version the package
  carries and the commit the checkout holds. The artifact holds exactly the
  file `<package>-<version>.crate`. A second attempt of the same job replaces
  it.

Nothing is cached: the artifact is built from nothing in every run, so that
nothing a pull request left in a cache reaches it.

### `cargo-release`

The build `cargo-release` builds the one binary of one unit for one target, in
the job of that target, after the version writer `cargo` has written the
version of the run into the manifest; the same version, resolved from the
history, is the one the binary has to print. [The register](docs/register.md#builds) lists the
targets, each with the runner it is built on: `x86_64-unknown-linux-musl` on
`ubuntu-latest`, `aarch64-apple-darwin` on `macos-latest` and
`x86_64-apple-darwin` on `macos-26-intel`, GitHub's Intel image of macOS, which
GitHub ends in 2027; what happens to that target then is ruled when it comes.
Declare gives each target a job of its own on its runner, named after the unit
with the target behind it, such as `nebensound / Build repository
(x86_64-unknown-linux-musl)`. The tool runs each of the steps below in a group
of the log, up to the first that fails, and names the artifact and the file as
outputs of its step, as `nebensound-repo build cargo-release <unit>` does (see
[the tool](docs/tool.md#running-a-build)). The tool refuses a unit the plan
starts no `cargo-release` build for.

- The target is the one of the register whose platform is the machine's: the
  call builds for no other, and a machine the register lists none for is refused
  by name. Linux is linked statically against musl, so that the binary runs on
  every runner image whatever C library it carries.
- The toolchain is the one the workspace pins in its `rust-toolchain.toml`,
  with the target added to it.
- The package is the one whose `Cargo.toml` stands at the unit's path, and it
  has exactly one binary. A workspace without a package of its own there, or a
  package with no binary or with several, fails and names them.
- `cargo build --release --locked` builds that binary for the target, with the
  package's default features.
- The binary is started with `--version` and has to end within 30 seconds,
  with success, and print the version of the run, on a pull request with
  `-pr.<number>` behind it.
- The archive `<binary>-<target>.tar.gz` holds the binary and the licence of
  the unit: the files whose names start with `LICENSE`, `LICENCE` or `COPYING`
  in the first folder from the unit's own up to the repository root that holds
  one. Without a licence the build fails. The same files give the same bytes.
- The archive is uploaded as an artifact of the run named
  `executable-<path>@<version>@<sha>@<target>`, the path percent-encoded as for
  a crate. It holds exactly that file. A second attempt of the same job
  replaces it.

Nothing is cached, for the same reason as for a crate. Publish attaches the
archives to the unit's release where the unit publishes to `release-assets`.

### `docker`

The build `docker` builds the image of one unit, in the unit's job of the Build
phase, after the version writers the unit selects, with the unit's version of
the run resolved from the history. The call sets up the programs the register
pins for the build first, as `nebensound-repo setup --pinned docker` does, then
runs each of the steps below in a group of the log, up to the first that fails,
names the artifact and the file as outputs of its step and removes what it
started, as `nebensound-repo build docker <unit>` does (see
[the tool](docs/tool.md#running-a-build)). The tool refuses a unit the plan
starts no `docker` build for.

- The Dockerfile is `deploy/Dockerfile` below the unit's path, and the build
  context is the repository root. Each unit has its own, so several services of
  one workspace each build their own image. Phase 0 refuses a unit without
  `deploy/Dockerfile`
  ([`build-without-file`](docs/declaration.md#build-without-file)). The
  build's first step keeps a check of its own only as a safeguard: it fails by
  name where the checkout cannot read a file phase 0 saw, such as a tracked
  symlink whose target is missing.
- The image is built once, for `linux/amd64` only, on an `x86_64` Linux machine,
  by a BuildKit of its own, the image [the register](docs/register.md#images)
  pins by digest, without a cache, without provenance and without an SBOM, into
  an OCI layout. It carries the labels `org.opencontainers.image.version` (the
  unit's version of the run, on a pull request with `-pr.<number>` behind it),
  `.revision` (the commit), `.source` (the repository's address, in a workflow
  run) and `.title` (the unit's name, the repository's for the repository
  itself).
- Its identity is the digest of its manifest, printed in the log and in the
  summary of the run.
- An image without `HEALTHCHECK` fails before it is started.
- Exactly that layout is loaded and started, as the image configures it: no
  `--user`, no environment, no secret, no published port, the default network,
  and a fresh named volume at every path the image declares with `VOLUME`. The
  build waits until Docker reports it healthy, for at most five minutes; an
  image that becomes unhealthy, stops or is not healthy by then fails with the
  container's log and the output of its last health check.
- Once it is healthy, the user ID of its first process is read from the host;
  an image that runs as root fails, whatever name its user has.
- Trivy, pinned in [the register](docs/register.md#programs), scans the layout
  and fails the build on every vulnerability of severity HIGH or CRITICAL that
  has a fixed version, each named on the Dockerfile. No ignore file and no
  configuration file of Trivy is read, and there is no exception. Its database
  of vulnerabilities is fetched in every run, into a folder of the build, from
  where Trivy fetches it by default; it is pinned nowhere.
- The layout is uploaded as an artifact of the run named
  `container-<path>@<version>@<sha>`, the path percent-encoded as for a crate.
  It holds exactly the file `image.tar`, and a second attempt of the same job
  replaces it. Nothing is pushed here: a unit that publishes to `ghcr` has
  this layout pushed by `Publish`, unchanged (see
  [the tool](docs/tool.md#the-publish-target-ghcr)).

Nothing is cached, for the same reason as for a crate. What the build started
(the container, its volumes, the loaded image and the builder) is removed at
the end, whatever happened, and so is everything it made but the layout it
hands on. Docker, its Buildx and Trivy start without the variables that steer
them (see
[the tool](docs/tool.md#starting-docker-and-trivy)).

### `static`

The build `static` publishes the files of one unit as they are, as a site, in
the unit's job of the Build phase, with the unit's version of the run resolved
from the history. It converts nothing and generates nothing: a site that is
built from sources gets a build of its own. The tool runs each of the steps
below in a group of the log, up to the first that fails, and names the
artifact and its one file, the tar of the site, as outputs of its step, as
`nebensound-repo build static <unit>` does (see
[the tool](docs/tool.md#running-a-build)). The tool refuses a unit the plan
starts no `static` build for.

The preset `static-site` selects it with the publish target `pages` and no
check: images and fonts stand on the defaults' list of what nobody checks, and
the base set checks JSON, Markdown, YAML and TOML. What the files hold is
judged by those checks, and the build adds none. A site with a file another
check reads, such as HTML or CSS, writes its pipeline out as a table with that
check, such as
`pipeline = { check = ["css"], build = "static", publish = ["pages"] }`.

- The unit is the site: its path names the folder that is published, and each
  file lies in the site at its path from there. A unit that is one file is a
  site of that one file, under its name.
- **Every file Git tracks below the unit's path is published**, hidden files
  and folders included, such as a `README.md`, a `.gitattributes` or a
  `.github/` below it; a file nobody added is not. Keep the files of a site in
  a folder of their own, make that folder a component and name the build
  there. The log of the build names each file with its place in the site. A
  unit at the root of the repository fails the build by name: its site would
  hold the whole repository, its declaration and its workflows among it, and
  what is once on a public site cannot be taken back.
- An `[[exclude]]` entry concerns the checks, not the site: it takes nothing
  out of it. A file that is not to be published does not lie in the folder. A
  kind of file to be published that no check reads belongs on the defaults'
  list of what nobody checks, not in an `[[exclude]]` entry of the repository.
- Each file is taken as it stands in the repository, and what cannot be
  published as it stands fails the build by name, each once. A symbolic link,
  or a file behind one, fails at the link, since GitHub Pages takes nothing
  but files and folders; anything else that is no regular file, such as the
  folder of a submodule, fails at the file, and so does a file Git tracks that
  the checkout does not hold. A pointer of Git LFS fails at the file as well:
  the file it stands for is kept in Git LFS, and the checkout of the build
  does not fetch it.
- The build starts no program and no code of the repository, and changes no
  file of it. The site is one plain tar file, `artifact.tar`, packed by the
  tool in the same form as the site of [`asciidoctor`](#asciidoctor): the files
  at their paths below the root of the site, each folder before what it holds,
  with the modification time 0, the owner and group 0 without names, and the
  mode `644` for a file and `755` for a folder, whatever mode a file has in the
  repository, so the same files give the same bytes. A file below a folder
  whose name starts with a dot is in the tar, and a name the ustar format
  cannot hold fails the build by its path. The build leaves that one file and
  nothing else in its folder.
- The tar is uploaded as an artifact of the run named
  `site-<path>@<version>@<sha>`, the path percent-encoded as for a crate,
  stored as it is like every other product. A second attempt of the same job
  replaces it.

Nothing is cached, for the same reason as for a crate.

### `platformio`

The build `platformio` compiles the firmware of one unit's PlatformIO project,
in the unit's job of the Build phase, with the unit's version of the run
resolved from the history. The call sets up the program the register pins for
the build first, PlatformIO Core 6.2.0, then runs each of the steps below in a
group of the log, up to the first that fails, and names the artifact and its
one file, an archive, as outputs of its step, as
`nebensound-repo build platformio <unit>` does (see
[the tool](docs/tool.md#running-a-build)). The preset `platformio-firmware`
selects it with the checks [`cpp`](#cpp) and
[`platformio`](#the-check-platformio) and the publish target `release-assets`.

- The unit is a PlatformIO project: its `platformio.ini` lies at the unit's
  path. The environments `default_envs` names are built, and every one when it
  names none. An environment that builds for the computer, such as one of the
  platform `native` for the tests, leaves no firmware and fails the build:
  leave it out of `default_envs`.
- The version reaches the code as the preprocessor definition
  `FIRMWARE_VERSION`, a string, on top of the flags the project names. No file
  of the tree is written, so the build needs no version writer. Code that uses
  it gives a default for a build on a developer's computer, with `#ifndef`.
- PlatformIO fetches the platform, the toolchain and the libraries the project
  names while it builds. The job holds no secret, since a project is code that
  names scripts and brings those of its libraries, so everything the project
  names has to be public; the finding for anything else says so. The pipeline
  pins PlatformIO alone. What the project names as a range, and what its
  platform and its libraries name as one in turn, can be newer in the next
  build.
- The firmware of an environment is the file that is written to a board, the
  first there is of `.uf2`, `.bin` and `.hex`. It is named after the unit, the
  version and the environment, such as `lamp-1.2.0-uno.hex`, the unit being
  the component or, for the repository itself, the repository. On the release
  each file stands on its own.
- An ESP32 takes a bootloader and a partition table as well while it is empty.
  An environment whose platform names such images gets a second file, such as
  `lamp-1.2.0-esp32dev.factory.bin`: the firmware and every image PlatformIO
  would upload beside it, each at its address, to be written at address 0
  (`esptool write-flash 0x0 <file>`). It covers the flash from its start, so it
  erases what a used board has stored there, such as its settings. An update
  takes `lamp-1.2.0-esp32dev.bin`, the firmware alone. An image that is
  missing or has no address fails the build. The file does not hold the file
  system image PlatformIO builds from the folder `data`, such as the pages of a
  web interface: the build makes none.
- The files are uploaded in one archive as an artifact of the run named
  `firmware-<path>@<version>@<sha>`, the path percent-encoded as for a crate.
  A second attempt of the same job replaces it.

The build runs no test: the tests are the check [`cpp`](#cpp)'s. Nothing is
cached, for the same reason as for a crate.

### `esphome`

The build `esphome` compiles every device configuration of one unit with
ESPHome, in the unit's job of the Build phase, with the unit's version of the
run resolved from the history. ESPHome runs from its official container image,
the version the register pins by its digest, so the build needs Docker, which
the runner image of GitHub Actions brings. It runs its steps each in a group of
the log, up to the first that fails, and names the artifact and its one file as
outputs of its step, as `nebensound-repo build esphome <unit>` does (see
[the tool](docs/tool.md#running-a-build)).

- A configuration is a YAML file below the unit's path with the key `esphome`
  at its top that the check [`yaml`](#yaml) checks. A file that configurations
  share, a package, leaves that key out. A configuration that an `[[exclude]]`
  takes out of the check, such as that of a device no longer in use, is not
  compiled, and the log says so, as it does for every other YAML file. A file
  with `packages` or a merge key at its top and no `esphome` that no other file
  names looks like a device whose name stands in a package, and fails the build:
  write `esphome` with the name into the file of each device, and leave the rest
  in the package.
- **A unit with a publish target** hands its firmware on. The preset
  `esphome-firmware` selects the build with the check `yaml` and the target
  `release-assets`, which attaches each file to the unit's release. No
  configuration gets a secret, not even a placeholder: one that names a
  `!secret` fails the build. The job runs code of the repository, so it holds
  none, and the release would hand the secret out with the firmware.
- **A unit without a publish target** shows that its configurations compile.
  The values of their secrets are placeholders: each `secrets.example.yaml`,
  tracked where the `secrets.yaml` ESPHome reads would lie, names every secret
  with a value of the right form that is not the real one. No firmware is
  handed on. The firmware a device runs is compiled where it is flashed, with
  the real `secrets.yaml`.
- A tracked `secrets.yaml` fails the build of either, wherever in the repository
  it lies.
- The version reaches a configuration as the substitution `firmware_version`.
  A configuration that uses it gives a default under `substitutions`, for a
  build on a developer's computer.
- ESPHome fetches the frameworks, the toolchains and the components a
  configuration names while it builds, and everything named has to be public.
  The pipeline pins ESPHome alone: a component of a repository can be newer in
  the next build where the configuration names no `ref`.
- The firmware of a device is every file ESPHome leaves for a board:
  `.factory.bin` for an empty one, `.ota.bin` for an update, `.uf2` or `.hex`
  where the platform writes one, `.dfu.zip` for the serial bootloader of an
  nRF52, and `.bin` where it writes none of these. It
  is named after the unit, the version and the file of the configuration, such
  as `lights-1.2.0-hall.ota.bin`, the unit being the component or, for the
  repository itself, the repository. ESPHome writes the time of the compilation
  into the firmware, so two builds of one commit differ in it.
- The artifact of the run is named `firmware-<path>@<version>@<sha>` and holds
  the firmware in one archive, or `compiled-<path>@<version>@<sha>` and holds a
  list of what was compiled, the path percent-encoded as for a crate. A second
  attempt of the same job replaces it.

The configurations of a unit compile one after the other in one job, which ends
after an hour. A repository with many devices declares several units, each with
a build of its own. Nothing is cached, for the same reason as for a crate.

### The build `node-red`

The build `node-red` packs the flow files of one unit, in the unit's job of the
Build phase, with the unit's version of the run resolved from the history. It
starts no program, and names the artifact and its one file, the archive, as
outputs of its step, as `nebensound-repo build node-red <unit>` does (see
[the tool](docs/tool.md#running-a-build)). The preset `node-red-flows` selects
it with the check [`node-red`](#node-red) and the publish target
`release-assets`, which attaches the archive to the unit's release.

- The flow files are every `flows.json` and `flows_<hostname>.json` below the
  unit's path that the check `node-red` checks, so what is published has been checked. One that an
  `[[exclude]]` takes out of the check fails the build at that file, since a
  device would lack it, and a unit without a flow file fails. A subflow in use
  has to be defined in one of them, also where the check runs for a unit around
  this one and finds it outside.
- The archive is a `.tar.gz` named after the unit and its version, such as
  `pump-1.2.0.tar.gz`, the unit being the component or, for the repository
  itself, the repository. It holds the flow files under their paths from the
  unit's folder, unchanged, and beside them `manifest.json`: the unit, its
  version, the commit, and the modules of Node-RED the flows use, each with its
  version, or `null` where the flows give none. For a path inside a module, such
  as `lodash/fp`, it names the module, and it leaves out the modules of Node.js
  itself, which no device installs. Two flow files that name one module at two
  versions fail the build.
- The same commit gives the same archive.
- The build is a signed one: the release carries the signature of the archive
  beside it, and fails without the key (see
  [Signed release assets](docs/calling.md#signed-release-assets)).
- The archive is uploaded as an artifact of the run named
  `flows-<path>@<version>@<sha>`, the path percent-encoded as for a crate. A
  second attempt of the same job replaces it.

The archive holds no credential, since the check refuses them: whoever sets up
a device enters them there.

### The build `typst`

The build `typst` builds the PDF of one unit's Typst document, in the unit's
job of the Build phase, with the unit's version of the run resolved from the
history. The call sets up the program the register pins for the build first,
the Typst compiler 0.15.1 the check [`typst`](#typst) calls, then runs each of
the steps below in a group of the log, up to the first that fails, and names
the artifact and its one file, the PDF, as outputs of its step, as
`nebensound-repo build typst <unit>` does (see
[the tool](docs/tool.md#running-a-build)). The tool refuses a unit the plan
starts no `typst` build for. The preset `typst-document` selects it with the
publish target `release-assets`, which attaches the PDF to the unit's release.

- The Typst files of the unit are the files below the unit's path that the
  check `typst` checks, the ones `nebensound-repo files typst` lists, so what
  is published has been checked. A Typst file of the unit that an
  `[[exclude]]` takes out of the check as a whole fails the build at that
  file: the build needs every Typst file of the unit to tell which one is the
  document, and without the document's own file one of its parts would come
  out as the document. The way out is to remove the entry, or, for a file
  that is not part of the document, such as a stray draft, to move it out of
  the unit. An allowance, which excepts a place inside a file, leaves the
  file to the check and so to the build. Each file is read as that check reads
  it: a symbolic link is left out, and a file that is not UTF-8 fails the build
  at that file. A unit without a Typst file fails.
- Every Typst file is compiled on its own, under the limits of the check: the
  unit's folder as the root, so that nothing outside the unit is read, except
  what a symbolic link inside the unit reaches, which Typst follows and which
  then ends up in the released PDF
  ([#279](https://github.com/Nebensound/pipeline/issues/279)); the
  fonts Typst carries and the font files Git tracks in the unit, and none of
  the computer's; no package, behind the proxy that refuses every request, so
  nothing is fetched from the network; fixed flags, and none of Typst's own
  variables. Every diagnostic of Typst fails the build, a warning as an error
  does, at the file, line and column it names.
- The document is the one Typst file of the unit that no other one reads, by
  `include`, `import` or `read`, as Typst names what each compilation read;
  every other file is a part of it. A unit builds the PDF of one document: a
  unit with two files that no other reads fails and names them. Several
  documents need a unit each, such as a folder each with
  `versioning = "child-folders"` (see
  [the declaration](docs/declaration.md#versioning)).
- The same commit gives the same PDF. The date Typst writes into the document,
  and the one `datetime.today()` gives, is the time the commit was committed,
  never the time of the build.
- The PDF is named after its document: the name of the document's file with
  `.pdf` in place of `.typ`, so `handbook.typ`, or `docs/handbook.typ`, gives
  `handbook.pdf`, and that is its name on the release. The name has to be one
  the upload of an artifact takes as it is and GitHub keeps as the name of a
  release asset: ASCII letters, digits, `.`, `-` and `_`, and no dot at the
  start. A document with another name, such as one with a space, a letter
  outside ASCII or a dot at the start, fails the build at the document: GitHub
  would rename the asset, and the release stage fails on a name that changed,
  after the build had passed.
- The PDF is uploaded as an artifact of the run named
  `document-<path>@<version>@<sha>`, the path percent-encoded as for a crate.
  It holds exactly that file. A second attempt of the same job replaces it.

Nothing is cached, for the same reason as for a crate. The PDF carries no
version: no version writer for Typst exists, and the version stands in the
name of the release it is attached to. A document can do in the build what it
can do in the check (see [`typst`](#typst)), in a job that holds a token that
only reads and no secret.

## A repository's own checks

Checks that belong to one repository alone run through its xtask, in a job of
the checks of their own, without a workflow or a ruleset entry of their own:

- The xtask is a Rust program whose manifest lies at `xtask/Cargo.toml` in the
  repository root, reached from the root as `cargo xtask` (usually through an
  alias in `.cargo/config.toml`).
- When `xtask/Cargo.toml` exists, the preparing job hands on an entry for it,
  and its job, `nebensound / Check xtask`, runs `cargo xtask check --all` from
  the repository root, with the toolchain the xtask pins: the
  `rust-toolchain.toml` in `xtask/`, else the one in the repository root. An
  xtask that pins none fails the job. Its code is code of the repository, so
  it never shares a job with the reading checks.
- A non-zero exit code fails the job, and with it `nebensound / Check`. What
  the xtask prints stands in the log of that job.
- Beside `check`, an xtask offers `setup` as its second standard task:
  `cargo xtask setup` calls `nebensound-repo setup`, which finds or installs the
  programs the register's checks call
  ([the tool](docs/tool.md#setting-up-the-programs)),
  and then adds what only that repository needs, such as a program its own
  checks call.
- A repository without `xtask/Cargo.toml` gets no such job, and nothing else
  changes.
- The xtask is Rust code like any other: phase 0 demands a unit that runs the
  `rust` check over `xtask/`.

## Test cases of the checks, the builds and the version writers

A wrong check, build or version writer is wrong in every repository at once, so
each one the tool carries out is held to fixed test cases on every pull request
here, through this repository's own xtask in `xtask/` and its job above.

The cases of an entry of the register lie in a folder of their own, named after
its category and its name: `cases/check/<name>/`, `cases/build/<name>/`,
`cases/version/<name>/` and, for a publish target, `cases/target/<name>/`,
such as `cases/target/crates.io/`, with at least one case under `pass/` and one under
`fail/`. A case is a folder that holds a small repository of its own, with its
own `.nebensound/repo.toml`. A failing case also holds a file
`expected-finding`, which names what it must report: every line that is not empty and is no comment (it starts
with `#`, but not with `##[`) must match a whole line the tool prints, with `*`
standing for any text, for example
`::error file=data.json::data.json: not formatted the way Prettier writes it`. That file is
not part of the case's repository.

A passing case of a version writer holds a folder `expected-files`, which
states what the writer must leave in the case's repository: each file below it
stands at its path in the repository and holds the bytes the case expects
there after the call, such as `expected-files/app/Cargo.toml` for the manifest
of the unit `app`. Whether a file is executable counts as well, and a symbolic
link counts as a link to its target, never followed: one below the folder
states such a link. Every other file and link of the case's repository must
stay as the case commits it, and nothing may appear that the folder does not
state. So a writer that writes nothing, writes the wrong text or touches a file
it should leave alone fails the case, and the failure names each such file and
how it differs: gone, written though the case does not state it, or, for a
file that is there, the first line that differs or what it is instead. A
passing case of a version writer that states no file fails before the writer
runs, and so does a case of a check, a build or a publish target that holds
the folder; a failing case that holds one is no case. The folder is not part
of the case's repository and is not even copied into it, so the writer never
finds the files stated there; a repository that holds it after the call fails
the case like any file the case does not state. A case fixes the version
its units get with `minimum-version` in its declaration, as the passing cases
of `cargo` and `asciidoc` do, so that the text it expects names a version the
case chose, not the one its single commit happens to give.

A case of either kind may hold a file `forbidden-line`, which names commands
the tool must not start, such as a workflow command that a name or a file of
the case's repository would start: every line that is not empty and is no
comment is a pattern, as in `expected-finding`, that no command the runner
would read in a line the tool prints may match. Like `expected-finding`
it is not part of the case's repository.

The lines are read the way the runner of GitHub Actions reads them. The tool
prints everything that comes from a program or from the repository while the
runner's processing of workflow commands is stopped (see
[the principles](docs/principles.md#5-one-rule-per-kind-of-problem)), and a
line inside such a stretch starts nothing. So a pattern of `expected-finding`
that starts with `::` names an annotation, and only a line outside a stopped
stretch matches it; any other pattern matches a line wherever it stands. A
pattern of `forbidden-line` is matched against the command the runner would
read in a line outside a stopped stretch, from where it starts. The runner
first reads the newer form: past white space the line starts with `::`, and a
command it knows is named before the next `::`. Only when that names none does
it read the older form, from the first `##[` in the line. So `::warning::x*`
forbids the newer form and `##[warning]x*` the older one, and the tool's own
`::error file=a##[warning]x.dockerfile::…` is the command `error` and starts no
warning.
The failing cases `older-command-form-in-a-file-name` and
`colons-at-the-start-of-a-file-name` of the check `dockerfile`, and
`content-a-program-quotes` of the check `json`, hold such a file: a name that holds
`##[warning]x`, a name that starts with `::warning::x`, and a JSON file whose
broken line, which Prettier quotes, holds `##[warning]quoted`. A name with a
line break never reaches a check: phase 0 refuses it
([`control-character`](docs/declaration.md#control-character)), and a case has
to pass phase 0, so the tool's own tests show that refusal instead.

`cargo xtask check --all` first holds the register, the workflow's machinery,
the cases and `nebensound.yml` to each other:

- every check the tool runs, the ones whose register entry names their side,
  has a folder `cases/check/<name>/`, and every folder there belongs to such a
  check;
- every folder under `cases/build/`, `cases/version/` and `cases/target/`
  belongs to a build, a version writer or a publish target of the register.
  Which builds and version writers the tool carries out only the tool knows,
  so the tool's own tests hold that each of them has its folder, and so do
  `crates.io`, `pages` and `ghcr`;
- nothing else stands under `cases/`, and every folder there has a passing and
  a failing case. A `.DS_Store` beside the cases is passed over: Git ignores
  it, so the gate never sees it;
- under `.github/actions/` lies only the workflow's own machinery (`phase0`,
  `tool`), each called from `nebensound.yml`, which calls nothing else there. A
  check, a build, a version writer and a publish target have no building
  block: a directory such as `build-<name>` there is named as a problem, and so
  is a step of `nebensound.yml` that calls one, since it calls an action that
  does not exist.

Then it runs every check, version writer and build against its cases, each
copied into a fresh Git repository, through the tool itself: the xtask builds
the tool of this commit with Cargo, runs phase 0 on the case with
`nebensound-repo check` and `plan`, as `Declare` does, and calls the tool as the
call of a job does, in the environment of a workflow run, so that the findings are annotations; its
temporary folder (`RUNNER_TEMP`) is the case's own, so that what a build leaves
there goes with the case. A check calls `nebensound-repo run` once for every
unit the plan starts the check for, the call the job of the check makes for
each unit, without a plan: like the job, it works out the versions it writes
itself. The version writer calls `nebensound-repo write-versions` once,
provided a unit of the plan selects it. A build calls `nebensound-repo build`
once for every unit the plan starts the build for and gives a version of the
run, after the version writers the unit selects, each through the tool, and
only when they passed, as the job of a build does. A publish target builds
every unit the plan gives a version of the run and that publishes there, the
same way, after `nebensound-repo setup --pinned <build>` has set up the
programs of its build, hands on what each build names as its outputs `artifact` and `path`
as an artifact of the run under that name, the file in a ZIP archive, as
`actions/upload-artifact` hands it on, and calls `nebensound-repo release`,
the call of `Publish`. Its GitHub API, the storage of the artifacts, the
OIDC provider of the run, crates.io, the index of crates.io and the container
registry are a double in the xtask,
answering plain HTTP on the loopback address, so that no request of a case
reaches the network and nothing is ever published. A case's `double.toml`,
which is not part of its repository either, says what the double holds when
the stage starts: the environment `stable` (`branches`, `every-branch` or
`protected-branches`, none without the table), the crates crates.io knows
with their versions (`cksum = "artifact"` for the checksum of the file the
case's build made), whether GitHub Pages is turned on (`[pages]`,
`enabled = false` for off) and the statuses the reads of a deployment answer,
one after the other and the last again and again (`statuses`, `succeed` by
default), and the tags of the image `case/case` the registry holds, each with
its digest (`[registry.tags]`), and the digest it answers every push of a
manifest with instead of the manifest's own (`[registry]`, `answered`). The
registry hands out its token for the token of the run alone, takes a blob
only under the digest of its bytes and a manifest only when it holds every
blob the manifest names. Where `assets` names what the releases hold after the
stage, they hold these files and no other, and each signature among them is one of
its asset for the public key of the cases. With `token = false` the run holds no token for
crates.io, with `oidc = false` it cannot ask for the OIDC token of the job,
with `signing-key = false` it holds no key to sign release assets with, where it
else holds one everybody knows,
with `artifact = false` nothing is built and no artifact handed on, and with
`pull-request = true` the builds and the stage run with the variables of the
run of a pull request, number 1. A case waits one second for a deployment
at most (`NEBENSOUND_PAGES_WAIT`), so that one that does not end is cancelled
without real minutes of waiting. None of them is handed the
plan: each works out the versions from the history of the case. The cases of
the Rust check, `cargo-package` and `cargo-release`
install the toolchains a case needs through rustup, and those of the Python
check the interpreter a case pins through uv, as the check and the build do in
a run. The cases of `cargo-release` build for the one
target of the register that is the machine's own, and add it to the toolchain:
in the gate `x86_64-unknown-linux-musl`; a machine the register lists no target
for refuses the build by name and the cases fail. The cases of
`docker` build, start and scan their images with the machine's Docker
and its Buildx, as the build does in a run: they need an `x86_64` Linux machine
with a running Docker daemon, as the gate's runner is; elsewhere the tool
refuses the build by name and the cases fail. So do the cases of `ghcr` that
build an image. Before the cases of each check and
build it sets up the programs the register names for it with `nebensound-repo
setup --pinned <name>`, what the call of a job does first: it installs the
pinned version of every program the check or build calls where it is missing
(for `cargo-package`, none), so that the cases do not depend on which checks
and builds ran before the xtask. A runtime one of those programs needs, such as the
Node.js of Stylelint, Prettier, markdownlint and Asciidoctor or the Ruby of
Asciidoctor PDF, is the one `nebensound-repo` finds: a pinned one in the tool's folder first, else the
computer's, when it is new enough for the programs. On a developer's computer
the setup goes without `--with-runtimes` and installs no runtime, so a missing
or too old one is installed only by `cargo xtask setup --with-runtimes` or with
a yes at the prompt. In a run on GitHub Actions, which is how the gate runs the
xtask, the setup goes with `--with-runtimes`, as the job's own call does: a
Node.js the runner image lacks or carries too old is installed in the version
the register pins, into the tool's folder, where `nebensound-repo run` finds it
and puts it in front of the `PATH` of the programs that need it. So the cases
pass whatever Node.js the image carries; one that is new enough is used as it
is. Ruby has no build in the register and is never installed: the cases of the
build `asciidoctor` need a Ruby on the computer, which the runner images
carry. A setup that fails is a problem of its own, and the cases still run with
the programs that are there.

A passing case needs every call to succeed. A passing case of a build also
needs every call of the build to name as its output `path` one regular file,
which the xtask reads from the file `GITHUB_OUTPUT` it gives each call, as a
step has one: a build hands on one file, whatever it built, and a path that
is missing, a folder or a link fails the case by name. A passing case of a
version writer also needs the writer to leave the files its `expected-files`
states, and no other change (see above). A failing case needs
one call to fail and the tool to print every finding the case names, so a call
that fails for another reason does not count.

The action `tool` is machinery of the workflow, and its cases do not lie under
`cases/`: the one step
that decides something before the tool exists, the one that fetches and
verifies the release's binary, is run by a test of the xtask
(`xtask/tests/tool_action.rs`) as a runner runs it, with stand-ins for Git, gh
and curl, against a case for every way it ends: the verified binary on each of
the three systems, a binary that does not verify, and every reason for a build
from source.

A call of the tool for a case gets only the variables a step on a runner has
too: `PATH`, `HOME`, the user, the locale, where Cargo, rustup and Go keep their
files, the proxy and certificate settings, and the `XDG_` folders. A variable
that steers a program, such as `CARGO_TERM_COLOR`, `RUSTFLAGS` or
`NODE_OPTIONS`, would otherwise make a case print something else locally than
in the gate. Beside them it gets `CI`, `GITHUB_ACTIONS` and `RUNNER_TEMP`, as in
a workflow run. Phase 0 runs with the name `case`, the default branch `main` and
the visibility that fits the audience the case declares, `private` for
`internal` and `customer` and `public` otherwise, so that a case gets no
finding for any of them.

What a call of the tool prints stands in the log behind a `|`, so that a
reader tells it from the xtask's own lines. In the gate the xtask is a program
`nebensound-repo xtask` starts, so everything it prints stands in a stretch in
which the runner processes no workflow command: neither the findings of a
failing case nor a name from a case start a command there, and what the xtask
itself finds is no annotation of the gate either, but a line of the log and the
failure of the step.

The cases run wherever the tool does, on Linux and macOS alike, except those of
`docker`, which need an `x86_64` Linux machine with Docker, and those of
`cargo-release`, which need a machine the register lists a target for (see
above), and two failing cases of `cpp`, which need Linux:
`a-helper-that-never-ran`, since a profile holds no build ID on macOS, and
`two-programs-with-one-build-id`, which sets that ID with an option Apple's
linker does not know. On macOS these two fail `cargo xtask check --all`.

`cargo xtask setup` calls `nebensound-repo setup` for this repository with the
tool of this commit, built from the package at the root of this repository
with the toolchain the tool pins, hands it every option unchanged (`--pinned`, `--with-runtimes`,
`--check`, the names of checks and builds), and exits with its exit code. The
cases take the pinned programs `cargo xtask check --all` sets up itself, and a
runtime from the computer or from `--with-runtimes`, which `cargo xtask check
--all` passes itself only in a run on GitHub Actions.

The cases are taken out of this repository's own checks with `[[exclude]]` and
a reason in [`.nebensound/repo.toml`](.nebensound/repo.toml): everything below
`cases`. A case of the Rust check is a whole Cargo package, the only way Rust
code can be excluded, and so is a case of `cargo-package` or `cargo-release`.
None of them belongs to the Cargo workspace at the root: its manifest excludes
everything below `cases`, so Cargo run inside a case finds the case and not
that workspace.

## Licence

Licensed under the [European Union Public Licence v. 1.2](LICENSE) (EUPL-1.2).
