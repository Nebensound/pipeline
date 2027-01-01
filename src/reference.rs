//! The register as a page to read: `docs/register.md`.
//!
//! The page is printed from the register and the defaults compiled into the
//! tool, so it cannot say something they do not. A test compares it with the
//! committed copy and fails on a difference: a change to the register that
//! leaves the page behind does not pass.
//!
//! It is printed the way Prettier writes Markdown, since `check-markdown`
//! judges the committed copy with Prettier: tables are aligned, every column
//! as wide as its widest cell and at least three characters.

use std::fmt::Display;

use crate::programs::{Companion, Download, Platform};
use crate::rust_dependencies::AllowedLicense;
use crate::{Central, Publish, Register};

/// What stands above the tables: what the page is and where it comes from.
const INTRODUCTION: &str = "\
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
comes as a new name or as a new edition.";

/// The page, as `docs/register.md` holds it.
#[must_use]
pub fn register(central: &Central) -> String {
    let register = central.register();
    let mut text = [
        INTRODUCTION.to_owned(),
        base_set(central),
        presets(register),
        checks(register),
        not_committed(register),
        programs(register),
        configuration(register),
        runtimes(register),
        images(register),
        builds(register),
        targets(register),
        version_writers(register),
        ecosystems(register),
        dependabot(central),
        rust_dependencies(central),
        excluded(central),
    ]
    .join("\n\n");
    text.push('\n');
    text
}

fn base_set(central: &Central) -> String {
    section(
        "Base set",
        "What holds in every repository without being declared: these checks are in\n\
         force for every file, and these ecosystems are watched. A pipeline adds to\n\
         them and cannot take anything away.",
        &["What", "Names"],
        &[
            vec!["Checks".to_owned(), codes(central.base_checks())],
            vec!["Dependabot".to_owned(), codes(central.base_dependabot())],
        ],
    )
}

fn presets(register: &Register) -> String {
    let rows: Vec<Vec<String>> = register
        .preset
        .iter()
        .map(|(name, preset)| {
            vec![
                code(name),
                codes(&preset.version),
                codes(&preset.check),
                preset.build.as_ref().map_or_else(none, code),
                publish(&preset.publish),
                codes(&preset.dependabot),
            ]
        })
        .collect();
    section(
        "Presets",
        "A preset is a pipeline with a name: `pipeline = \"<preset>\"` takes all of it.\n\
         Its checks come on top of the base set.",
        &[
            "Preset",
            "Version",
            "Check",
            "Build",
            "Publish",
            "Dependabot",
        ],
        &rows,
    )
}

fn checks(register: &Register) -> String {
    let rows: Vec<Vec<String>> = register
        .check
        .iter()
        .map(|(name, check)| {
            vec![
                code(name),
                codes(&check.extensions),
                codes(&check.filenames),
                codes(&check.programs),
                check.coverage_toolchain.as_ref().map_or_else(none, code),
                check
                    .kind
                    .map_or_else(|| "not written yet".to_owned(), |side| code(side.as_str())),
            ]
        })
        .collect();
    section(
        "Checks",
        "A check covers every file with one of its extensions or file names, in which\n\
         `*` stands for one character or more. A file that no check covers has to be\n\
         excluded. The programs are what the check calls\n\
         (see [Programs](#programs)). The coverage toolchain is the Rust toolchain a\n\
         check measures coverage on, on top of the one the workspace pins; the tool\n\
         installs it through rustup. The side says whether a check only reads the\n\
         repository's files (`reading`: it runs programs of the pipeline on them, with\n\
         configuration that is data) or runs code of the repository (`executing`: its\n\
         build scripts, its tests); the two never share a job. A check that is not\n\
         written yet has no side: it is decided when the check is written, and until\n\
         then the check fails by name.",
        &[
            "Check",
            "Extensions",
            "File names",
            "Programs",
            "Coverage toolchain",
            "Side",
        ],
        &rows,
    )
}

fn not_committed(register: &Register) -> String {
    let rows: Vec<Vec<String>> = register
        .check
        .iter()
        .flat_map(|(name, check)| {
            check
                .not_committed
                .iter()
                .map(move |(file, words)| vec![code(file), code(name), cell(words)])
        })
        .collect();
    section(
        "Never committed",
        "A file of this name holds what belongs to one computer and is never committed;\n\
         the files the check covers stand in its place. No check covers it, so one that\n\
         Git tracks fails phase 0 as `language-without-check`, with these words.",
        &["File name", "Check", "Finding"],
        &rows,
    )
}

