# The phases

A repository calls one workflow, `nebensound.yml`, from one caller file. The
workflow runs in phases, one after another; each phase is one or more jobs. This
page describes the phases that are built, the names their jobs report under,
and what runs on a pull request and on a push.

## What is built

| Phase   | Jobs                                                                                                                                 |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| Declare | `nebensound / Declare`                                                                                                               |
| Check   | `nebensound / Check files`, `nebensound / Check <check> (<unit>)` for each executing check and unit, and `nebensound / Check xtask`  |
| Build   | `nebensound / Build repository` and `nebensound / Build component <name>`, each with `(<target>)` behind it for a build with targets |
| Summary | `nebensound / Check`, which gathers Declare, the checks and the builds                                                               |
| Publish | `nebensound / Publish`, after a push to `main` only                                                                                  |

Publish is the release stage on `main`: it writes the records of the versions
of a run, tags and releases, and no version is read from them. It publishes to
no target yet, and nothing is deployed. Those phases arrive one at a time, each
when it does something: a job that only existed to be green would report
success for work nobody did. Until a phase is built, no job stands in for it,
and this page does not describe it.

## Declare

The preparing job. `nebensound / Declare` checks the calling repository out
with its whole history and every branch and tag, runs the tool
`nebensound-repo` on it, reports the versions and hands on what the jobs after
it start from. It writes nothing and tags nothing. It is one call,
`nebensound-repo declare`, which does steps 2 to 7 below:

