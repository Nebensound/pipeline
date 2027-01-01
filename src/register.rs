//! The central register of presets, version writers, checks, builds,
//! targets, the programs and runtimes the checks and builds call, and the
//! container images a build starts.
//!
//! It is data, not code, and it is compiled into this crate. A repository
//! therefore never holds a copy that could fall behind: adopting a change to
//! the register means raising this crate.

use std::collections::BTreeMap;

use serde::Deserialize;
use thiserror::Error;

use crate::model::Publish;
use crate::names::{
    ArtifactKind, BuildName, CheckName, EcosystemName, Extension, ImageName, PresetName,
    ProgramName, RuntimeName, TargetName, VersionWriterName,
};
use crate::path::RelativePath;
use crate::programs::{
    Digest, Installer, Program, Runtime, at_least, download_problem, is_version,
};

/// The vocabulary as it stands in `register.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Register {
    /// Every offered version writer, by name.
    pub version: BTreeMap<VersionWriterName, VersionWriter>,
    /// Every offered check, by name.
    pub check: BTreeMap<CheckName, Check>,
    /// Every offered build, by name.
    pub build: BTreeMap<BuildName, Build>,
    /// Every offered publication target, by name.
    pub target: BTreeMap<TargetName, Target>,
    /// Every offered preset, by name.
    pub preset: BTreeMap<PresetName, Preset>,
    /// Every package ecosystem Dependabot can watch.
    pub ecosystem: BTreeMap<EcosystemName, Ecosystem>,
    /// Every program a check or a build calls, pinned.
    #[serde(default)]
    pub program: BTreeMap<ProgramName, Program>,
    /// Every runtime a program runs on, pinned.
    #[serde(default)]
    pub runtime: BTreeMap<RuntimeName, Runtime>,
    /// Every container image a build starts, pinned.
    #[serde(default)]
    pub image: BTreeMap<ImageName, Image>,
}

/// A container image a build starts, pinned to one version by its digest.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    /// Its repository on the registry it comes from, such as `moby/buildkit`
    /// on Docker Hub.
    pub repository: String,
    /// The tag of the version pinned.
    pub tag: String,
    /// The digest the registry states for the tag. The image is pulled by it,
    /// so the tag only says which version it is.
    pub digest: Digest,
}

impl Image {
    /// The reference the image is pulled by: repository, tag and digest.
    #[must_use]
    pub fn reference(&self) -> String {
        format!("{}:{}@{}", self.repository, self.tag, self.digest)
    }
}

/// How an ecosystem is recognized.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Ecosystem {
    /// The name Dependabot knows it by.
    pub package_ecosystem: String,
    /// The files it is recognized by in the tree.
    pub manifests: Vec<String>,
    /// The lockfile that belongs to a manifest of the ecosystem, when the
    /// ecosystem knows one.
    #[serde(default)]
    pub lockfile: Option<Lockfile>,
}

/// The lockfile that belongs to a manifest, and where it stands.
///
/// Its name is one of the lockfiles the register names (see
/// [`Register::is_lockfile`]), so that a lockfile is told in one place: a
/// register that names another is refused.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lockfile {
    /// The file name of the manifest it belongs to.
    pub manifest: String,
    /// Its own file name.
    pub name: String,
    /// Where it stands, seen from the manifest.
    pub stands: Stands,
}

/// Where a lockfile stands, seen from its manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stands {
    /// In the folder of the manifest.
    Manifest,
    /// In the root of the Cargo workspace the manifest's package belongs to,
    /// found the way Cargo finds it ([`crate::workspace`]).
    CargoWorkspaceRoot,
}

impl std::fmt::Display for Stands {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Manifest => "beside the manifest",
            Self::CargoWorkspaceRoot => "in the root of the Cargo workspace",
        })
    }
}

/// A format-aware writer of the derived copy of a unit's version.
///
/// How the copy is written is the knowledge of the tool, not of the register.
/// The entry makes the name one a pipeline may select, and says in words what
/// it writes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionWriter {
    /// The derived copy it writes, in words.
    pub copy: String,
}