fn programs(register: &Register) -> String {
    let rows: Vec<Vec<String>> = register
        .program
        .iter()
        .map(|(name, program)| {
            vec![
                code(name),
                code(&program.version),
                program.runtime.as_ref().map_or_else(none, |runtime| {
                    let minimum = program.runtime_minimum.as_deref().unwrap_or_default();
                    format!("{}, {} or later", code(runtime), code(minimum))
                }),
                companions(platforms(&program.download), &program.companions),
            ]
        })
        .collect();
    section(
        "Programs",
        "Every program a check or a build calls, pinned to one version.\n\
         `nebensound-repo setup` finds or installs the ones a repository's checks call,\n\
         or those of the checks and builds it is named (see\n\
         [the tool](tool.md#setting-up-the-programs)).\n\
         A program on a runtime is one package, which the runtime's installer puts in\n\
         place together with its companions, the packages pinned beside it that are\n\
         no command (the gems of a program on Ruby the tool unpacks itself), and needs\n\
         at least the version of the runtime its package states;\n\
         one that is a library has no command and is used only in its pinned copy;\n\
         every other one is a build per platform. Each download is refused unless it\n\
         has the digest the register pins; the addresses and digests stand in\n\
         `register.toml`, each with the release data it was taken from. On a platform\n\
         without a build only the computer's copy can be used: the default mode of\n\
         `setup` takes it from the `PATH`, and `setup --pinned` fails for the program.",
        &["Program", "Version", "Runtime", "Builds"],
        &rows,
    )
}

fn configuration(register: &Register) -> String {
    let rows: Vec<Vec<String>> = register
        .program
        .iter()
        .filter(|(_, program)| !program.configuration.is_empty())
        .map(|(name, program)| {
            vec![
                code(name),
                codes(&program.configuration),
                codes(&program.configuration_not_read),
            ]
        })
        .collect();
    section(
        "Configuration of the programs",
        "The files a repository writes the configuration of a program in, which the tool\n\
         reads for it: the first of those under Read that stands at the root of the\n\
         repository, as data. Every other one of them at the root, every one in a folder\n\
         below it and every one under Not read, wherever it lies, the tool names as not\n\
         read (see [the tool](tool.md#the-configuration-of-a-linter)). For Prettier the\n\
         tool reads `.editorconfig` at the root as well (see\n\
         [Prettier](tool.md#prettier)). For Stylelint the tool also names a `package.json`\n\
         whose `stylelint` key holds a configuration (see [Stylelint](tool.md#stylelint)).\n\
         For cargo-deny the file holds a repository's exceptions to the\n\
         [Rust dependency policy](#rust-dependency-policy) (see\n\
         [the tool](tool.md#dependencies)).\n\
         A program not named here still reads its configuration itself.",
        &["Program", "Read", "Not read"],
        &rows,
    )
}

fn runtimes(register: &Register) -> String {
    let rows: Vec<Vec<String>> = register
        .runtime
        .iter()
        .map(|(name, runtime)| {
            vec![
                code(name),
                cell(&runtime.title),
                code(&runtime.version),
                code(&runtime.installer),
                platforms(&runtime.download),
            ]
        })
        .collect();
    section(
        "Runtimes",
        "What a program on a runtime runs on. A runtime on the computer is used as it is,\n\
         whatever its version, as long as it prints one and can run the programs on it;\n\
         one that prints none is passed over, and so is one older than a program on it\n\
         needs. With none left, the runtime counts as missing. The pinned one is\n\
         installed only when the runtime is missing and someone agrees. A runtime\n\
         without a build comes from the computer alone, and nothing installs it.",
        &["Runtime", "Name", "Version", "Installs with", "Builds"],
        &rows,
    )
}

fn images(register: &Register) -> String {
    let rows: Vec<Vec<String>> = register
        .image
        .iter()
        .map(|(name, image)| {
            vec![
                code(name),
                code(&image.repository),
                code(&image.tag),
                code(&image.digest),
            ]
        })
        .collect();
    section(
        "Images",
        "Every container image a build starts, pinned to the digest the registry states\n\
         for its tag. It is pulled by that digest, so the tag only says which version it\n\
         is.",
        &["Image", "Repository", "Tag", "Digest"],
        &rows,
    )
}