1. The tool comes from the same commit of this repository as the workflow
   ([`.github/actions/tool`](../.github/actions/tool)), and every job of the
   run gets it the same way. Where that commit carries a release of this
   repository, the job fetches the release's binary for its system
   (`nebensound-repo-<target>.tar.gz`), verifies it with
   `gh release verify-asset` against the release's attestation and runs it; a
   binary that does not verify fails the job, and nothing of it is cached.
   Where there is none, such as on a pull request or a push of this
   repository, on a pin between two releases or on a system the release has no
   binary for, or where `gh` is missing or older than 2.93.0 or the API has too
   few requests left to verify it, a warning names why and the tool is built
   from source, as before: kept in the cache under a fingerprint of its sources
   and the runner's image, so two jobs of the same tool and image share one
   build. Publish alone never takes it from the cache (see
   [Publish](#publish)).
2. Phase 0, as `nebensound-repo check` runs it, reads `.nebensound/repo.toml`,
   resolves it against the register and checks it against what Git tracks, and
   resolves the version of every unit from the history, holding the tags against
   it. It also holds the repository's name and default branch, which the action
   hands in from the event of the run, and the files every repository holds
   against the organization's conventions, as warnings, and every `TODO` and
   `FIXME` in the files against the rule that it names the issue that tracks
   it (see [Markers of open tasks](declaration.md#markers-of-open-tasks)). It
   is given the visibility GitHub shows for the repository, taken from the event
   or, where the event does not carry it, from the API, and holds the declared
   audience against it (see [Audience](declaration.md#audience)). It prints the
   resolved configuration, the annotated tree, every exception that takes
   effect with its reason, in one list (see
   [Exceptions](declaration.md#exceptions)), the findings, each as an
   annotation of the run, and a summary line.
   [The reference of the declaration](declaration.md) describes every field and
   every finding.
3. When phase 0 found no error, the version of every unit that carries one is
   reported, and on a pull request held against the records (see
   [The versions](#the-versions)).
4. When the versions passed, the plan is printed, as `nebensound-repo plan`
   prints it: every unit, with the checks started for it and the build it names,
   and the version of every unit that carries one, its current version and the
   version writers it selects. On a pull request the plan carries the versions
   of the table: each is the one the merge would get, with `-pr.<number>`
   behind it. The plan stays in the log: no job after Declare takes it, each
   works out what it needs itself. The plan also carries for whom the
   repository is meant.
5. On a pull request into `main` that changes the audience, the old and the new
   value are named in the summary of the run, as a notice and in the step
   summary.
6. Then every Rust package `[[exclude]]` takes out as a whole
   (`nebensound-repo excluded-packages`) is named in the summary of the run with
   its reason, as a notice.
7. Last the two matrices are handed on: the entries of the jobs of the checks
   and the entries of the jobs of the builds
   ([the tool](tool.md#the-entries-of-the-checks)). The units whose build is
   not `null` and that the plan gives a version of this run go on to the Build
   phase; a build whose register entry lists targets stands once per target,
   on the runner the register names for it. In a run off `main`, as after a
   push to a pre-branch, no unit builds.

The preparing job decides which jobs start. An error ends it where it is
found, in phase 0 or in the versions: nothing is handed on, no check runs,
nothing is built, and `nebensound / Check` fails and names the preparing job as
the place to look. A warning stops nothing.

### The versions

The text table of `nebensound-repo version` goes into the log of the
preparing job, and the same table as Markdown into the summary of the run, one
row per unit that carries a version:

| Column      | What it says                                                                                                             |
| ----------- | ------------------------------------------------------------------------------------------------------------------------ |
| Unit, Path  | Which unit, and where it lives.                                                                                          |
| Current     | The highest version the history gives a commit up to the commit at hand; `none` before the first commit that touches it. |
| This commit | The version of the commit at hand, `none` when the commit does not touch the unit.                                       |

[The reference of the declaration](declaration.md#versions) describes how each
value is resolved. The repository always carries a version, so the table always
has a row.

On a pull request the checkout is the merge commit GitHub builds for it, which
carries a message of GitHub's and contains the commits of the branch. The tool
therefore reads it as the commit the squash merge would put on the base
branch: one parent, the changes of the pull request, and its title and
description as the message, as they stand when the run starts. A merge commit
that lands the pull request with the same title and description comes to the
same versions. The column is called `This pull request` there, and each
version in it is the one that merge would get with `-pr.<number>` behind it,
such as `0.4.2-pr.17`; so is the current version of a unit the pull request
touches. It names artifacts and is never published.

On a pull request the versions are also held against the records: what a
release would need has a release already. A unit the pull request gives a
version that publishes to a registry, a target with `Dependencies by version`
in [the register](register.md#publish-targets), is followed through what its
package requires by path, as the version writer `cargo` follows it. Every unit
reached that the pull request does not touch must have a tag of its current
version; otherwise the preparing job fails with
[`unreleased-requirement`](declaration.md#unreleased-requirement), which names
the way out, in the log and in the summary instead of the table. Like every
error of the preparing job, it starts nothing after it: no check and no build
runs, and `nebensound / Check` fails. It runs here
because this job reads the history and the tags of the pull request as its
merge would put them on `main`. After a push to `main` nothing is held to it:
the merge has happened, and failing then would only leave `main` red. The
publish target of the private registry is not written yet, so it also fails by
name in `Check files` until it is.

When the read of the pull request's merge finds an error that phase 0 on the
commit at hand did not, such as a version the merge cannot be given, there is
no table either: the log and the summary list every finding, and the job
fails.

In a run off `main`, outside a pull request on any other branch or tag, such
as after a push to a pre-branch, `pre` or `pre-*`, no version is reported and
no table shown. The tool knows no branch and reads the first-parent line of
`HEAD` as the line of `main`, so it would give each own commit of the branch a
full version that `main` never gives. Outside a pull request only `main` gives
versions, and versions and pre-releases of pre-branches are not built yet, so
the job says that instead, as a notice and as a line in the summary of the
run: no version is resolved, nothing is built and nothing is published. The
tool decides it from the event and the ref the workflow hands it
(`NEBENSOUND_EVENT`, `NEBENSOUND_REF`).

## Check

### The jobs of the checks

The checks run as one matrix of the same call: every job is
`nebensound-repo job <entry>` with one entry Declare handed on, and works out
everything else from the repository at the commit of the run (see
[the tool](tool.md#the-entries-of-the-checks)). The register says on which side
a check is, and the workflow names no check:

- **`nebensound / Check files`**, in every run: every check that only reads the
  repository's files (`kind = "reading"`), in every unit the plan starts it at.
  It also fails, by name, for everything the run asks for that nobody has
  written yet: every check the tool does not run, and every build, version
  writer and publish target the tool does not carry out, so that a pull
  request says what is missing instead of passing without anyone having
  looked. It checks out the commit at hand and no history, and runs no code of
  the repository.
- **`nebensound / Check <check> (<unit>)`**, one for each check that runs code
  of the repository (`kind = "executing"`, today `rust` and `python`) and each
  unit the plan starts it at, such as `nebensound / Check rust (repository)` or
  `nebensound / Check python (component tools)`. The Rust check writes the
  versions before its package test, so its job checks out the whole history and
  reads the versions from it, on a pull request for its squash merge, as
  Declare does.
- **`nebensound / Check xtask`**, where `xtask/Cargo.toml` exists: the
  repository's own checks, `cargo xtask check --all` (`nebensound-repo xtask`),
  from the repository root with the toolchain the xtask pins (the
  `rust-toolchain.toml` in `xtask/`, else the one in the repository root); an
  xtask that pins none fails the job. This is where a repository's own checks
  run, as mandatory as the register's, without a workflow or a ruleset entry of
  their own. The xtask's code is Rust like any other, so phase 0 demands a unit
  that runs the `rust` check over `xtask/`.

A check runs once, at the outermost unit it is in force for. Each check covers
exactly the files `nebensound-repo files <check> <unit>` names: the unit's
files that the check covers, less what `[[exclude]]` takes out. Every job
first gets the tool as Declare does; built from source, it comes from the
cache Declare filled, and is built only when the cache misses. Then it sets up
the pinned programs of the checks it runs and runs them, each check in every
unit even when one before it failed, so one run shows every finding. A job
that starts Cargo keeps what Cargo downloads and what the dependencies built
in a cache, under a key and paths the tool computes, through GitHub's own
cache action. Every job of the checks holds a token that only reads, and none
gets a secret.

### Where a failed check is found

The finding is in the job of the check that failed, which stands red in the
list of the run, where it is written to the log and, where the check can point
at a file, as an annotation on it, shown on the pull request's Files tab and in
the summary of the run. `Check files` writes its log in one group per check
and a table of every reading check by unit into the summary of the run:
`passed`, `failed`, `not written yet`, or `not run` when its programs could not
be set up. The summary also lists every finding of each job with its place (see
[the output of a call](tool.md#the-calls-of-a-workflow-run)), so a reader sees
them all without opening the log, although GitHub shows ten error annotations
of a step at most. A failure of the preparing job is in `nebensound / Declare`, which lists every
finding. The closing job `nebensound / Check` does not repeat any of it (see
[The summary](#the-summary)).

## Build

### One job per unit that builds in this run

Every unit whose build the plan names, whose build the tool carries out and
that the plan gives a version of this run, in a run that is not one off
`main`, gets a job of its own, named
`nebensound / Build repository` for the repository and
`nebensound / Build component <name>` for a component, on `ubuntu-latest`. A
build whose register entry lists targets, such as `cargo-release`, gets one job
per target instead, on the runner the register names for that target, with the
target behind the name:
`nebensound / Build repository (x86_64-unknown-linux-musl)`. Each of them
builds for the target of the machine it runs on. The plan names the build of a
unit that carries a version of its own and generates no children (see
[the declaration](declaration.md#versions)), and gives a unit a version of the
run when the commit touches it. A unit the commit does not touch has no new
artifact to hand on and gets no build job, also where a version writer writes
its current version for a package that depends on it. A build the tool does not
carry out gets no job: it fails `nebensound / Check files` by name, and so
`nebensound / Check`.

The builds run as one matrix of the same call, as the checks do: every job is
`nebensound-repo job <entry>` with one entry Declare handed on (see
[the tool](tool.md#the-entries-of-the-checks)), and the workflow names no
build. A build job starts only when Declare and every job of the checks
passed: nothing is built from a tree whose checks failed. It checks the
repository out with its whole history, gets the tool as Declare does, and
makes its one call, which works out the unit's version of the run from the
history, on a pull request for its squash merge, as Declare does, and does
three things, each only after the one before passed:

1. **The programs** the register names for the build, set up in their pinned
   versions.
2. **The versions**, written with each version writer the unit selects, so
   that the manifest or the documents carry the version of the run. A version
   writer the tool does not carry out has already failed
   `nebensound / Check files`, so no build starts without its version.
3. **The build** over the unit's path. It builds the artifact once, tests the
   artifact itself and names it as the outputs `artifact` and `path` of the
   step.

A generic step after the call uploads that file as an artifact of the run,
under that name: a build hands on one file, whatever it built. An artifact
built from versions that were not written would
be the wrong one. Tests of the source belong to Check; the build tests what it
hands on. Every job of the builds holds a token that only reads, and none gets
a secret or a Cargo cache.

## The summary

`nebensound / Check` runs after Declare, every job of the checks and every job
of the builds, whatever their result, unless the run was cancelled. It only
gathers: it holds no finding and does not repeat which check or build failed.
It checks nothing out; it gets the tool as Declare does and calls it with the
results it is handed and the entries of the builds Declare handed on
(`nebensound-repo gather`).

When the run is cancelled, by a newer run of the same pull request or by
hand, `nebensound / Check` does not run, and GitHub ends it as cancelled: never
as failed, and never as skipped, which a ruleset would count as passed. Should
the cancel come while it is running already, GitHub, as its documentation
says, evaluates its condition again, finds it false and stops it, and it ends
as cancelled as well. A cancelled required check keeps a pull request from
merging until a newer run reports one.

It fails when the preparing job did not pass, naming it as the place to look,
and when any job of the checks did not pass: failed, was cancelled, or did not
run at all. When Declare passes, it always hands on the entry `Check files`, so
the jobs of the checks are never left out by design, and a ruleset would count
a skipped required check as passed. When nothing builds in this run, as in a
run off `main`, it says so; otherwise it fails when any job of the
builds did not pass or none ran. It passes only when Declare and every job of
the checks passed and every build the plan started passed.

## Publish

The job `nebensound / Publish` is the release stage on `main`. It runs after a
push to `main`, and on no other event or branch, once Declare and
`nebensound / Check` passed: nothing is released from a tree whose checks or
builds failed. It is the only job that asks for `contents: write`, and the only
one that asks for `id-token: write`, for the publish targets `crates.io` and
`pages`, `pages: write`, for the publish target `pages`, `packages: write`,
for the publish target `ghcr`, and `actions: read`, for the artifacts of the
run and the environment of `crates.io`. No job that runs code of the
repository holds any of them.

When the run publishes to crates.io, the job runs in the environment `stable`,
and otherwise in no environment: Declare hands on whether a unit that
publishes there gets a version of the run that is a full release (its output
`crates-io`), and the name of the environment is empty when none does, so
GitHub creates no environment in a repository that publishes nothing there. A
job that names an environment the repository does not have makes GitHub
create it, open to every branch, and the tool then refuses to upload (see
below). Where the environment requires reviewers, the whole job waits for
them, the tags and releases of the run included. In a run that publishes to
crates.io the job runs only the verified binary of the pipeline's release
and builds nothing from source: every step of the job may ask for its OIDC
token, which in that environment is what crates.io accepts. Where no verified
binary exists for the run, such as on a pin on a commit between two releases,
the step that gets the tool fails, naming why, before anything is written.
The job's limit of 30 minutes is the life of the token, whatever the run
publishes: the stage uploads all crates first and waits once for the index
afterwards, and starts no upload once 25 minutes have passed (see
[the tool](tool.md#the-publish-target-cratesio)). A deployment to GitHub
Pages, ten minutes at most, comes before the uploads and counts towards those
25 minutes.

Every unit the history gives a version of the pushed commit, that is, every
unit the pushed commit touches, gets its records: a tag on the pushed commit,
named as [the declaration](declaration.md#tag-names) names a unit's records,
and a GitHub Release of it.

| Unit           | Version on `main` | The release                     |
| -------------- | ----------------- | ------------------------------- |
| The repository | `X.Y.Z`           | A full release, and the latest. |
| A component    | `X.Y.Z`           | A full release, not the latest. |

Every merge into `main` is a full release: a version on `main` is never a
pre-release.

A unit the commit does not touch gets nothing, also where a version writer
writes its current version for a package that depends on it: a tag on the
pushed commit with that version would not stand on the commit the history
gives it, and phase 0 would report it as `conflicting-tag` in the next run.

The job checks the repository out with its whole history and every tag, gets
the tool, and calls `nebensound-repo release`, which does the rest, the
artifacts of the run's builds among it: the tool lists them and fetches the
ones a release takes itself, whatever number of them the run has
([the tool](tool.md#the-release-stage)). It holds no other logic. The tool
works in this order:

1. **Decide what to release.** Nothing is written yet. The tool reads the
   version of every unit from the history, as phase 0 does. When the tag of a
   unit already stands on another commit, the job fails here and names it,
   before anything is written: a version belongs to exactly one commit. When a
   newer record of the unit already holds the pushed commit, as after a re-run
   of an older run, the unit is left out with a sentence that says so, and the
   job stays green. For each unit to release it finds the previous record: the
   tag of the unit with the highest version below the one released, on a
   commit the pushed commit contains. For each unit to release that publishes
   to `release-assets` and whose release is not published already (one that
   is takes no archive, and asks nothing of the artifacts), it holds the
   artifacts of the run against what the release needs: every target of the
   unit's build has its artifact, which has not expired, every artifact of the
   build belongs to the version released and to the pushed commit and is for
   a target of the build, each by its name in the listing of the run, and only
   then each artifact the release takes is fetched, with its size and its
   digest checked against the listing, and holds exactly one plain file at
   the top of its archive, the archive, named for its target. Each archive
   of a signed build is signed then, with the key the job holds
   ([Signed release assets](calling.md#signed-release-assets)). Anything else
   fails the job here, each by name, before anything is written. Artifacts of
   other units or of other kinds are passed over and not fetched. For each
   unit to release that publishes to
   `crates.io`, it holds the same of the crate its build handed on and reads
   the crate as data, and then what an upload needs: the run holds the token,
   the environment `stable` is limited to `main` and nothing else, crates.io
   knows the crate under its name, the crate is the one of the unit's package,
   the version is above every version crates.io holds, and every version the
   crate requires is on crates.io or goes up earlier in the same run
   ([the tool](tool.md#the-publish-target-cratesio)). A pre-release
   is not uploaded, and the summary says so. For each unit to release that
   publishes to `pages` and whose release is not published already, the
   artifact of its build is in the listing of the run, not expired, and of
   the version released and the pushed commit, by its name alone, and the run
   can ask for the OIDC token of the job; nothing of the site is fetched
   ([the tool](tool.md#the-publish-target-pages)). For each unit to release
   that publishes to `ghcr` and whose release is not published already, it
   holds the same of the layout its build `docker` handed on, reads the
   layout as data, every blob held to its digest, and asks the registry
   whether either fixed tag of the image, its version or its commit, stands
   on another image ([the tool](tool.md#the-publish-target-ghcr)).
2. **Create the tags and the drafts.** The releases are read again first; a
   release that was published when the job decided and is not any more fails
   the job by name before anything is written, since its unit took nothing
   from its publish targets. For each unit, the tag on the pushed
   commit, a lightweight one, and the release as a draft, titled
   `<unit> <version>` (the repository by its name, such as `pipeline 0.4.2`),
   with notes GitHub generates against the previous record. A unit's first
   release carries one fixed sentence instead.
3. **The publish targets**, while the releases are drafts: an immutable release
   takes no file once it is published. For `release-assets`, every archive is
   attached to the unit's draft under its own name, and that of a signed build is
   followed by its signature. An asset of that name the
   draft holds already with the same digest is kept; one with another digest,
   or whose upload broke off, is deleted and the archive uploaded again. For
   `pages`, the site is deployed to the repository's GitHub Pages: the tool
   asks for the OIDC token of the job, creates the deployment from the
   artifact with the pushed commit and that token, as `actions/deploy-pages`
   does, and waits for it to end, ten minutes at most. One that ends in an
   error fails the job by name, and one that does not end in time is
   cancelled and fails it. The job gets no environment for it, so GitHub
   deploys to its default, `github-pages`; in a run that also publishes to
   crates.io the job runs in `stable`. Whether GitHub takes a deployment from
   the job without an environment, and in `stable`, only the first deployment
   in a repository shows ([the tool](tool.md#the-publish-target-pages)). For
   `crates.io`, every crate is uploaded with the registry's publish call, each
   after every crate of the run it requires, and the job waits a bounded time
   for the index of crates.io to list it with the checksum of the file. A
   call that fails here fails the job, and no release is published; what went
   up to crates.io before stands, and a re-run takes up from there. For
   `ghcr`, the image is pushed to the container registry: every blob the
   registry does not hold, then the manifest under the version, the commit
   and, for a full release, `latest`, and the registry has to answer each
   push of the manifest with the digest of the image the build tested. Every
   other target fails `nebensound / Check` before anything is built, so no
   unit that reaches Publish names one.
4. **Publish the releases.** Each draft is published as a full release, and
   marked as the latest release or not in the same call: GitHub honours that
   mark only there. When the published release shows that it is not
   immutable, because the repository has immutable releases switched off, the
   job writes a warning, which the summary of the run lists, and goes on.

A re-run completes what an earlier attempt left undone and changes nothing
else: a tag that stands on the pushed commit is kept, a draft the attempt left
is taken up with the archives it holds already, and a release published
already is left as it is. A re-run of Publish finds the artifacts of its run
only while they are kept: the builds keep them for 7 days, and a run can be
re-run for longer. A published release takes no archive, so a re-run after
that is still green and changes nothing. A draft not published yet still
takes them, so a re-run that has to finish a draft after the artifacts expired
fails, each archive named as missing because its artifact expired. The tool writes what it did into the log, and the summary of
the run lists every unit with its release, or the sentence why there is none.

Tags and releases are records. Publish reads them for what records answer, the
notes since the previous record and whether a newer one holds the commit, and
never for a version: the versions are resolved from the history, as for the
plan.

A release published with the workflow's token starts no workflow, so a caller
that listens to tags or releases is not started by Publish.

Of what another job wrote, only whether that job passed, whether the run
publishes to crates.io, and the artifacts of the builds reach Publish: it takes
no other job output, reads the versions from the
history itself, and gets the tool itself: the verified binary of the release
on the commit the caller pins, as every job does, or else a build from the
source of the pipeline at that commit, without the cache
([`.github/actions/tool`](../.github/actions/tool) with `cache: "false"`). Every
job of a branch may write the cache, a job that runs code of the repository
among them, so nothing in it is to run with a token that can write. The
artifacts are the products the builds tested, and Publish takes them as data:
the tool fetches the ones a release takes, holds each against the version and
the commit of the run and uploads it, and never starts one. What does run with that token is the tool, the Rust
crates it is built from, as its `Cargo.lock` pins them, and the toolchain its
`rust-toolchain.toml` names. It is built with its default features alone,
which leave out the terminal interface (`ui`). The token goes to the step that
fetches the released binary, whose gh only reads with it, and to the one step
that calls the tool, which hands it to curl on curl's standard input, never on
a command line. The tool sends it to the API of GitHub, and to the container
registry's host alone to fetch the registry's token for a push: it asks the
API for an artifact's archive without following the redirect, and fetches the
`https` address the redirect names without the token. When the run publishes to crates.io, the step
before that one runs `rust-lang/crates-io-auth-action`, pinned to a full commit
SHA, which exchanges the job's OIDC token for a token of Trusted Publishing
that crates.io accepts for 30 minutes and revokes it in its post step when the
job ends. That token reaches only the step that calls the tool, as
`CRATES_IO_TOKEN`, and the tool hands it to curl the same way. The key that signs
the assets of a signed build, a secret of the organization, reaches that step
alone as well, as `RELEASE_SIGNING_KEY`: the tool signs with it itself, and
writes nothing of it into a file, a command line or the log. No step of
Publish installs a toolchain or starts Cargo in such a run: the crate is the
file the build packaged and tested, Cargo, run in the repository's tree, would
obey files of the repository that name programs to start, and the tool is the
verified binary of the release.

## Check names

Every job reports under a name in two parts, `nebensound / Check`: GitHub names
a job of a called workflow after the job that calls it and then the job in the
called workflow.

- **The first part** is the job in the caller file. It is `nebensound` in every
  repository, which is why the caller file is the same everywhere and gives the
  job no `name` of its own.
- **The second part** is the job in the central workflow. The pipeline fixes it.

A ruleset requires a name in both parts. Of the names a run reports today, it
requires `nebensound / Check`, and only that one: the jobs of the checks and of
the builds change with the repository, so a ruleset that required one would
block a pull request when its check or unit goes away or is renamed, and the
preparing job, Declare, the jobs of the checks and the jobs of the builds are
all part of what `Check` sums up: when one of them fails, `Check` fails. A new
name is not taken for it: every version of the workflow reports
`nebensound / Check`, so a caller pinned to an older version still reports the
one name a ruleset requires. `nebensound / Publish` runs after the merge, on
`main`; on a pull request it is skipped, and a ruleset counts a skipped check
as passed, so requiring it would add no signal.

## The events of a run

The caller file starts the workflow on every pull request, when it is opened,
synchronized, reopened or edited, on every push to `main`, `pre` and `pre-*`,
once a week on the schedule, and by hand:

```yaml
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
```

A pull request and a push to `main` run the same jobs, Declare, the checks, the
builds and the closing `Check`, with the same steps, and a push to `main` runs
Publish after them. The versions depend on the event: on a pull request Declare
shows the version the merge would get with `-pr.<number>` behind it; the build
jobs and the job of the Rust check read the same versions from the history and
the pull request themselves, and write and build with them. A pull request into a pre-branch is a pull request like any
other: it gets the checks, the version with `-pr.<number>` behind it and the
builds, so what lands on a pre-branch was built before.

A run of `edited` is a run like any other: every job runs, as after a push to
the pull request, since a ruleset counts a skipped required check as passed. It
starts on every change of the title or the description, from which the version
shown is read, and when GitHub moves an open pull request onto `main` because
the pre-branch it went into was deleted at its landing. That costs a full run
per edit of the title or description, and the newer run cancels the one still
going.

A push to a pre-branch runs Declare and Check as a push to `main` does.
Versions and pre-releases of pre-branches are not built yet, so Declare
reports no version and says so, as a notice and as a line in the summary of
the run, no unit builds, `Check` says so and passes on Declare and the checks
alone, and Publish does not run: nothing is published. The job of the Rust check reads
the history as a push to `main` would, so its package test writes the versions
phase 0 reads into its own checkout, packages and puts the files back, as on
`main`; no job reports those versions in the summary or builds with them.

A scheduled run starts every Monday at 04:23 UTC on the commit at the head of
`main`. Between two runs at the same pin, the runner image, the actions pinned
to a major version and the data of the day can move, and a weekly run finds
that in a repository nobody touches. In a public repository GitHub switches the
schedule off after 60 days without activity, which scheduled runs do not count
as; it runs again once someone enables the workflow or pushes. It runs every job a push to `main` runs
but Publish: Declare, the checks, and the builds by the rules of a push, so a
unit that gets a version in this run is built, and `Check`. Nothing is
published, since Publish runs only after a push to `main`. A run started by
hand is a scheduled run of the branch it is started on: on `main` it runs as
the scheduled run does; on any other branch or a tag it is a run off `main`,
as after a push to a pre-branch, and resolves no version, builds nothing and
publishes nothing. Neither run takes inputs.

A newer push or edit of a pull request cancels its run that is still going:
only the newest state of a pull request counts. When two runs of one commit
overlap, as after a push and an edit of the description close together, the
pull request lists the checks of both: every job of the older run as cancelled,
those that never started among them, a matrix that never started under the
unexpanded name `nebensound / matrix.job`, and the results of the newer run
beside them. No failure is left behind by the older run, and a required check
counts only the newest run of the workflow for the commit, so the newer run's
`nebensound / Check` decides. A run after a push, to `main` or to a pre-branch,
is never cancelled. It waits in the one queue of the repository, the release
queue, until the run before it has finished, so the runs after two merges
publish in the order of their pushes and with two different versions, and a run
that waits is never replaced by a newer one. A scheduled run and a run started
by hand join a group of their own per repository, outside the release queue:
they never hold up a release and are never cancelled either. The workflow sets
this itself, in its `concurrency`: a pull request's group cancels and keeps one
run waiting, the release queue and the group of the scheduled runs each keep up
to 100 runs waiting and cancel none, and a run beyond that is cancelled. GitHub
gives the waiting runs their turn in the order in which they began to wait, and
since a run may begin to wait a moment after it was started, it does not
guarantee that order. Should two runs swap places, the versions stay what the
history gives each commit; the older run then finds its commit held by the
newer release and releases nothing (see [Publish](#publish)).

The caller's job grants `contents: write`, `pull-requests: read`,
`id-token: write`, `packages: write`, `attestations: write`,
`deployments: write`, `pages: write` and `actions: read`, and hands on the
repository's secrets, of which Publish alone reads one, the key that signs release
assets. Only Publish asks for more than a
read token,
`contents: write`, `id-token: write` for crates.io and GitHub Pages,
`pages: write` for GitHub Pages, `packages: write` for the container registry,
and `actions: read` for the artifacts of the run and for crates.io: every other job reads the
repository and writes nothing
back, and so does every job of a pull request. The caller grants what the
planned parts need, since a permission added to it later would mean a change
in every repository (see [Calling the workflow](calling.md#permissions)).

This repository calls the workflow the same way, with one difference: its own
caller runs the workflow at the commit under test rather than at a pinned
version, so a change to the pipeline is checked by the pipeline it changes.