/// What a check covers.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    /// The extensions it promises to cover completely.
    pub extensions: Vec<Extension>,
    /// Whole file names it covers, for the files that no extension tells
    /// apart. A `*` in one stands for one character or more.
    #[serde(default)]
    pub filenames: Vec<String>,
    /// Whole file names that are never committed, each with the words of
    /// the finding on one Git tracks: the files this check covers stand in
    /// their place. No check covers such a name, so a tracked one fails phase
    /// 0 as any file no check covers does, with these words in place of the
    /// advice to add a check.
    #[serde(default, rename = "not-committed")]
    pub not_committed: BTreeMap<String, String>,
    /// The programs it calls.
    #[serde(default)]
    pub programs: Vec<ProgramName>,
    /// The Rust toolchain it measures coverage on, as rustup names it: a
    /// nightly pinned by date, on top of the toolchain the workspace pins.
    #[serde(default, rename = "coverage-toolchain")]
    pub coverage_toolchain: Option<String>,
    /// Which side it is on: whether it only reads the repository's files or
    /// runs code of the repository. Every check the tool runs names it; a
    /// check that is not written yet names none, since its side is decided
    /// when it is written.
    #[serde(default)]
    pub kind: Option<Side>,
}

impl Check {
    /// Whether it covers files of this whole name by one of its
    /// [`Check::filenames`].
    fn names(&self, name: &str) -> bool {
        self.filenames
            .iter()
            .any(|known| match known.split_once('*') {
                Some((before, after)) => name
                    .strip_prefix(before)
                    .and_then(|rest| rest.strip_suffix(after))
                    .is_some_and(|between| !between.is_empty()),
                None => known == name,
            })
    }
}

/// Which side a check is on. The two never share a job.
///
/// A build names none: it runs code of the repository by definition, so it
/// executes, and the register says so once instead of on every build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Side {
    /// It runs only programs of the pipeline on the repository's files, with
    /// configuration that is data.
    Reading,
    /// It runs code of the repository: its build scripts, its tests.
    Executing,
}

impl Side {
    /// The name the register gives it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reading => "reading",
            Self::Executing => "executing",
        }
    }
}

/// What a build produces, and what it needs to produce it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Build {
    /// The kind of artifact it leaves behind.
    pub produces: ArtifactKind,
    /// The version writers a unit that declares it must select: the artifact
    /// carries the version they write, and without them whatever version its
    /// sources hold.
    #[serde(default)]
    pub requires_version: Vec<VersionWriterName>,
    /// The files a unit it builds must hold, each relative to the unit's
    /// path: what the build reads and fails without.
    #[serde(default)]
    pub requires_file: Vec<RelativePath>,
    /// The programs it calls, each pinned under `[program.*]`.
    #[serde(default)]
    pub programs: Vec<ProgramName>,
    /// The container images it starts, each pinned under `[image.*]`.
    #[serde(default)]
    pub images: Vec<ImageName>,
    /// The platforms it builds for, each as Rust names its target, such as
    /// `x86_64-unknown-linux-musl`, with the label of the runner it is built
    /// and tested on. A build with targets builds once per target, each in a
    /// job of its own on that runner; one without builds once. They are no
    /// publish targets (`[target.*]`).
    ///
    /// Only a build of [`TARGETED_BUILDS`] lists targets, and it lists at
    /// least one. Each target is for a platform [`platform`] knows, and no two
    /// are for the same one, so that a machine has at most one target to
    /// build.
    #[serde(default)]
    pub targets: BTreeMap<String, String>,
    /// Whether the release stage signs what the build hands on: every asset a
    /// release takes from it gets its signature beside it
    /// ([`crate::release::signature`]), and without the key nothing is
    /// released.
    #[serde(default)]
    pub signed: bool,
}

/// The builds that read their targets and build once for each: the others
/// build once, so a target listed for them would only repeat that build.
pub const TARGETED_BUILDS: &[&str] = &["cargo-release"];

