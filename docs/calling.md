# Calling the workflow

What a repository needs to know when it starts calling `nebensound.yml`, and
that the workflow's reference does not state elsewhere. The caller file itself
is in [the README](../README.md#calling-the-pipeline); what runs and under which name is
in [the phases](phases.md).

## Pinning

The reference in the caller file is pinned to an exact version: the tag of a
release of this repository, `vX.Y.Z`. Every merge to `main` is a release, and
`v0.1.0` is the first meant for callers. A release cannot be changed once it is published, and
the organization's ruleset [`version-tags`](organization/README.md#version-tags)
keeps its tag from being moved or deleted, so the tag names one commit for good:

```yaml
jobs:
  nebensound:
    uses: Nebensound/pipeline/.github/workflows/nebensound.yml@v0.1.0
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

Every job of the run fetches the binary of the release on the commit the tag
stands on and verifies it (see [the tool](tool.md#layout)). A branch name or a
shortened SHA is not a pin. Dependabot's entry for `github-actions` keeps the
pin out of its group, so that every raise of it is a pull request of its own
(see [the Dependabot policy](register.md#dependabot-policy)).

`nebensound-repo init` writes the tag of the release it belongs to: a binary
from the archive of a release prints that release's version (see
[The tool on a computer](../README.md#the-tool-on-a-computer)). A tool built
from source prints `0.0.0`, and the build of a pull request or a pre-release
carries more than three numbers; neither belongs to a release, so `init` writes
in place of the tag a reference that no branch, tag or commit can have, with a
`TODO(init)` marker as the comment of the line (see <!-- nebensound:allow(todo) names the marker init writes -->
[the tool](tool.md#switching-a-repository-to-the-pipeline)). The run fails on it
at once, and `check` reports it as
[`unresolved-init-marker`](declaration.md#unresolved-init-marker).

A caller pinned to the full 40-character SHA of a commit keeps working as it is:
its jobs fetch the binary of the release on that commit in the same way, and
build the tool from source where the commit carries no release. Nothing changes
for it until its pin is raised; raised to the tag of the same release, it runs
the same.

## When it runs

The caller file starts the workflow on a pull request when it is opened,
synchronized, reopened or edited, on a push to `main`, `pre` or `pre-*`, once
a week on the schedule, and by hand:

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

`edited` is there for two reasons. The version a pull request shows is read
from its title and description, so a run follows every change of them. And
when a pre-branch is deleted at its landing, GitHub moves every open pull
request into it onto `main` as an edit of its base, which starts no run without
`edited`. The branches `pre` and `pre-*` are named from the start, so that the
caller file does not change when the versions and pre-releases of pre-branches
are built. Until then a push to one is checked as a push to `main` is, shows no
version, builds nothing and publishes nothing (see
[the phases](phases.md#the-events-of-a-run)).

The schedule starts a run every Monday at 04:23 UTC, the same line in every
caller, away from the full hour, when GitHub starts the most scheduled runs and
delays them. The run checks the head of `main` as a push to
`main` does and builds what gets a version, publishes nothing and stays out of
the release queue, so a repository nobody touches still learns within a week
when the runner image, an action pinned to a major version or the data of the
day moved under it. GitHub switches a schedule off in a public repository after
60 days without activity in it, and scheduled runs do not count as activity; the
schedule runs again once someone enables the workflow or pushes. `workflow_dispatch` starts the same run by hand, without
inputs, on the branch it is started on; on any branch but `main` it resolves
no version and builds nothing, as a push to a pre-branch.

## Permissions

The caller file keeps `contents: read` for the workflow and grants its job
`contents: write`, `pull-requests: read`, `id-token: write`,
`packages: write`, `attestations: write`, `deployments: write`,
`pages: write` and `actions: read`: everything the planned parts of the
pipeline need, and more than today's jobs ask for: `attestations: write` for
the attestations of an image, for example.
Every job of `nebensound.yml` asks only for what it needs, so a permission no
built job needs is asked for by none. Today only the job `Publish` asks for
more than a read token: `contents: write` to write tags and releases after a
push to `main`; `id-token: write` for the OIDC token of the job, which the
publish target `crates.io` exchanges for a token of Trusted Publishing and
the publish target `pages` hands to GitHub Pages as the proof of where a
deployment comes from; `pages: write` to create a deployment of GitHub Pages;
`packages: write` to push an image to the container registry; and
`actions: read`, to fetch the artifacts of the run's builds and to read the
environment `stable`. Every other job, and every job of a pull request,
keeps a read token (see [the phases](phases.md#the-events-of-a-run)), and none
of them runs with a permission of a deployment.

The caller grants more because the two directions do not cost the same. A
called workflow never gets more than its caller grants, and when one of its
jobs asks for more, GitHub refuses every run of that caller, pull requests
included. A permission added to the caller later would therefore mean a change
in every repository that calls the workflow, while one granted too much can be
taken out later without breaking a caller.

## Secrets

The job hands the workflow the secrets of the calling repository
(`secrets: inherit`), so that parts that need a credential, such as the
credentials of a registry, need no change to the caller file. A called
workflow sees a secret only when its caller hands it on, and a job sees one
only where the workflow names it. `nebensound.yml` names one,
`RELEASE_SIGNING_KEY`, for one step: the call of the release stage in the job
`Publish`, after a push to `main` (see
[Signed release assets](#signed-release-assets)). No other job receives it, and
no job reads any other secret. A run of a pull request from a fork gets none of
the repository's secrets at all; GitHub hands them only to runs of the
repository's own branches. A job that runs code of the repository never reads
one (see [the trust model](principles.md#the-trust-model-today)).

## Publishing to crates.io

A unit that publishes to `crates.io` (the presets `rust-library-public` and
`rust-library-public-package`) has its crate uploaded by the job `Publish`
with a token of Trusted Publishing: one that crates.io gives that job alone,
for 30 minutes, in exchange for the job's OIDC token. The pipeline holds no
token for crates.io, and the repository needs no secret for it. What is set up
once, by hand:

1. **The first version of each crate, by hand.** Trusted Publishing cannot
   create a crate, so the release stage stops, by name and before anything is
   written, for a crate crates.io does not know. Publish its first version
   with `cargo publish` from a computer, then set `minimum-version` of the
   unit above the highest version on crates.io, so that the versions of the
   history count on from there; the release stage stops, naming
   `minimum-version`, for a version that is not above it.
2. **The Trusted Publishing configuration of each crate**, in the crate's
   settings on crates.io: the repository (`<owner>/<name>`), the workflow
   file `nebensound.yml`, which is the caller file
   `.github/workflows/nebensound.yml`, not the central workflow, and the
   environment `stable`. crates.io accepts a token only for that repository,
   file and environment, and ignores the branch and the event, so the
   environment is what binds an upload to `main`.
3. **The environment `stable`** in the repository's settings, with its
   deployment branches set to selected branches, and `main` the one branch.
   The release stage reads it and refuses to upload when it does not exist, is
   open to every branch, is limited to the protected branches (which branches
   those are it cannot see), or admits anything but `main`. Required reviewers
   are optional; where the environment has them, the whole job `Publish`
   waits for them, the tags and releases of the run included. The job runs in
   that environment only in a run that publishes to crates.io, and in no
   environment otherwise, so a repository that publishes nothing there gets
   none created.
4. **"Trusted publishing only"** in the crate's settings on crates.io,
   recommended: crates.io then refuses every upload with a token of a person,
   so the crate goes up only through this job.
5. **A pin on a release.** In a run that publishes to crates.io, `Publish`
   runs only the verified binary of the pipeline's release and fails, by
   name, where there is none, as on a pin on a commit between two releases.

The crate in a run's artifact has to be the unit's: its name is the
`package.name` of the unit's `Cargo.toml`, spelt as crates.io holds it. The
job `Publish` has a limit of 30 minutes, the life of the token of Trusted
Publishing, and starts no upload once 25 minutes have passed: a run that
stops there has uploaded what it could, and its re-run takes up from there.

A long-lived token for crates.io is no longer needed once every crate of an
organization is published through this target. Revoke it then, on crates.io
under the account's API tokens, and remove it from every secret it was kept
in.

## Publishing to GitHub Pages

A unit that publishes to `pages` (the presets `asciidoc-site` and
`static-site`) has the site its build handed on deployed to the repository's
GitHub Pages by the job `Publish`, after a merge to `main`. A pull request deploys nothing: `Publish`
runs only after a push to `main`. The tool makes the deployment itself,
through the API of GitHub, with the requests `actions/deploy-pages` makes: it
asks the run for the OIDC token of the job, creates the deployment from the
artifact of the build with the commit and that token, and reads its status
until it is done or ends in an error, for ten minutes at most. A deployment
that ends in an error fails the job by name, and one that does not end in
time is cancelled and fails it as well; no release is published then, and a
re-run deploys the site again. What is set up once, by hand:

1. **GitHub Pages turned on**, in the repository's settings under Pages,
   with **GitHub Actions** as its source. Without it GitHub refuses the
   deployment, and the job names the setting.
2. Nothing else. The repository needs no secret and no workflow of its own
   for its site; the caller file grants `pages: write` and `id-token: write`
   already. The job runs in no environment for the site: the tool names
   none, so GitHub deploys to its default environment, `github-pages`.
   In a run that also publishes to crates.io the job runs in `stable`, and its
   OIDC token says so. That GitHub takes a deployment from this job, without
   an environment on the job and in `stable`, is shown by the first
   deployment in a repository that adopts the target (see
   [the tool](tool.md#the-publish-target-pages)).

A repository has one site: a second unit that publishes to `pages` fails
`nebensound / Check files` by name. The site's custom domain and its
visibility are settings of the repository as well, and the pipeline leaves
them alone.

## Publishing to the container registry

A unit that publishes to `ghcr` (the presets `rust-service` and
`python-service`) has the image its build `docker` built and tested pushed to
the GitHub Container Registry by the job `Publish`, after a merge to `main`.
A pull request pushes nothing: `Publish` runs only after a push to `main`.
The tool pushes the layout the build handed on, unchanged, with the token of
the run, which the job asks for with `packages: write`; the caller file grants
it already, and no secret is used. Nothing is set up beforehand: the first
push creates the package.

Each unit has an image of its own, named after the repository, all in small
letters:

| Unit           | Image                                           |
| -------------- | ----------------------------------------------- |
| The repository | `ghcr.io/<owner>/<repository>`                  |
| A component    | `ghcr.io/<owner>/<repository>/<component name>` |

Every image gets the tag of its version, `X.Y.Z` without the unit's prefix,
and of the commit it was built from, `sha-<the full SHA>`; both are written
once and never moved. A full release also moves `latest`, which a pre-release
never does. The tag `pre` for the newest pre-release of the branch `pre`
comes with the versions of pre-branches
([#394](https://github.com/Nebensound/pipeline/issues/394)). A repository
whose name a registry does not take for an image, such as `.github`, fails the
job by name. A tag that the registry holds on another image stops the job by
name before anything is written: delete that version of the package when
nobody pulled it, and re-run the job, or raise `minimum-version` of the unit
past it.

When `Publish` fails after it pushed an image, re-run the failed job alone:
it takes the same artifact again and completes the release, which until then
can be a draft while the image already carries its version tag. A re-run of
all jobs builds the image again under another digest, and the job then stops
at the version tag of the first image; the ways out are the same as above.
What completes such a release is not ruled yet
([#395](https://github.com/Nebensound/pipeline/issues/395)).

The pipeline leaves the visibility of an image alone. A new package is
private. The label `org.opencontainers.image.source`, which the build writes,
links it to the repository before its first push, so the package inherits the
repository's access permissions, but not its visibility. To make an image
public, open the package under the organization's **Packages**, go to
**Package settings**, and choose **Change visibility** in the **Danger Zone**.
A package that is public cannot be made private again; what visibility the
members of an organization may choose for a new package is set under the
organization's **Settings**, **Packages**.

The image's SBOM and its provenance are not written yet
([#391](https://github.com/Nebensound/pipeline/issues/391)). The job pushes
no image to another registry; what reaches a staging or production system
belongs to the deployment
([#37](https://github.com/Nebensound/pipeline/issues/37)).

## Signed release assets

The register marks a build as [signed](register.md#builds) when what it hands on
runs on a device that fetches it by itself: today `node-red`. The release stage
then signs every asset a release takes from that build and attaches the
signature beside it, under the asset's name with `.sig` behind it, such as
`pump-1.2.0.tar.gz.sig`. A device that knows the public key can tell that the
pipeline released the file, whatever it fetched it through.

The signature is an Ed25519 signature (RFC 8032) of the bytes of the asset, and
its file holds its 64 bytes and nothing else.

The one-time setup is the owner's of the organization: the repository has to be
among those the secret `RELEASE_SIGNING_KEY` is open to (see
[the organization's secrets](organization/secrets.md)). Without the key, or with
one that does not read, a release that needs it fails by name before anything
is written, and nothing is released unsigned. A repository without a signed
build needs no key.

To verify a signature, take the public key from
[the organization's secrets](organization/secrets.md#the-public-key), never from
the place the asset came from. With the cryptography Node.js carries:

```js
const { createPublicKey, verify } = require("node:crypto");
const { readFileSync } = require("node:fs");

const [publicKey, file] = process.argv.slice(2);
const key = createPublicKey({
  key: {
    kty: "OKP",
    crv: "Ed25519",
    x: Buffer.from(publicKey, "base64").toString("base64url"),
  },
  format: "jwk",
});
const good = verify(null, readFileSync(file), key, readFileSync(`${file}.sig`));
console.log(good ? "signed by the pipeline" : "NOT signed by the pipeline");
process.exitCode = good ? 0 : 1;
```

The signature says that the pipeline released this file, not that it is the
newest one or the one for this device: the device reads the unit and the version
off the manifest in the archive.

## The schema line runs ahead of the pin

The `#:schema` line of `.nebensound/repo.toml` points at `main`, so an editor
completes and marks keys by the newest schema, which can be ahead of the
workflow the repository pins. A key the newest schema knows can therefore be
fine in the editor and an error in the run. The check does not follow the line:
The TOML check and phase 0 always use the schema of the pinned version, whether
the line is there or not. When the editor and the run disagree, the run is
right for this repository; raise the pin to use the key. See
[the declaration](declaration.md#the-file).

## Changing one linter rule

A repository's own Markdownlint configuration is laid over the
pipeline's default rule by rule, so it names only the rule it wants different;
nothing of the default has to be repeated. [Linter rules](../README.md#linter-rules)
in the README states how, with an example of a one-rule configuration file.
The same holds for Stylelint, whose one file at the root the tool reads the
same way, and for Ruff, whose configuration the Python check lays over the
default through Ruff's own `extend`.
`nebensound-repo check` shows each rule a repository's configuration sets and
how it stands to the default.

For a single place in a single file, the tool's own inline directive is still
the smaller way and works in the check:

```markdown
<!-- markdownlint-disable-next-line MD033 -->
<details>
```

`<!-- markdownlint-disable MD033 -->` and `<!-- markdownlint-enable MD033 -->`
switch a rule off and on again around a stretch of a file. The YAML check has
no rules of a linter to switch off: what it judges beyond Prettier's format is
whether the file is valid YAML. What takes a file out of a check is a
different matter: only an `[[exclude]]` entry does that (see
[Exclusions](../README.md#exclusions)).
