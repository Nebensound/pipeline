# Register

The vocabulary of the declaration: every name a `pipeline` may use, and what the
pipeline adds to every repository without being asked. The fields that use these
names are described in [the reference of the declaration](declaration.md).

This page is generated. `nebensound-repo register` prints it from the register
and the defaults compiled into the tool, and a test of the tool fails when the
committed page differs. To change it, change `register.toml` or `defaults.toml`
at the root of the repository, then write the page again from there:

```sh
cargo run --quiet -- register > docs/register.md
```

A name stands here once the format knows it. Whether a step behind it is built
yet is a separate question: [the phases](phases.md) say which phases run today,
and a check the tool does not run yet fails by name in the job `Check files`.

What a name means does not change within an edition. Versions are resolved from
the declaration of every earlier commit, read in its edition with the register
of the tool that runs (see [Versions](declaration.md#versions) and
[Editions](declaration.md#editions)). A default that changed under the same name
(what a preset brings, for example) would change what the declarations of old
commits mean, and with it the versions of an existing history. Such a change
comes as a new name or as a new edition.

## Base set

What holds in every repository without being declared: these checks are in
force for every file, and these ecosystems are watched. A pipeline adds to
them and cannot take anything away.

| What       | Names                                        |
| ---------- | -------------------------------------------- |
| Checks     | `markdown`, `yaml`, `json`, `toml`, `dotenv` |
| Dependabot | `github-actions`                             |

## Presets

A preset is a pipeline with a name: `pipeline = "<preset>"` takes all of it.
Its checks come on top of the base set.

| Preset                        | Version    | Check                  | Build           | Publish            | Dependabot        |
| ----------------------------- | ---------- | ---------------------- | --------------- | ------------------ | ----------------- |
| `asciidoc-site`               | `asciidoc` | `asciidoc`             | `asciidoctor`   | `pages`            | none              |
| `esphome-firmware`            | none       | `yaml`                 | `esphome`       | `release-assets`   | none              |
| `node-red-flows`              | none       | `node-red`             | `node-red`      | `release-assets`   | none              |
| `none`                        | none       | none                   | none            | nothing            | none              |
| `platformio-firmware`         | none       | `cpp`, `platformio`    | `platformio`    | `release-assets`   | none              |
| `python-service`              | none       | `python`, `dockerfile` | `docker`        | `ghcr`             | `uv`, `docker`    |
| `rust-binary`                 | `cargo`    | `rust`                 | `cargo-release` | `release-assets`   | `cargo`           |
| `rust-library`                | `cargo`    | `rust`                 | `cargo-package` | `private-registry` | `cargo`           |
| `rust-library-package`        | `cargo`    | none                   | `cargo-package` | `private-registry` | none              |
| `rust-library-public`         | `cargo`    | `rust`                 | `cargo-package` | `crates.io`        | `cargo`           |
| `rust-library-public-package` | `cargo`    | none                   | `cargo-package` | `crates.io`        | none              |
| `rust-service`                | `cargo`    | `rust`, `dockerfile`   | `docker`        | `ghcr`             | `cargo`, `docker` |
| `rust-workspace`              | none       | `rust`                 | none            | nothing            | `cargo`           |
| `static-site`                 | none       | none                   | `static`        | `pages`            | none              |
| `typst-document`              | none       | `typst`                | `typst`         | `release-assets`   | none              |

## Checks

A check covers every file with one of its extensions or file names, in which
`*` stands for one character or more. A file that no check covers has to be
excluded. The programs are what the check calls
(see [Programs](#programs)). The coverage toolchain is the Rust toolchain a
check measures coverage on, on top of the one the workspace pins; the tool
installs it through rustup. The side says whether a check only reads the
repository's files (`reading`: it runs programs of the pipeline on them, with
configuration that is data) or runs code of the repository (`executing`: its
build scripts, its tests); the two never share a job. A check that is not
written yet has no side: it is decided when the check is written, and until
then the check fails by name.

| Check        | Extensions                                               | File names                                                         | Programs                             | Coverage toolchain   | Side            |
| ------------ | -------------------------------------------------------- | ------------------------------------------------------------------ | ------------------------------------ | -------------------- | --------------- |
| `asciidoc`   | `.adoc`, `.asciidoc`                                     | none                                                               | `asciidoctor`                        | none                 | `reading`       |
| `cpp`        | `.c`, `.h`, `.cpp`, `.hpp`, `.cc`, `.hh`, `.cxx`, `.ino` | none                                                               | `clang-format`, `cmake`, `ninja`     | none                 | `executing`     |
| `css`        | `.css`, `.scss`                                          | none                                                               | `prettier`, `stylelint`              | none                 | `reading`       |
| `dockerfile` | `.dockerfile`                                            | `Dockerfile`, `Containerfile`                                      | `dockerfmt`, `hadolint`              | none                 | `reading`       |
| `dotenv`     | none                                                     | `.env.example`, `.env.sample`, `.env.template`                     | none                                 | none                 | `reading`       |
| `html`       | `.html`, `.htm`                                          | none                                                               | `lychee`, `prettier`                 | none                 | `reading`       |
| `javascript` | `.js`, `.mjs`, `.cjs`, `.jsx`, `.ts`, `.tsx`             | none                                                               | none                                 | none                 | not written yet |
| `json`       | `.json`, `.jsonc`, `.geojson`                            | `composer.lock`, `flake.lock`, `Pipfile.lock`, `.prettierrc.json5` | `prettier`                           | none                 | `reading`       |
| `markdown`   | `.md`, `.markdown`                                       | none                                                               | `lychee`, `markdownlint`, `prettier` | none                 | `reading`       |
| `node-red`   | none                                                     | `flows.json`, `flows_*.json`                                       | none                                 | none                 | `reading`       |
| `php`        | `.php`                                                   | none                                                               | none                                 | none                 | not written yet |
| `platformio` | none                                                     | `platformio.ini`                                                   | `platformio`                         | none                 | `reading`       |
| `python`     | `.py`, `.pyi`                                            | none                                                               | `coverage`, `pyright`, `ruff`, `uv`  | none                 | `executing`     |
| `qml`        | `.qml`                                                   | none                                                               | none                                 | none                 | not written yet |
| `r`          | `.r`                                                     | none                                                               | none                                 | none                 | not written yet |
| `rust`       | `.rs`                                                    | none                                                               | `cargo-deny`, `cargo-llvm-cov`       | `nightly-2026-11-14` | `executing`     |
| `shell`      | `.sh`, `.bash`                                           | none                                                               | `shellcheck`, `shfmt`                | none                 | `reading`       |
| `sql`        | `.sql`                                                   | none                                                               | none                                 | none                 | not written yet |
| `toml`       | `.toml`                                                  | `Cargo.lock`, `uv.lock`, `poetry.lock`, `pdm.lock`, `Pipfile`      | `taplo`                              | none                 | `reading`       |
| `typst`      | `.typ`                                                   | none                                                               | `typst`, `typstyle`                  | none                 | `reading`       |
| `yaml`       | `.yml`, `.yaml`                                          | `.prettierrc`, `.stylelintrc`, `.clang-format`                     | `actionlint`, `prettier`             | none                 | `reading`       |

## Never committed

A file of this name holds what belongs to one computer and is never committed;
the files the check covers stand in its place. No check covers it, so one that
Git tracks fails phase 0 as `language-without-check`, with these words.

| File name | Check    | Finding                                                                                                                                                                                                    |
| --------- | -------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `.env`    | `dotenv` | an environment file is not committed: it holds the settings and credentials of one computer. Name its variables, without real values, in an example beside it, .env.example, which the dotenv check covers |

## Programs

Every program a check or a build calls, pinned to one version.
`nebensound-repo setup` finds or installs the ones a repository's checks call,
or those of the checks and builds it is named (see
[the tool](tool.md#setting-up-the-programs)).
A program on a runtime is one package, which the runtime's installer puts in
place together with its companions, the packages pinned beside it that are
no command (the gems of a program on Ruby the tool unpacks itself), and needs
at least the version of the runtime its package states;
one that is a library has no command and is used only in its pinned copy;
every other one is a build per platform. Each download is refused unless it
has the digest the register pins; the addresses and digests stand in
`register.toml`, each with the release data it was taken from. On a platform
without a build only the computer's copy can be used: the default mode of
`setup` takes it from the `PATH`, and `setup --pinned` fails for the program.

| Program           | Version     | Runtime                     | Builds                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| ----------------- | ----------- | --------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `actionlint`      | `1.7.12`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`, `windows-aarch64`                                                                                                                                                                                                                                                                                                                                                                      |
| `asciidoctor`     | `4.4.0`     | `node`, `20.0.0` or later   | one package for every platform, with `@asciidoctor/core` `4.4.0`                                                                                                                                                                                                                                                                                                                                                                                                           |
| `asciidoctor-pdf` | `2.3.28`    | `ruby`, `3.2.0` or later    | one package for every platform, with `addressable` `2.10.0`, `afm` `1.0.1`, `Ascii85` `2.0.2`, `asciidoctor` `2.0.26`, `concurrent-ruby` `1.3.8`, `css_parser` `1.22.0`, `hashery` `2.2.2`, `matrix` `0.4.3`, `pdf-core` `0.9.0`, `pdf-reader` `2.16.0`, `polyglot` `0.3.5`, `prawn` `2.4.0`, `prawn-icon` `3.0.0`, `prawn-svg` `0.34.2`, `prawn-table` `0.2.2`, `prawn-templates` `0.1.2`, `public_suffix` `7.1.0`, `rexml` `3.4.7`, `treetop` `1.6.18`, `ttfunk` `1.7.0` |
| `cargo-deny`      | `0.22.2`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-aarch64`, `windows-x86_64`                                                                                                                                                                                                                                                                                                                                                                                                         |
| `cargo-llvm-cov`  | `0.9.0`     | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`, `windows-aarch64`                                                                                                                                                                                                                                                                                                                                                                      |
| `clang-format`    | `23.1.5`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`, `windows-aarch64`                                                                                                                                                                                                                                                                                                                                                                      |
| `cmake`           | `4.5.1`     | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`, `windows-aarch64`                                                                                                                                                                                                                                                                                                                                                                      |
| `coverage`        | `7.17.4`    | `python`, `3.11.0` or later | one package for every platform                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `dockerfmt`       | `1.0.0`     | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`                                                                                                                                                                                                                                                                                                                                                                                                           |
| `esphome`         | `2026.12.2` | `python`, `3.12.0` or later | one package for every platform, with `crcmod` `1.7`, `esptool` `5.7.0`                                                                                                                                                                                                                                                                                                                                                                                                     |
| `hadolint`        | `2.15.1`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`                                                                                                                                                                                                                                                                                                                                                                                         |
| `lychee`          | `0.24.2`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`                                                                                                                                                                                                                                                                                                                                                                                         |
| `markdownlint`    | `0.41.1`    | `node`, `22.0.0` or later   | one package for every platform                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `ninja`           | `1.13.2`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`, `windows-aarch64`                                                                                                                                                                                                                                                                                                                                                                      |
| `platformio`      | `6.2.0`     | `python`, `3.9.0` or later  | one package for every platform                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `prettier`        | `3.9.6`     | `node`, `14.0.0` or later   | one package for every platform                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `pyright`         | `1.1.414`   | `node`, `14.0.0` or later   | one package for every platform                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `ruff`            | `0.17.6`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`, `windows-aarch64`                                                                                                                                                                                                                                                                                                                                                                      |
| `shellcheck`      | `0.12.0`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`                                                                                                                                                                                                                                                                                                                                                                                         |
| `shfmt`           | `3.15.0`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`                                                                                                                                                                                                                                                                                                                                                                                         |
| `stylelint`       | `18.0.0`    | `node`, `22.22.2` or later  | one package for every platform, with `stylelint-config-standard` `41.0.0`, `stylelint-config-standard-scss` `18.0.0`, `postcss-scss` `4.0.9`                                                                                                                                                                                                                                                                                                                               |
| `taplo`           | `0.10.0`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`, `windows-aarch64`                                                                                                                                                                                                                                                                                                                                                                      |
| `trivy`           | `0.76.2`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`                                                                                                                                                                                                                                                                                                                                                                                         |
| `typst`           | `0.15.1`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`, `windows-aarch64`                                                                                                                                                                                                                                                                                                                                                                      |
| `typstyle`        | `0.15.4`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`, `windows-aarch64`                                                                                                                                                                                                                                                                                                                                                                      |
| `uv`              | `0.13.9`    | none                        | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`, `windows-aarch64`                                                                                                                                                                                                                                                                                                                                                                      |

## Configuration of the programs

The files a repository writes the configuration of a program in, which the tool
reads for it: the first of those under Read that stands at the root of the
repository, as data. Every other one of them at the root, every one in a folder
below it and every one under Not read, wherever it lies, the tool names as not
read (see [the tool](tool.md#the-configuration-of-a-linter)). For Prettier the
tool reads `.editorconfig` at the root as well (see
[Prettier](tool.md#prettier)). For Stylelint the tool also names a `package.json`
whose `stylelint` key holds a configuration (see [Stylelint](tool.md#stylelint)).
For cargo-deny the file holds a repository's exceptions to the
[Rust dependency policy](#rust-dependency-policy) (see
[the tool](tool.md#dependencies)).
A program not named here still reads its configuration itself.

| Program        | Read                                                                                                                                          | Not read                                                                                                                                                                                                                                                                                                                                                                                       |
| -------------- | --------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cargo-deny`   | `rust-dependencies.toml`                                                                                                                      | `deny.toml`, `.deny.toml`, `.cargo/deny.toml`, `.config/deny.toml`, `deny.exceptions.toml`, `.deny.exceptions.toml`, `.cargo/deny.exceptions.toml`, `.config/deny.exceptions.toml`                                                                                                                                                                                                             |
| `clang-format` | `.clang-format`                                                                                                                               | `_clang-format`, `.clang-format-ignore`                                                                                                                                                                                                                                                                                                                                                        |
| `markdownlint` | `.markdownlint-cli2.jsonc`, `.markdownlint-cli2.yaml`, `.markdownlint.jsonc`, `.markdownlint.json`, `.markdownlint.yaml`, `.markdownlint.yml` | `.markdownlint-cli2.cjs`, `.markdownlint-cli2.mjs`, `.markdownlint.cjs`, `.markdownlint.mjs`                                                                                                                                                                                                                                                                                                   |
| `prettier`     | `.prettierrc`, `.prettierrc.json`, `.prettierrc.yml`, `.prettierrc.yaml`, `.prettierrc.json5`, `.prettierrc.toml`                             | `.prettierrc.js`, `prettier.config.js`, `.prettierrc.ts`, `prettier.config.ts`, `.prettierrc.mjs`, `prettier.config.mjs`, `.prettierrc.mts`, `prettier.config.mts`, `.prettierrc.cjs`, `prettier.config.cjs`, `.prettierrc.cts`, `prettier.config.cts`                                                                                                                                         |
| `stylelint`    | `.stylelintrc`, `.stylelintrc.json`, `.stylelintrc.yaml`, `.stylelintrc.yml`                                                                  | `.config/stylelintrc`, `.config/stylelintrc.json`, `.config/stylelintrc.yaml`, `.config/stylelintrc.yml`, `.stylelintrc.js`, `.stylelintrc.ts`, `.stylelintrc.cjs`, `.stylelintrc.mjs`, `.config/stylelintrc.js`, `.config/stylelintrc.ts`, `.config/stylelintrc.cjs`, `.config/stylelintrc.mjs`, `stylelint.config.js`, `stylelint.config.ts`, `stylelint.config.cjs`, `stylelint.config.mjs` |

## Runtimes

What a program on a runtime runs on. A runtime on the computer is used as it is,
whatever its version, as long as it prints one and can run the programs on it;
one that prints none is passed over, and so is one older than a program on it
needs. With none left, the runtime counts as missing. The pinned one is
installed only when the runtime is missing and someone agrees. A runtime
without a build comes from the computer alone, and nothing installs it.

| Runtime  | Name    | Version   | Installs with | Builds                                                                                                |
| -------- | ------- | --------- | ------------- | ----------------------------------------------------------------------------------------------------- |
| `node`   | Node.js | `24.22.3` | `npm`         | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`, `windows-aarch64` |
| `python` | Python  | `3.14.10` | `pip`         | `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`, `windows-x86_64`, `windows-aarch64` |
| `ruby`   | Ruby    | `3.3.8`   | `gem`         | none                                                                                                  |

## Images

Every container image a build starts, pinned to the digest the registry states
for its tag. It is pulled by that digest, so the tag only says which version it
is.

| Image      | Repository      | Tag       | Digest                                                                    |
| ---------- | --------------- | --------- | ------------------------------------------------------------------------- |
| `buildkit` | `moby/buildkit` | `v0.34.2` | `sha256:c5f8862f52499773af85bc07695b2379ef08e8002352b0df2c4864c91d78dabe` |

## Builds

A build produces one kind of artifact. The kind decides which targets can take
it. A build that needs version writers takes the version of what it produces
from what they write: a unit that declares it selects them, or phase 0 fails
(see [`build-without-version-writer`](declaration.md#build-without-version-writer)).
A build that needs files reads them below the unit's path: a unit it builds
holds them, or phase 0 fails (see
[`build-without-file`](declaration.md#build-without-file)). The programs are
what the build calls (see [Programs](#programs)), the images what it starts
(see [Images](#images)). A build with targets builds once per target, each
in a job of its own on the runner named beside it (see
[the Build phase](phases.md#build)). A build may run code of the repository,
so every build is executing, as an executing check is, and names no side,
even one that runs none, such as `static`.

Whatever it produces, a build hands on one file. A `site` is one plain tar
file of its files, `artifact.tar`, in the form GitHub Pages documents for a
site: nothing but files and folders, below the root of the site, with fixed
times, owners and modes (see [Running a build](tool.md#running-a-build)).

| Build           | Produces     | Needs version writers | Needs files         | Programs                         | Images     | Targets                                                                                                                             |
| --------------- | ------------ | --------------------- | ------------------- | -------------------------------- | ---------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| `asciidoctor`   | `site`       | none                  | none                | `asciidoctor`, `asciidoctor-pdf` | none       | none                                                                                                                                |
| `cargo-package` | `crate`      | `cargo`               | none                | none                             | none       | none                                                                                                                                |
| `cargo-release` | `executable` | `cargo`               | none                | none                             | none       | `aarch64-apple-darwin` on `macos-latest`, `x86_64-apple-darwin` on `macos-26-intel`, `x86_64-unknown-linux-musl` on `ubuntu-latest` |
| `docker`        | `container`  | none                  | `deploy/Dockerfile` | `trivy`                          | `buildkit` | none                                                                                                                                |
| `esphome`       | `firmware`   | none                  | none                | `esphome`                        | none       | none                                                                                                                                |
| `node-red`      | `flows`      | none                  | none                | none                             | none       | none                                                                                                                                |
| `platformio`    | `firmware`   | none                  | `platformio.ini`    | `platformio`                     | none       | none                                                                                                                                |
| `static`        | `site`       | none                  | none                | none                             | none       | none                                                                                                                                |
| `typst`         | `document`   | none                  | none                | `typst`                          | none       | none                                                                                                                                |

## Publish targets

A target accepts some kinds of artifact, and it can demand that a check is in
force for the unit that publishes there. On a target with dependencies by
version, a registry, packages require each other by version: what a package
published there requires by path, and a pull request does not touch, must
have a release already, or the pull request fails (see
[`unreleased-requirement`](declaration.md#unreleased-requirement)).

| Target             | Accepts                                       | Requires check | Dependencies by version |
| ------------------ | --------------------------------------------- | -------------- | ----------------------- |
| `crates.io`        | `crate`                                       | `rust`         | yes                     |
| `ghcr`             | `container`                                   | none           | no                      |
| `pages`            | `site`                                        | none           | no                      |
| `private-registry` | `crate`                                       | none           | yes                     |
| `release-assets`   | `executable`, `firmware`, `document`, `flows` | none           | no                      |

## Version writers

A version writer receives a unit's version as a derived copy.

| Writer     | Writes                                                                                         |
| ---------- | ---------------------------------------------------------------------------------------------- |
| `asciidoc` | the :revnumber: attribute in the header of each AsciiDoc document of the unit that has a title |
| `cargo`    | the package version in the unit's Cargo.toml, written through Cargo                            |

## Ecosystems

The package ecosystems Dependabot can watch, and the file names phase 0
recognizes a manifest of each by. Where an ecosystem knows a lockfile, phase 0
warns when Git does not track the lockfile of a manifest (see
[`missing-lockfile`](declaration.md#missing-lockfile)).

| Ecosystem        | Dependabot name  | Manifests                     | Lockfile                                                           |
| ---------------- | ---------------- | ----------------------------- | ------------------------------------------------------------------ |
| `cargo`          | `cargo`          | `Cargo.lock`                  | `Cargo.lock` of a `Cargo.toml`, in the root of the Cargo workspace |
| `docker`         | `docker`         | `Dockerfile`, `Containerfile` | none                                                               |
| `github-actions` | `github-actions` | none                          | none                                                               |
| `npm`            | `npm`            | `package-lock.json`           | none                                                               |
| `pip`            | `pip`            | `requirements.txt`            | none                                                               |
| `uv`             | `uv`             | `uv.lock`                     | none                                                               |

## Dependabot policy

How every ecosystem a declaration has watched is watched, in every repository.
`nebensound-repo dependabot` prints the `.github/dependabot.yml` the declaration
and this policy give: one entry per ecosystem, each with the policy applied.
Phase 0 warns where the file in the tree departs from it (see
[`stale-dependabot`](declaration.md#stale-dependabot)). Only the defaults hold the
policy; a declaration cannot change it.

| Setting                                 | Key                        | Value            |
| --------------------------------------- | -------------------------- | ---------------- |
| How often                               | `schedule.interval`        | `weekly`         |
| Open pull requests per entry, at most   | `open-pull-requests-limit` | `5`              |
| Together in the group `minor-and-patch` | `update-types`             | `minor`, `patch` |

An update the group does not take comes alone, and so does a security update.
The policy sets no `labels`: Dependabot then applies its own, `dependencies` and
one for the ecosystem, and creates them where they are missing.
The commit prefix (`commit-message.prefix`) depends on the ecosystem, and some
dependencies stay out of the group (`exclude-patterns`), each raise of them a
pull request of its own:

| Ecosystem        | Commit prefix  | Out of the group                                       |
| ---------------- | -------------- | ------------------------------------------------------ |
| `cargo`          | `deps`         | none                                                   |
| `docker`         | `docker(deps)` | none                                                   |
| `github-actions` | `ci(deps)`     | `Nebensound/pipeline/.github/workflows/nebensound.yml` |
| `npm`            | `deps`         | none                                                   |
| `pip`            | `deps`         | none                                                   |
| `uv`             | `deps`         | none                                                   |

## Rust dependency policy

What the dependencies of every Rust workspace are held to, in the Rust check,
by cargo-deny (see [the tool](tool.md#dependencies)). A git source and a
dependency by path outside the repository are errors, and so is every licence
not allowed here for the repository's audience; the repository's own
unpublished packages are not judged. An unmaintained or unsound package counts
wherever it stands in the graph, and several versions of one package are no
finding. Only the defaults hold the policy; a repository adds exceptions, each
with a reason, in `rust-dependencies.toml` at its root.

| Setting                  | Value                                          |
| ------------------------ | ---------------------------------------------- |
| Registries               | `https://github.com/rust-lang/crates.io-index` |
| Advisory `vulnerability` | `error`                                        |
| Advisory `yanked`        | `error`                                        |
| Advisory `unmaintained`  | `warning`                                      |
| Advisory `unsound`       | `warning`                                      |

The licences come in layers, by the audience the repository declares (see
[Audience](declaration.md#audience)), since what a licence asks depends on
whether the software is passed on. A permissive licence asks only that its text
go along, and fits every case. Weak copyleft takes effect when the software is
passed on: in a published crate or in firmware at a customer it binds the
organization, in a service that runs only inside the organization it mostly
does not. So the base holds for every audience, and the addition for `internal`
holds beside it for a repository that declares `internal`; `public` and
`customer` get the base alone. Strong copyleft, source-available licences and
special cases stand in no layer: a repository excepts a single package, with
its reason, in every audience. The layers are no legal assessment; where a case
is doubtful, a lawyer decides, not the list.

The layer follows the declared audience alone. The tool reads one audience, the
repository's; a unit carries none. It does not know whether the software of an
`internal` repository is passed on. One case therefore stays open: a repository
that declares `internal` although its software leaves the organization,
delivered to a customer who never sees the source or published from a private
repository, gets the addition as well. Until
[#415](https://github.com/Nebensound/pipeline/issues/415) is decided, only the
review holds such a repository to the base.

A licence stands in the base when it is permissive, asking for no more than
keeping a notice and putting no condition on the code that uses it, and a
package in the dependencies of a repository of the organization, whether it
calls the pipeline yet or not, offers no other licence allowed here. A licence
only ever offered beside one allowed here, as in `MIT OR Apache-2.0`, does not
need to be allowed itself. Allowing a licence does not admit it with an
exception clause the list does not name: a package whose licence carries one
needs that combination on the list, or an exception with its reason. Each
licence of the base stands with its reason, which names the package that needs
it:

| Licence                          | Reason                                                                                                                                                             |
| -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `MIT`                            | strsim (pipeline, mailctl, coding-guidelines) and tokio (mailctl, Rentman.rs) stand under it alone                                                                 |
| `MIT-0`                          | borrow-or-share, through jsonschema (pipeline), stands under it alone                                                                                              |
| `Apache-2.0`                     | unicode-general-category (pipeline), openssl (mailctl) and sync_wrapper (Rentman.rs) stand under it alone                                                          |
| `Apache-2.0 WITH LLVM-exception` | ar_archive_writer and target-lexicon stand under it alone, in a repository of the organization that is not public                                                  |
| `BSD-2-Clause`                   | arrayref and Inflector stand under it alone, in a repository of the organization that is not public                                                                |
| `BSD-3-Clause`                   | subtle, through rustls (mailctl, Rentman.rs), stands under it alone; encoding_rs (pipeline, coding-guidelines) needs it for its data                               |
| `ISC`                            | untrusted and rustls-webpki, through rustls (mailctl, Rentman.rs), stand under it alone; ring needs it beside Apache-2.0                                           |
| `0BSD`                           | quoted_printable, through lettre (mailctl), stands under it alone                                                                                                  |
| `Zlib`                           | foldhash, through hashbrown (pipeline, coding-guidelines, Rentman.rs), and zlib-rs, through flate2 (pipeline, mailctl), stand under it alone                       |
| `Unicode-3.0`                    | the ICU4X crates behind idna (mailctl, Rentman.rs) stand under it alone; unicode-ident (every repository) needs it for its data                                    |
| `CC0-1.0`                        | tiny-keccak, notify, hexf-parse and ppmd-rust stand under it alone, in a repository of the organization that is not public                                         |
| `Unlicense`                      | pharos, ws_stream_wasm, async_io_stream and ext-sort stand under it alone, in a repository of the organization that is not public                                  |
| `BSL-1.0`                        | clipboard-win, error-code and lockfree-object-pool stand under it alone, in a repository of the organization that is not public                                    |
| `CDLA-Permissive-2.0`            | webpki-root-certs (mailctl, Rentman.rs), the root certificates a TLS client ships, stands under it alone; a data licence that asks only that its text be passed on |

A licence stands in the addition for `internal` when it is weak copyleft, which
takes effect only once the software is passed on and reaches no further than
the code under it, and a package in the dependencies of a repository of the
organization offers no other licence allowed for `internal`. Each licence of
the addition stands with its reason, which names the package that needs it:

| Licence   | Reason                                                                                                                       |
| --------- | ---------------------------------------------------------------------------------------------------------------------------- |
| `MPL-2.0` | serialport, symphonia, cssparser and option-ext stand under it alone, in a repository of the organization that is not public |

## Excluded everywhere

What nobody checks, in any repository. A declaration can pull an entry back in
with `[[include]]`; it cannot add a pattern of its own. An entry that holds only
while the file is empty excuses nothing once the file holds content.

| Pattern              | Reason                                                                                                                          |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| `*.png`              | image, binary; no tool has an opinion about it                                                                                  |
| `*.jpg`              | image, binary; no tool has an opinion about it                                                                                  |
| `*.jpeg`             | image, binary; no tool has an opinion about it                                                                                  |
| `*.gif`              | image, binary; no tool has an opinion about it                                                                                  |
| `*.webp`             | image, binary; no tool has an opinion about it                                                                                  |
| `*.svg`              | image as source text; checkable, but without a formatter in the organization                                                    |
| `*.ico`              | image, binary; no tool has an opinion about it                                                                                  |
| `*.pdf`              | rendered result, not the source                                                                                                 |
| `*.xlsx`             | spreadsheet document; packed XML that no tool here opens                                                                        |
| `*.docx`             | text document; packed XML that no tool here opens                                                                               |
| `*.odt`              | text document; packed XML that no tool here opens                                                                               |
| `*.woff`             | font, binary; no tool has an opinion about it                                                                                   |
| `*.woff2`            | font, binary; no tool has an opinion about it                                                                                   |
| `*.ttf`              | font, binary; no tool has an opinion about it                                                                                   |
| `*.otf`              | font, binary; no tool has an opinion about it                                                                                   |
| `*.ttc`              | font, binary; no tool has an opinion about it                                                                                   |
| `*.otc`              | font, binary; no tool has an opinion about it                                                                                   |
| `*.zip`              | archive; its content is reachable by no check                                                                                   |
| `*.gz`               | archive; its content is reachable by no check                                                                                   |
| `*.tar`              | archive; its content is reachable by no check                                                                                   |
| `*.bin`              | binary artifact; not a source, and no tool reads it                                                                             |
| `*.hex`              | firmware image; a generated result, not the source                                                                              |
| `*.elf`              | firmware image; a generated result, not the source                                                                              |
| `*.stl`              | CAD geometry; partly readable as text, but without a tool in the organization                                                   |
| `*.step`             | CAD geometry; partly readable as text, but without a tool in the organization                                                   |
| `*.gcode`            | machine code; generated by the slicer, not written                                                                              |
| `*.db`               | database file, binary; no tool reads it                                                                                         |
| `*.adocproject`      | project file of the editor adoc Studio; written by the editor on every save                                                     |
| `**/LICENSE`         | legal text, taken over unchanged                                                                                                |
| `**/LICENSE-*`       | legal text, taken over unchanged                                                                                                |
| `**/NOTICE`          | legal text, taken over unchanged                                                                                                |
| `**/CODEOWNERS`      | a syntax of its own, read by GitHub; no formatter for it                                                                        |
| `**/.gitignore`      | tool configuration without a formatter                                                                                          |
| `**/.gitattributes`  | tool configuration without a formatter                                                                                          |
| `**/.dockerignore`   | tool configuration without a formatter                                                                                          |
| `**/.editorconfig`   | tool configuration without a formatter                                                                                          |
| `**/yarn.lock`       | lockfile in a format of its own; no tool in the organization checks it                                                          |
| `**/Gemfile.lock`    | lockfile in a format of its own; no tool in the organization checks it                                                          |
| `**/justfile`        | command list in a syntax of its own; no tool in the organization checks it                                                      |
| `**/Makefile`        | command list in a syntax of its own; no tool in the organization checks it                                                      |
| `**/CMakeLists.txt`  | build description in CMake's language; the C and C++ check builds the tests with it, and no tool in the organization formats it |
| `**/.gitkeep`        | an empty marker that keeps a folder; only while the file is empty                                                               |
| `**/.keep`           | an empty marker that keeps a folder; only while the file is empty                                                               |
| `**/py.typed`        | an empty marker of a typed package (PEP 561); only while the file is empty                                                      |
| `**/.python-version` | a version number read by uv; no tool has an opinion about its format                                                            |