/// The processor and the operating system of a target, as
/// `std::env::consts::ARCH` and `std::env::consts::OS` name those of a
/// machine: the first part of its name, and `linux` for a Linux target or
/// `macos` for an Apple one. [`None`] for a target of any other system.
#[must_use]
pub fn platform(target: &str) -> Option<(&str, &str)> {
    let arch = target.split('-').next().unwrap_or_default();
    if target.ends_with("-apple-darwin") {
        Some((arch, "macos"))
    } else if target.split('-').any(|part| part == "linux") {
        Some((arch, "linux"))
    } else {
        None
    }
}

/// Refuses targets on a build that does not read them, a build that reads
/// them and lists none, a target of a platform [`platform`] does not know,
/// and two targets of one platform.
fn targets(name: &BuildName, build: &Build) -> Result<(), RegisterError> {
    let refused = |problem: String| RegisterError::Targets {
        holder: name.to_string(),
        problem,
    };
    let targeted = TARGETED_BUILDS.contains(&name.as_str());
    if !targeted {
        return if build.targets.is_empty() {
            Ok(())
        } else {
            Err(refused(
                "lists targets, and only a build that builds once for each target lists any"
                    .to_owned(),
            ))
        };
    }
    if build.targets.is_empty() {
        return Err(refused(
            "builds once for each of its targets, and lists none".to_owned(),
        ));
    }
    let mut seen: BTreeMap<(&str, &str), &str> = BTreeMap::new();
    for target in build.targets.keys() {
        let Some(this) = platform(target) else {
            return Err(refused(format!(
                "lists the target {target:?}, which is for neither Linux nor macOS"
            )));
        };
        if let Some(other) = seen.insert(this, target) {
            return Err(refused(format!(
                "lists the targets {other:?} and {target:?}, both for {} on {}, so a machine of \
                 that platform could not tell which to build",
                this.1, this.0
            )));
        }
    }
    Ok(())
}

/// What a target takes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Target {
    /// The artifact kinds it accepts.
    pub accepts: Vec<ArtifactKind>,
    /// A check the unit must run before it may publish here.
    #[serde(default)]
    pub requires_check: Option<CheckName>,
    /// Whether packages published here require each other by version: a
    /// registry, which resolves what a package requires from the versions it
    /// holds. What such a package requires by path, and the commit at hand does
    /// not touch, must have a release already, or the pull request fails with
    /// `unreleased-requirement` ([`crate::requirements`]).
    #[serde(default)]
    pub dependencies_by_version: bool,
}

/// A named pipeline, looked up instead of written out.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    /// The version writers that receive the unit's version as a derived copy.
    #[serde(default)]
    pub version: Vec<VersionWriterName>,
    /// Checks beyond the base set.
    pub check: Vec<CheckName>,
    /// The build, if the preset builds anything.
    #[serde(default)]
    pub build: Option<BuildName>,
    /// Where the artifact goes.
    pub publish: Publish,
    /// The ecosystems Dependabot watches for it.
    #[serde(default)]
    pub dependabot: Vec<EcosystemName>,
}