fn builds(register: &Register) -> String {
    let rows: Vec<Vec<String>> = register
        .build
        .iter()
        .map(|(name, build)| {
            vec![
                code(name),
                code(&build.produces),
                codes(&build.requires_version),
                codes(&build.requires_file),
                codes(&build.programs),
                codes(&build.images),
                targets_of(&build.targets),
                if build.signed { "yes" } else { "no" }.to_owned(),
            ]
        })
        .collect();
    section(
        "Builds",
        "A build produces one kind of artifact. The kind decides which targets can take\n\
         it. A build that needs version writers takes the version of what it produces\n\
         from what they write: a unit that declares it selects them, or phase 0 fails\n\
         (see [`build-without-version-writer`](declaration.md#build-without-version-writer)).\n\
         A build that needs files reads them below the unit's path: a unit it builds\n\
         holds them, or phase 0 fails (see\n\
         [`build-without-file`](declaration.md#build-without-file)). The programs are\n\
         what the build calls (see [Programs](#programs)), the images what it starts\n\
         (see [Images](#images)). A build with targets builds once per target, each\n\
         in a job of its own on the runner named beside it (see\n\
         [the Build phase](phases.md#build)). A build may run code of the repository,\n\
         so every build is executing, as an executing check is, and names no side,\n\
         even one that runs none, such as `static`. What a signed build hands on\n\
         goes to a release with a signature beside each file (see\n\
         [Signed release assets](calling.md#signed-release-assets)).\n\
         \n\
         Whatever it produces, a build hands on one file. A `site` is one plain tar\n\
         file of its files, `artifact.tar`, in the form GitHub Pages documents for a\n\
         site: nothing but files and folders, below the root of the site, with fixed\n\
         times, owners and modes (see [Running a build](tool.md#running-a-build)).",
        &[
            "Build",
            "Produces",
            "Needs version writers",
            "Needs files",
            "Programs",
            "Images",
            "Targets",
            "Signed",
        ],
        &rows,
    )
}

fn targets(register: &Register) -> String {
    let rows: Vec<Vec<String>> = register
        .target
        .iter()
        .map(|(name, target)| {
            vec![
                code(name),
                codes(&target.accepts),
                target.requires_check.as_ref().map_or_else(none, code),
                if target.dependencies_by_version {
                    "yes"
                } else {
                    "no"
                }
                .to_owned(),
            ]
        })
        .collect();
    section(
        "Publish targets",
        "A target accepts some kinds of artifact, and it can demand that a check is in\n\
         force for the unit that publishes there. On a target with dependencies by\n\
         version, a registry, packages require each other by version: what a package\n\
         published there requires by path, and a pull request does not touch, must\n\
         have a release already, or the pull request fails (see\n\
         [`unreleased-requirement`](declaration.md#unreleased-requirement)).",
        &[
            "Target",
            "Accepts",
            "Requires check",
            "Dependencies by version",
        ],
        &rows,
    )
}

fn version_writers(register: &Register) -> String {
    let rows: Vec<Vec<String>> = register
        .version
        .iter()
        .map(|(name, writer)| vec![code(name), cell(&writer.copy)])
        .collect();
    section(
        "Version writers",
        "A version writer receives a unit's version as a derived copy.",
        &["Writer", "Writes"],
        &rows,
    )
}

fn ecosystems(register: &Register) -> String {
    let rows: Vec<Vec<String>> = register
        .ecosystem
        .iter()
        .map(|(name, ecosystem)| {
            vec![
                code(name),
                code(&ecosystem.package_ecosystem),
                codes(&ecosystem.manifests),
                ecosystem.lockfile.as_ref().map_or_else(none, |lockfile| {
                    format!(
                        "{} of a {}, {}",
                        code(&lockfile.name),
                        code(&lockfile.manifest),
                        lockfile.stands
                    )
                }),
            ]
        })
        .collect();
    section(
        "Ecosystems",
        "The package ecosystems Dependabot can watch, and the file names phase 0\n\
         recognizes a manifest of each by. Where an ecosystem knows a lockfile, phase 0\n\
         warns when Git does not track the lockfile of a manifest (see\n\
         [`missing-lockfile`](declaration.md#missing-lockfile)).",
        &["Ecosystem", "Dependabot name", "Manifests", "Lockfile"],
        &rows,
    )
}

