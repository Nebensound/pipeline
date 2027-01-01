# Principles and trust model

The pipeline sees all code of every repository that calls it. It can change
that code, and it can place something into everything that is shipped. So it
has to be simple, so that it can be maintained and checked, and it has to be
safe. This page states the six rules every change is held against, the reason
for each, and what it protects. [`AGENTS.md`](../AGENTS.md) carries the same
rules in short.

The rules describe where the pipeline goes. Parts of it are older than the
rules; [What does not hold yet](#what-does-not-hold-yet) names each of them and
the issue that changes it, or says that none exists yet. Where another page of
the reference describes such a part, it describes the state of today.

## 1. A simple flow

A preparing job reads the declaration, decides which jobs start and hands on the
matrix for that. Every job runs the tool itself and works out what it needs from
the repository at the commit of the run; no plan is handed from job to job. The
checks run as a matrix of the same call: one job for all checks that
only read the repository's files, and one job for each check that runs code of
the repository. What can be put together is put together. Adding a check does
not add a special path to the workflow.

**Why.** A flow with few shapes can be read in one sitting. Every special path
is one more case to think through in each later change, and one more place
where a change can go wrong in every repository at once.

**Today.** `Declare` is the preparing job: it runs phase 0, reports the versions
and hands on the entries of the jobs of the checks and of the builds. Each of
those jobs is the same call of the tool with its entry and works out what it
needs itself, its versions included; `nebensound.yml` names no check and no
build. The builds start only when every job of the checks passed, and one
closing job, `Check`, gathers the run. `Publish` works out the versions itself.

## 2. Reading and executing are kept apart

A reading check runs only programs of the pipeline on the repository's files,
with configuration that is data. An executing check runs code of the repository:
build scripts, tests, an image build. The two never share a job. Only "passed"
or "failed" crosses from one job to another.

**Why.** Code of the repository can do anything inside the job it runs in:
change files, replace a program on the `PATH`, write into the log. A reading
check in the same job can therefore no longer vouch for its own result. Kept
apart, the reading checks hold whatever the code of the repository does.

**Today.** The reading checks of every unit run in one job, `Check files`, and
every executing check runs in a job of its own per unit, as the repository's
own checks (`cargo xtask check --all`) do in `Check xtask`; only passed or
failed reaches the closing job `Check`. The link check of the Markdown and the HTML check hands lychee only the
configuration the tool writes from the keys of `lychee.toml` it knows, and
reads `.lycheeignore` itself: no key can make lychee start a command, end
without checking, send a link to an address it does not check, or read
another file. The keys that choose which addresses are checked (`exclude`,
`include`, `scheme`) and `.lycheeignore` are carried over as the repository's
stated choice of what it leaves out, so they can still leave a link into the
repository unchecked. markdownlint reads no file of the repository but the ones
it lints: the tool reads its configuration from one file at the root, as data,
fails on a key it does not know, on one that names code or another file and on
every file it does not read, and hands markdownlint's library the rules of each
file (see [the tool](tool.md#the-configuration-of-a-linter)). Prettier is
handed the options the tool read as flags (see [the tool](tool.md#prettier)),
and Stylelint a configuration object the tool built, holding rules and options
that are data, and loads only the pinned packages, each named by its place in
the pinned install (see [the tool](tool.md#stylelint)). Asciidoctor reads no
configuration: it loads each document in the safe mode `safe`, with the
document's own folder as the base directory, which keeps every include inside
that folder, and a document can make it neither
load a package nor read from the network (see
[the README](../README.md#asciidoc)). ShellCheck and shfmt read none either:
ShellCheck runs with `--norc`, and shfmt gets the pipeline's style as flags,
so it reads no `.editorconfig` (see [the README](../README.md#shell)). Nor do
typstyle, which reads no configuration file at all, and the Typst compiler,
which runs with fixed flags and without its own variables, with no font of the
computer, and behind a proxy of the tool's own that refuses every request, so
that a document can make it fetch no package (see
[the README](../README.md#typst)). A Typst document is more than data, though:
Typst's language is a programming language, and the compiler interprets the
document, and a WebAssembly plugin the document loads from the repository,
inside its own sandbox; no flag of the pinned version turns plugins off.
Compiled this way, a document can read every file below its root, tracked or
not, for the root unit the folder `.git` included, and what it reads it can
print into the log and the annotations. It writes nothing but the one output,
outside the repository, reaches no network and starts no program. The job
that compiles it, `Check files`, holds a token that only reads and no secret,
and its checkout keeps no credentials. The lint of PlatformIO gets none of the
computer's `PLATFORMIO_*` variables, but reads every file a `platformio.ini`
names in `extra_configs`, one outside the repository included, and an error
quotes the line it is about; it runs in the same job. The other linters still
find and read the repository's configuration themselves.

## 3. All logic is Rust, in the tool, and tested

A step of a workflow or of an action is one call of the tool. There is no logic
in shell, in YAML expressions or in embedded scripts, beyond what a program that
is a library needs to be called. Python is used only where nothing else is
possible.

**Why.** Rust in the tool has unit tests, a coverage gate and memory safety, and
it runs the same way on a developer's computer. Shell in a workflow has none of
that: it is proven only by runs, and every caller runs it. The gate still
decides: a run on a developer's computer comes as close to it as is sensible,
says in its first line that its result can differ, and can differ through
settings that come as files, such as a rustup override on the checkout or
Cargo's configuration files, which the tool does not neutralise.

**Today.** The checks for AsciiDoc, C and C++, CSS, Dockerfiles, the examples of an environment
file, HTML, JSON, Markdown, the flows of Node-RED, `platformio.ini`, Python, Rust, shell scripts, TOML, Typst and YAML run from the tool, each job of the checks as one call, and
so do the builds `asciidoctor`, `cargo-package`, `cargo-release`, `docker`, `esphome`, `node-red`, `platformio`, `static` and `typst`
with the version writers `cargo` and `asciidoc`, each job of the builds as one call. Phase 0, the release stage
in `Publish` and every other step of `nebensound.yml` are one call of the tool
each, beside the steps of GitHub's own actions that check out the repository,
keep the Cargo cache under the key and the paths the tool computed, and upload
and fetch the products of the builds; a test of the xtask holds every step to
that. The Python
check runs Python in three places, each because only the interpreter can
answer: whether pytest imports, whether a file holds a statement, and whether a
package of the wheel imports. The action `tool`, which every job runs, is the
one exception: it gets the tool, so it cannot call it. Its step that fetches
the release's binary holds only what cannot be done without the tool: name the
archive of the runner's system, find the release on the pipeline's commit, ask
whether `gh` can verify, fetch the archive, verify it and unpack it. A test of
the xtask runs that step against cases of its own. The fingerprint and the
build from source, for a commit that carries no release, are shell as well.

## 4. External programs are the exception and are started from the tool

What can sensibly be done in Rust inside the tool is done there. Where an
external program is used, it is a standard tool: one that is very widely used
and maintained. Every external program, action and package stands in one list,
with its exact version and a digest, in a form an automatic updater reads. So it
is always clear what is used and what needs an update or a replacement. For the
language's own toolchain the verification of its installer counts as the
digest: the register pins the coverage toolchain of the Rust check by its exact
name, and rustup checks what it downloads. Which program the tool may start,
and which check or build may start it, is one rule, stated in
[`AGENTS.md`](../AGENTS.md#the-tool) and [the README](../README.md#what-it-is).

**Why.** Each external program is code the pipeline trusts with every
repository. One list makes that trust visible, lets an updater raise it, and
shows at once what to replace when an upstream stops.

**Today.** The programs of the checks stand in the register, each with its
version and the digest of every download, and the tool refuses a download
without that digest. Dependabot does not read the register. Actions are pinned
to a major version. The Dependabot file of the repository covers the actions of
the workflows, not those used inside the actions under `.github/actions/`. Git,
curl, Cargo, rustup, Docker and Clang come from the runner image, unpinned, and so
does `gh`, with which the action `tool` verifies the release's binary, at
least in version 2.93.0. The
image build's BuildKit and Trivy stand in the register and nowhere else; the
database Trivy scans with is fetched in every run and pinned nowhere, and so is
the advisory database cargo-deny holds the dependencies of the Rust check
against.

## 5. One rule per kind of problem

A case that was not thought of is answered by a rule that removes its kind, not
by a special case on top. A pull request that adds a second exception to the
same rule stops and asks for the rule.

**Why.** Exceptions pile up, and each one has to be known to every later change.
A rule that removes the kind of problem has to be known once.

**Example.** Text from the repository can start a workflow command in a
step's log: a file name or a finding that holds a line break followed by `::`,
that starts with `::`, or that holds `##[` anywhere, and the runner reads more
forms still. Rewriting such text at every place that prints it mirrors the
runner's parser, and every form it misses starts a command. The rule that
removes the kind: only the pipeline's own code writes workflow commands, and
everything that comes from a program or from the repository is printed while
the runner's command processing is stopped, with a random token for each
stretch that no program is given; the tool resumes it only to write its own
commands. Nothing is rewritten for the sake of commands. In a job that runs
code of the repository, that code can do more than print, such as write the
runner's files, so there the stopped stretch is a second line behind rule 2,
not the only one.

**Today.** The YAML check drops a list of
actionlint messages, which grows with each addition GitHub makes to the
workflow syntax.

## 6. What the pipeline protects

Secrets and write permissions reach only what has been merged. No job that runs
code of the repository gets a secret or a token that can write, and no step that
holds a secret or such a token compiles or starts code of the repository.

A check cannot protect its result against the code it checks; the review of the
change does that. Annotations are a reading aid, not proof.

**Why.** A pull request is code nobody has accepted yet. Whatever runs it must
not be able to publish, to tag, or to reach a credential. After the merge the
code has been reviewed, and only then may a job with more rights act on it.

### The trust model today

The caller file in [the README](../README.md#calling-the-pipeline) hands the
workflow the repository's secrets (`secrets: inherit`): every secret of the
repository and every secret of its organization the repository may use, so
that a later part that needs a credential needs no change to the caller. A secret reaches a job only where the workflow names it, and
`nebensound.yml` names one, `RELEASE_SIGNING_KEY`, for one step: the call of the
release stage in `Publish`, which signs the assets of a
[signed build](calling.md#signed-release-assets) and compiles and starts no code
of the repository. No other job receives it, no job reads any other secret,
and no job that runs code of the repository ever does. A run of a
pull request from a fork gets none of them: GitHub hands the secrets only to
runs of the repository's own branches, and Dependabot's runs get only the
secrets kept for Dependabot.

Here the rule ends. GitHub hands a run of a branch of the repository itself
every secret that is not kept in an environment. A person who may push a branch
can change the caller file in that branch and name a secret there, with or
without the line `secrets: inherit`, because the caller file of the branch is
the one that runs. Principle 6 therefore protects against the code of a pull
request under a workflow that was reviewed; it does not bind a person with write
access who changes the workflow. What holds there is the review of every change
to a workflow, and keeping a credential that must not be reached from a branch
in an environment limited to `main`.

The workflow grants its jobs `contents: read`, and
one job asks for more:

| Job                                                            | Token                                          | Runs code of the repository                                                                                                                                                                                                |
| -------------------------------------------------------------- | ---------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Declare`                                                      | read                                           | No. The tool reads the files and the history; when the event does not name the visibility, phase 0 asks for it with the read token.                                                                                        |
| `Check files`                                                  | `contents: read`, set on the job               | No. It runs only programs of the pipeline on the repository's files, and starts no toolchain of a language.                                                                                                                |
| `Check <check> (<unit>)` for an executing check, `Check xtask` | `contents: read`, set on the job               | Yes: the Rust check, the Python check, the C and C++ check and `cargo xtask check --all`. The jobs of the Rust check and `Check xtask` save the Cargo cache they restored, which only the same entry restores again.       |
| `Build repository`, `Build component`                          | `contents: read`, set on the job               | Yes: the builds compile the code, start what they built and build images, a build with targets in one job per target. They start only when every job of the checks passed.                                                 |
| `Check`                                                        | read                                           | No. It gets the tool and gathers results.                                                                                                                                                                                  |
| `Publish`                                                      | `contents: write`, after a push to `main` only | No. It runs the tool, fetched or built without the cache, with Git and curl, and gh, which only reads, to verify a fetched tool; it uploads the builds' archives, crates and images, deploys their sites, and starts none. |

The table holds for a caller, which pins the workflow. In this repository the
gate calls the workflow at its own commit, so on a pull request every job runs
code of the pull request: the tool is built from its source and every step is
its own. Each of those jobs asks only for the read token. On a pull request
from a branch of this repository the workflow of that pull request is the one
that runs, so it could name any secret the repository may use. None does but
`Publish`, which runs on no pull request, for the one above: a test
holds that for `nebensound.yml` and its actions, and the review of the change is
what holds it for the pull request.

Every job of a caller gets the tool the same way: where the pinned commit
carries a release of the pipeline, the release's binary for the runner's
system, verified with `gh release verify-asset` against the attestation GitHub
signs for the immutable release, and never taken from a cache. That proves that
the file is an asset of exactly that release and that its tag stood on that
commit; it does not prove what the binary was built from, which rests on the
pipeline's own builds and Publish. gh gets the job's token for it, in `Publish`
the one that can write, and only reads with it. Where no release carries a
binary for the job, the tool is built from the pipeline's source as in this
repository, with a warning that names why, and a binary that does not verify
fails the job.

So on `main` today, no job that runs code of the repository holds a token that
can write, and the one job that can write runs only after a push to `main`, when
the change has been merged and every check has passed.

That job also asks for `id-token: write`, `pages: write`, `packages: write`
and `actions: read`.
A unit that publishes to `pages` has its site deployed by the tool: it asks the
runner for the job's OIDC token and hands it to GitHub Pages as the proof of
where the deployment comes from, together with the number of the build's
artifact, which GitHub reads itself. Nothing of the site is fetched or started
in the job. When the run publishes to crates.io, it runs in the environment `stable`, and a third-party
action, `rust-lang/crates-io-auth-action`, pinned to a full commit SHA,
exchanges the job's OIDC token for a token of Trusted Publishing that
crates.io accepts for 30 minutes and that the action revokes when the job
ends. crates.io ignores the branch and the event of the token, so what binds
an upload to `main` is the environment: the crate's configuration on crates.io
names it, and the tool refuses to upload unless the repository limits it to
`main` and nothing else. The token reaches only the step that runs the tool,
which reads the crate as data and starts nothing of it, and no step of the job
installs a toolchain or starts Cargo: every step may ask for the job's OIDC
token, so in such a run the tool is the verified binary of the pipeline's
release and nothing is built from source; where there is none, the job fails
before anything is written. A unit that publishes to `ghcr` has the layout its
build handed on pushed by the tool with the token of the run
(`packages: write`): the layout is read as data, never unpacked or loaded,
every blob is held to its digest, and the token goes to the registry's host
alone. Every checkout of the
workflow leaves no credentials behind (`persist-credentials: false`). The caller
grants more permissions than any job asks for, so that later parts need no
change in every repository (see [Calling the workflow](calling.md#permissions));
no job uses them today.

The jobs of the checks hold no secret and no token that can write, in every
repository and for every pull request, a fork's included, whatever the
repository's settings for forks: each asks for `contents: read` only, and the
workflow hands none to a step of theirs. Whether a fork's run
waits for a maintainer's approval is the repository's setting (this
repository's is in
[its settings](repository-settings.md#workflow-runs-from-forks)); the workflow
uses no `pull_request_target`. A cache a pull request's run saves is seen only
by the runs of that pull request.

## What does not hold yet

What differs today, and the open issue that changes it. Where no issue exists
yet, it says so.

- **The action `tool`** holds logic in shell (rule 3): the step that fetches
  the release's binary, which cannot be anything else, and the fingerprint and
  the build of the tool from source, for a commit that carries no release. No
  issue exists yet for the fingerprint and the build.
- **Linters read their configuration themselves** (rule 2). markdownlint,
  Prettier, Stylelint, clang-format and the link check get their configuration
  from the tool,
  and so does the Rust check's cargo-deny.
  The other linters find the repository's configuration and read it, and some
  of their ways load code of the repository: a configuration file in
  JavaScript, a plugin, a module a configuration extends. Hadolint,
  actionlint, the Dockerfile formatter and Ruff: #202. Taplo's formatter finds
  the repository's `taplo.toml` at the root itself; it becomes a library linked
  into the tool with #184. Pyright gets the configuration the tool wrote, but
  that keeps an `extends`, which Pyright follows to another file; no issue
  exists yet.
- **A linter follows a link it comes to by itself** (rule 2). The tool reads
  no file of the repository through a symbolic link and hands none on, but a
  program it starts can come to a file by itself and follow a link there to a
  file outside the repository: lychee to the target of a local link with a
  fragment, actionlint to the metadata of a local action or a local reusable
  workflow, `taplo lint` to the schema a TOML file names (`#:schema`) and its
  `$ref`s, Taplo's formatter to `taplo.toml`, dockerfmt to `.editorconfig`,
  Asciidoctor to a file a document includes and an image it embeds, Typst
  to a file a document includes, imports or reads and an image it shows: #279.
  lychee and `taplo lint` also open a file that a checked file names by an
  absolute address (`file:///…`), which needs no link: #280.
- **A program of a reading check runs without a limit of time or memory**
  (rule 5). The tool waits for every program it starts until it ends, so the
  content of a repository decides how long a reading check runs. A document
  can make Asciidoctor run until the job's limit ends it, a document that
  includes itself twice for one, a Typst document can keep the compiler busy
  as long, and the run then ends without a finding that names the check or the
  file: #333. Nor does the tool limit the memory a program of a reading check
  takes, so the content of a repository can make one take all the job has:
  #342.
- **The source of actionlint**, whose upstream stands still, and the growing
  list of its messages the YAML check drops (rules 4 and 5): #169.
- **The programs the tool may start.** The rule in
  [`AGENTS.md`](../AGENTS.md#the-tool) and the README names each program and
  who may start it, and uv, which provides the Python of the Python check, is
  pinned in the register. Git, curl, gh, Cargo, rustup, Docker and Clang, and further
  programs the workflow and its actions call, come from the runner image without
  a pinned version or digest (rule 4). No issue exists yet.
- **An option of Clang outside its documented interface** (rule 4). The C and
  C++ check counts a region of coverage for the file it lies in, and Clang lays
  the code of a system header's macro, such as the branch of `assert` a
  passing test never takes, into that header only with
  `-mllvm -system-headers-coverage`, an option of LLVM's code generation that
  Clang's documentation does not name. A Clang that no longer knows it builds
  no unit of the check at all, with a finding that says so; one that keeps it
  and changes what it does is caught by the passing case of the check whose
  test calls `assert`, which then fails in the gate:
  [#384](https://github.com/Nebensound/pipeline/issues/384).
- **The database the image build's scan uses** (rule 4). Trivy fetches its
  database of vulnerabilities fresh in every run, verified only by the digests
  the registry serves for its tag at that moment; it is pinned nowhere. Whether
  and how to pin it is open. No issue exists yet.
- **The advisory database of the Rust check** (rule 4). cargo-deny fetches the
  advisory database from GitHub in every run, without a credential, and nothing
  pins it. So the result of the Rust check depends on the day, as the image
  build's does: a pull request can fail for an advisory published since its
  last run, without a change of its own. Whether and how to pin it is open. No
  issue exists yet.
- **A library of the computer outside RubyGems** (rule 4). The PDFs of the
  build `asciidoctor` limit RubyGems to the Ruby's own gems and fail when it
  loaded a gem that is neither pinned nor part of the Ruby (see
  [the tool](tool.md#setting-up-the-programs)), but Ruby also finds a library
  in the folders of the site and of the vendor on its load path, without
  RubyGems, and such a library is not judged: #379.
- **A version of a bundled gem installed in place of the shipped one**
  (rule 4). A Ruby built with ruby-build or from source installs further gems
  into the folder of its bundled gems, and nothing there records which
  version it shipped. A second version there fails the PDF build of
  `asciidoctor`, but a version that took the place of the shipped one, with
  the shipped one removed, as `gem update` followed by `gem cleanup` leaves
  it, cannot be told from it and passes. No issue exists yet.
- **One list in a form an updater reads** (rule 4). The register pins programs
  with digests, but Dependabot does not read it, and `AGENTS.md` allows actions
  pinned to a major version, without a digest. The Dependabot file does not
  cover the actions used inside the actions under `.github/actions/`. No issue
  exists yet.