/// Why a register could not be read.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum RegisterError {
    /// The TOML did not parse, or did not match the shape above.
    #[error("the register is not readable: {0}")]
    Unreadable(#[from] toml::de::Error),
    /// An entry pointed at a name no other entry defines.
    #[error("{holder} refers to the {kind} {name:?}, which the register does not define")]
    Dangling {
        /// The entry that holds the dangling reference.
        holder: String,
        /// What kind of name it referred to.
        kind: &'static str,
        /// The name.
        name: String,
    },
    /// A program or runtime pins something that is not a version.
    #[error("{holder} pins {version:?}, and a version here is three numbers, such as 1.2.3")]
    Version {
        /// The program or runtime.
        holder: String,
        /// What it pins.
        version: String,
    },
    /// A program or runtime has downloads that do not fit it.
    #[error("{holder} {problem}")]
    Download {
        /// The program or runtime.
        holder: String,
        /// What does not fit.
        problem: &'static str,
    },
    /// A program's lowest runtime version is missing, stray or above the
    /// version the register pins for that runtime.
    #[error("{holder} {problem}")]
    Minimum {
        /// The program.
        holder: String,
        /// What does not fit.
        problem: String,
    },
    /// A check names a file as never committed that a check covers: a
    /// tracked one would then be checked instead of refused.
    #[error(
        "{holder} names {name:?} as a file that is never committed, and the check {covering} \
         covers it"
    )]
    Committed {
        /// The check that names it.
        holder: String,
        /// The file name.
        name: String,
        /// The check that covers it.
        covering: String,
    },
    /// A build's targets do not fit it: see [`Build::targets`].
    #[error("the build {holder} {problem}")]
    Targets {
        /// The build.
        holder: String,
        /// What does not fit.
        problem: String,
    },
}

/// Refuses a program on a runtime that names no lowest version of it, one on
/// no runtime that names one, and a lowest version above the version the
/// register pins for the runtime: the pinned runtime could not run it.
fn minimum(
    holder: &ProgramName,
    runtime: Option<(&RuntimeName, &Runtime)>,
    minimum: Option<&str>,
) -> Result<(), RegisterError> {
    let problem = match (runtime, minimum) {
        (None, None) => return Ok(()),
        (Some(_), None) => "runs on a runtime, so it names the lowest version of it that it runs \
                            on (`runtime-minimum`)"
            .to_owned(),
        (None, Some(_)) => "names a `runtime-minimum`, and runs on no runtime".to_owned(),
        (Some((name, runtime)), Some(minimum)) => {
            pinned(&format!("the `runtime-minimum` of {holder}"), minimum)?;
            if at_least(&runtime.version, minimum) {
                return Ok(());
            }
            format!(
                "needs {name} {minimum} or later, and the register pins {name} {}",
                runtime.version
            )
        }
    };
    Err(RegisterError::Minimum {
        holder: holder.to_string(),
        problem,
    })
}

/// Refuses a companion of a program on no runtime, whose installer would put
/// it in place, and one whose version is not three numbers.
fn companions(
    name: &ProgramName,
    program: &Program,
    on_runtime: bool,
) -> Result<(), RegisterError> {
    if !on_runtime && !program.companions.is_empty() {
        return Err(RegisterError::Download {
            holder: name.to_string(),
            problem: "names a companion, and only a program on a runtime has one",
        });
    }
    for companion in &program.companions {
        pinned(
            &format!("the companion {} of {name}", companion.name),
            &companion.version,
        )?;
    }
    Ok(())
}

/// Refuses a library that nothing puts in place, and gems with a command.
///
/// A program without a command is a library, which only npm puts where a
/// check finds it, and the gems the tool unpacks are always one: nothing puts
/// a command of theirs in place.
fn library(
    name: &ProgramName,
    program: &Program,
    installer: Option<Installer>,
) -> Result<(), RegisterError> {
    let problem = match (installer, &program.command) {
        (Some(Installer::Gem), Some(_)) => {
            "names a command, and gems are unpacked as a library, which the tool starts through \
             Ruby with a script of its own"
        }
        (Some(Installer::Npm | Installer::Gem), _) | (_, Some(_)) => return Ok(()),
        (_, None) => {
            "names no command, and only a package installed with npm or unpacked from gems may \
             be a library"
        }
    };
    Err(RegisterError::Download {
        holder: name.to_string(),
        problem,
    })
}

/// Refuses a pinned version that is not three numbers.
fn pinned(holder: &dyn std::fmt::Display, version: &str) -> Result<(), RegisterError> {
    if is_version(version) {
        Ok(())
    } else {
        Err(RegisterError::Version {
            holder: holder.to_string(),
            version: version.to_owned(),
        })
    }
}

/// The register this crate was built with.
pub const BUILTIN_REGISTER: &str = include_str!("../register.toml");