fn dependabot(central: &Central) -> String {
    let policy = central.dependabot();
    let group = &policy.group;
    let settings = section(
        "Dependabot policy",
        "How every ecosystem a declaration has watched is watched, in every repository.\n\
         `nebensound-repo dependabot` prints the `.github/dependabot.yml` the declaration\n\
         and this policy give: one entry per ecosystem, each with the policy applied.\n\
         Phase 0 warns where the file in the tree departs from it (see\n\
         [`stale-dependabot`](declaration.md#stale-dependabot)). Only the defaults hold the\n\
         policy; a declaration cannot change it.",
        &["Setting", "Key", "Value"],
        &[
            vec![
                "How often".to_owned(),
                code("schedule.interval"),
                code(&policy.interval),
            ],
            vec![
                "Open pull requests per entry, at most".to_owned(),
                code("open-pull-requests-limit"),
                code(&policy.open_pull_requests_limit),
            ],
            vec![
                format!("Together in the group {}", code(&group.name)),
                code("update-types"),
                codes(&group.update_types),
            ],
        ],
    );
    let rows: Vec<Vec<String>> = central
        .register()
        .ecosystem
        .keys()
        .map(|name| {
            vec![
                code(name),
                code(policy.prefix(name)),
                codes(policy.exclude_from_group(name)),
            ]
        })
        .collect();
    format!(
        "{settings}\n\n\
         An update the group does not take comes alone, and so does a security update.\n\
         The policy sets no `labels`: Dependabot then applies its own, `dependencies` and\n\
         one for the ecosystem, and creates them where they are missing.\n\
         The commit prefix (`commit-message.prefix`) depends on the ecosystem, and some\n\
         dependencies stay out of the group (`exclude-patterns`), each raise of them a\n\
         pull request of its own:\n\n{}",
        table(&["Ecosystem", "Commit prefix", "Out of the group"], &rows).join("\n")
    )
}

fn rust_dependencies(central: &Central) -> String {
    let policy = central.rust_dependencies();
    let mut rows = vec![vec!["Registries".to_owned(), codes(&policy.registries)]];
    rows.extend(
        policy.severities().into_iter().map(|(kind, severity)| {
            vec![format!("Advisory {}", code(kind)), code(severity.word())]
        }),
    );
    let layer = |licenses: &[AllowedLicense]| {
        let rows: Vec<Vec<String>> = licenses
            .iter()
            .map(|license| vec![code(&license.name), cell(license.reason.as_str())])
            .collect();
        table(&["Licence", "Reason"], &rows).join("\n")
    };
    format!(
        "{}\n\n\
         The licences come in layers, by the audience the repository declares (see\n\
         [Audience](declaration.md#audience)), since what a licence asks depends on\n\
         whether the software is passed on. A permissive licence asks only that its text\n\
         go along, and fits every case. Weak copyleft takes effect when the software is\n\
         passed on: in a published crate or in firmware at a customer it binds the\n\
         organization, in a service that runs only inside the organization it mostly\n\
         does not. So the base holds for every audience, and the addition for `internal`\n\
         holds beside it for a repository that declares `internal`; `public` and\n\
         `customer` get the base alone. Strong copyleft, source-available licences and\n\
         special cases stand in no layer: a repository excepts a single package, with\n\
         its reason, in every audience. The layers are no legal assessment; where a case\n\
         is doubtful, a lawyer decides, not the list.\n\n\
         The layer follows the declared audience alone. The tool reads one audience, the\n\
         repository's; a unit carries none. It does not know whether the software of an\n\
         `internal` repository is passed on. One case therefore stays open: a repository\n\
         that declares `internal` although its software leaves the organization,\n\
         delivered to a customer who never sees the source or published from a private\n\
         repository, gets the addition as well. Until\n\
         [#415](https://github.com/Nebensound/pipeline/issues/415) is decided, only the\n\
         review holds such a repository to the base.\n\n\
         A licence stands in the base when it is permissive, asking for no more than\n\
         keeping a notice and putting no condition on the code that uses it, and a\n\
         package in the dependencies of a repository of the organization, whether it\n\
         calls the pipeline yet or not, offers no other licence allowed here. A licence\n\
         only ever offered beside one allowed here, as in `MIT OR Apache-2.0`, does not\n\
         need to be allowed itself. Allowing a licence does not admit it with an\n\
         exception clause the list does not name: a package whose licence carries one\n\
         needs that combination on the list, or an exception with its reason. Each\n\
         licence of the base stands with its reason, which names the package that needs\n\
         it:\n\n{}\n\n\
         A licence stands in the addition for `internal` when it is weak copyleft, which\n\
         takes effect only once the software is passed on and reaches no further than\n\
         the code under it, and a package in the dependencies of a repository of the\n\
         organization offers no other licence allowed for `internal`. Each licence of\n\
         the addition stands with its reason, which names the package that needs it:\n\n{}",
        section(
            "Rust dependency policy",
            "What the dependencies of every Rust workspace are held to, in the Rust check,\n\
             by cargo-deny (see [the tool](tool.md#dependencies)). A git source and a\n\
             dependency by path outside the repository are errors, and so is every licence\n\
             not allowed here for the repository's audience; the repository's own\n\
             unpublished packages are not judged. An unmaintained or unsound package counts\n\
             wherever it stands in the graph, and several versions of one package are no\n\
             finding. Only the defaults hold the policy; a repository adds exceptions, each\n\
             with a reason, in `rust-dependencies.toml` at its root.",
            &["Setting", "Value"],
            &rows,
        ),
        layer(&policy.licenses),
        layer(&policy.internal_licenses),
    )
}

fn excluded(central: &Central) -> String {
    let rows: Vec<Vec<String>> = central
        .defaults()
        .exclude
        .iter()
        .map(|entry| {
            let reason = if entry.only_if_empty {
                format!("{}; only while the file is empty", entry.reason)
            } else {
                entry.reason.to_string()
            };
            vec![code(&entry.path), cell(&reason)]
        })
        .collect();
    section(
        "Excluded everywhere",
        "What nobody checks, in any repository. A declaration can pull an entry back in\n\
         with `[[include]]`; it cannot add a pattern of its own. An entry that holds only\n\
         while the file is empty excuses nothing once the file holds content.",
        &["Pattern", "Reason"],
        &rows,
    )
}

/// A heading, a sentence and a table.
fn section(heading: &str, sentence: &str, header: &[&str], rows: &[Vec<String>]) -> String {
    format!(
        "## {heading}\n\n{sentence}\n\n{}",
        table(header, rows).join("\n")
    )
}

/// A table the way Prettier aligns it.
fn table(header: &[&str], rows: &[Vec<String>]) -> Vec<String> {
    let header: Vec<String> = header.iter().map(|title| (*title).to_owned()).collect();
    let widths: Vec<usize> = (0..header.len())
        .map(|column| {
            std::iter::once(&header)
                .chain(rows)
                .map(|row| row[column].chars().count())
                .fold(3, usize::max)
        })
        .collect();
    let line = |cells: &[String]| {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .map(|(text, width)| format!("{text:width$}"))
            .collect();
        format!("| {} |", padded.join(" | "))
    };
    let rule: Vec<String> = widths.iter().map(|width| "-".repeat(*width)).collect();
    let mut lines = vec![line(&header), line(&rule)];
    lines.extend(rows.iter().map(|row| line(row)));
    lines
}

/// Text as a table cell holds it: a `|` would end the cell.
fn cell(text: &str) -> String {
    text.replace('|', "\\|")
}

/// A name as code.
fn code<T: Display + ?Sized>(name: &T) -> String {
    cell(&format!("`{name}`"))
}

/// A list of names as code, or that there is none.
fn codes<T: Display>(names: &[T]) -> String {
    if names.is_empty() {
        return none();
    }
    names.iter().map(code).collect::<Vec<_>>().join(", ")
}

/// The targets of a build, each as code with the runner it is built on, or
/// that there are none.
fn targets_of(targets: &std::collections::BTreeMap<String, String>) -> String {
    if targets.is_empty() {
        return none();
    }
    targets
        .iter()
        .map(|(target, runner)| format!("{} on {}", code(target), code(runner)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// An empty cell, said out loud.
fn none() -> String {
    "none".to_owned()
}

/// The platforms there is a download for, or that one package serves all.
fn platforms(downloads: &std::collections::BTreeMap<Platform, Download>) -> String {
    if downloads.contains_key(&Platform::Any) {
        return "one package for every platform".to_owned();
    }
    codes(&downloads.keys().collect::<Vec<_>>())
}

/// The builds of a program, and the companions installed with it.
fn companions(builds: String, companions: &[Companion]) -> String {
    if companions.is_empty() {
        return builds;
    }
    let pinned: Vec<String> = companions
        .iter()
        .map(|companion| format!("{} {}", code(&companion.name), code(&companion.version)))
        .collect();
    format!("{builds}, with {}", pinned.join(", "))
}

/// Where a preset publishes.
fn publish(publish: &Publish) -> String {
    match publish {
        Publish::Nothing => "nothing".to_owned(),
        Publish::To(targets) => codes(targets),
    }
}