/// The defaults this crate was built with.
pub const BUILTIN_DEFAULTS: &str = include_str!("../defaults.toml");

impl Register {
    /// The register compiled into this crate.
    ///
    /// # Errors
    ///
    /// Returns [`RegisterError`] only when this crate was built with a broken
    /// register, which its own tests rule out.
    pub fn builtin() -> Result<Self, RegisterError> {
        Self::parse(BUILTIN_REGISTER)
    }

    /// Reads a register, and refuses one whose entries point at nothing.
    ///
    /// # Errors
    ///
    /// Returns [`RegisterError`] if the TOML does not parse or a preset, build
    /// or target names something the register does not define.
    pub fn parse(source: &str) -> Result<Self, RegisterError> {
        let register: Self = toml::from_str(source)?;
        register.resolved()?;
        Ok(register)
    }

    fn resolved(&self) -> Result<(), RegisterError> {
        let dangling = |holder: &dyn std::fmt::Display, kind, name: &dyn std::fmt::Display| {
            RegisterError::Dangling {
                holder: holder.to_string(),
                kind,
                name: name.to_string(),
            }
        };

        self.checks_resolved()?;
        // The runtimes first: a program's lowest runtime version is held
        // against the version its runtime pins, which has to be one itself.
        for (name, runtime) in &self.runtime {
            pinned(name, &runtime.version)?;
            // A runtime without a build comes from the computer alone.
            if runtime.download.is_empty() {
                continue;
            }
            if let Some(problem) = download_problem(&runtime.download, false) {
                return Err(RegisterError::Download {
                    holder: name.to_string(),
                    problem,
                });
            }
        }
        for (name, program) in &self.program {
            let runtime = match &program.runtime {
                Some(runtime) => Some((
                    runtime,
                    self.runtime
                        .get(runtime)
                        .ok_or_else(|| dangling(name, "runtime", runtime))?,
                )),
                None => None,
            };
            pinned(name, &program.version)?;
            if let Some(problem) = download_problem(&program.download, runtime.is_some()) {
                return Err(RegisterError::Download {
                    holder: name.to_string(),
                    problem,
                });
            }
            minimum(name, runtime, program.runtime_minimum.as_deref())?;
            companions(name, program, runtime.is_some())?;
            library(name, program, runtime.map(|(_, runtime)| runtime.installer))?;
        }
        self.builds_resolved()?;
        for (name, target) in &self.target {
            if let Some(check) = &target.requires_check
                && !self.check.contains_key(check)
            {
                return Err(dangling(name, "check", check));
            }
        }
        for (name, ecosystem) in &self.ecosystem {
            if let Some(lockfile) = &ecosystem.lockfile
                && !self.is_lockfile(&lockfile.name)
            {
                return Err(dangling(name, "lockfile", &lockfile.name));
            }
        }
        for (name, preset) in &self.preset {
            for writer in &preset.version {
                if !self.version.contains_key(writer) {
                    return Err(dangling(name, "version writer", writer));
                }
            }
            for check in &preset.check {
                if !self.check.contains_key(check) {
                    return Err(dangling(name, "check", check));
                }
            }
            if let Some(build) = &preset.build
                && !self.build.contains_key(build)
            {
                return Err(dangling(name, "build", build));
            }
            for ecosystem in &preset.dependabot {
                if !self.ecosystem.contains_key(ecosystem) {
                    return Err(dangling(name, "ecosystem", ecosystem));
                }
            }
            if let Publish::To(targets) = &preset.publish {
                for target in targets {
                    if !self.target.contains_key(target) {
                        return Err(dangling(name, "target", target));
                    }
                }
            }
        }
        Ok(())
    }

    /// Refuses a check that names a program the register does not define, and
    /// one that names a file as never committed that a check covers.
    fn checks_resolved(&self) -> Result<(), RegisterError> {
        for (name, check) in &self.check {
            for program in &check.programs {
                if !self.program.contains_key(program) {
                    return Err(RegisterError::Dangling {
                        holder: name.to_string(),
                        kind: "program",
                        name: program.to_string(),
                    });
                }
            }
            for file in check.not_committed.keys() {
                if let Some(covering) = self.check_for(file) {
                    return Err(RegisterError::Committed {
                        holder: name.to_string(),
                        name: file.clone(),
                        covering: covering.to_string(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Refuses a build that names a version writer, a program or an image
    /// the register does not define, and one whose targets do not fit it.
    fn builds_resolved(&self) -> Result<(), RegisterError> {
        let dangling =
            |holder: &BuildName, kind, name: &dyn std::fmt::Display| RegisterError::Dangling {
                holder: holder.to_string(),
                kind,
                name: name.to_string(),
            };
        for (name, build) in &self.build {
            for writer in &build.requires_version {
                if !self.version.contains_key(writer) {
                    return Err(dangling(name, "version writer", writer));
                }
            }
            for program in &build.programs {
                if !self.program.contains_key(program) {
                    return Err(dangling(name, "program", program));
                }
            }
            for image in &build.images {
                if !self.image.contains_key(image) {
                    return Err(dangling(name, "image", image));
                }
            }
            targets(name, build)?;
        }
        Ok(())
    }

    /// The programs these checks call, each once, in name order.
    #[must_use]
    pub fn programs_of<'a>(
        &'a self,
        checks: impl IntoIterator<Item = &'a CheckName>,
    ) -> Vec<(&'a ProgramName, &'a Program)> {
        let mut names: Vec<&ProgramName> = checks
            .into_iter()
            .filter_map(|check| self.check.get(check))
            .flat_map(|check| &check.programs)
            .collect();
        names.sort();
        names.dedup();
        names
            .into_iter()
            .filter_map(|name| self.program.get_key_value(name))
            .collect()
    }

    /// The ecosystem whose manifest this file is, if it is one.
    #[must_use]
    pub fn ecosystem_of(&self, path: &str) -> Option<&EcosystemName> {
        let name = path.rsplit('/').next().unwrap_or(path);
        self.ecosystem
            .iter()
            .find(|(_, definition)| definition.manifests.iter().any(|known| known == name))
            .map(|(ecosystem, _)| ecosystem)
    }

    /// Whether this file is a lockfile the register names: a whole file name
    /// that a check covers and that ends in `.lock`. A check covers a lockfile
    /// by its name, never by the extension `.lock`, which formats that have
    /// nothing in common share; its building block parses it and leaves its
    /// formatting alone.
    #[must_use]
    pub fn is_lockfile(&self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        // Matched as exactly as the names are, so `.LOCK` is no lockfile.
        name.rsplit_once('.')
            .is_some_and(|(_, ending)| ending == "lock")
            && self.check.values().any(|definition| definition.names(name))
    }

    /// The words of the finding on a file that is never committed, if a
    /// check names it as one ([`Check::not_committed`]), matched by its whole
    /// name as [`Register::check_for`] matches `filenames`.
    #[must_use]
    pub fn not_committed(&self, path: &str) -> Option<&str> {
        let name = path.rsplit('/').next().unwrap_or(path);
        self.check
            .values()
            .find_map(|definition| definition.not_committed.get(name))
            .map(String::as_str)
    }

    /// The check that covers a file, if any check does: the one that names
    /// it by its whole name, else the one that covers its extension. So the
    /// flow file of Node-RED, such as `flows.json`, is the business of the check
    /// `node-red` and not of `json`.
    #[must_use]
    pub fn check_for(&self, path: &str) -> Option<&CheckName> {
        let name = path.rsplit('/').next().unwrap_or(path);
        let by_name = self
            .check
            .iter()
            .find(|(_, definition)| definition.names(name));
        let covering = by_name.or_else(|| {
            let extension = Extension::of(path)?;
            self.check
                .iter()
                .find(|(_, definition)| definition.extensions.contains(&extension))
        });
        covering.map(|(check, _)| check)
    }
}
