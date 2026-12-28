//! `nebensound-repo build`: one build of one unit, the way the job of a build
//! entry runs it ([`crate::entry::Work::Build`]).
//!
//! The call has the shape of `run`: `build <build> <unit>`, the build as the
//! register names it and the unit's path as the plan names it. The unit has to
//! be one the plan starts that build for; any other is refused before anything
//! runs. What a build needs it works out from the repository at the commit of
//! the run: the version writers have run before it in the same job, so the
//! files carry the version of the run. What it hands on, it names as outputs
//! of the step (`GITHUB_OUTPUT`), the same two for every build: `artifact`,
//! the name of the artifact, and `path`, its one file, for the generic step
//! that uploads it.
//!
//! The gate decides, as for `run`: a call outside a workflow run opens with the
//! line that says so ([`crate::run::OUTSIDE`]). A build starts Cargo and the
//! Rust toolchain under the rule the Rust check starts them under
//! ([`crate::toolchain`]): without the variables that steer them, and without
//! hunting down the settings that come as files. The image build starts
//! Docker and Trivy under a rule of the same kind ([`docker::steers`]). The
//! build of a site from `AsciiDoc` documents starts Node.js with
//! Asciidoctor.js as the check `asciidoc` starts it, and Ruby with
//! Asciidoctor PDF ([`asciidoctor_pdf`]); the build of a site from files as
//! they are and the build of Node-RED flows start no program; the build of a
//! document starts the Typst compiler as the check `typst` starts it; the
//! build of firmware from a `PlatformIO` project starts `PlatformIO` Core under a
//! rule of its own ([`platformio::steers`]); and the build of firmware from
//! `ESPHome` configurations starts Docker, with the image of `ESPHome`.
//!
//! The builds are `asciidoctor` ([`asciidoctor`](mod@asciidoctor)),
//! `cargo-package` ([`cargo_package`]), `cargo-release` ([`cargo_release`]),
//! `docker` ([`docker`](mod@docker)), `esphome` ([`esphome`](mod@esphome)),
//! `node-red` ([`node_red`]), `platformio`
//! ([`platformio`](mod@platformio)), `static` (the module `r#static`, as
//! `static` is a keyword of Rust) and `typst` ([`typst`](mod@typst)).

pub mod asciidoctor;
pub mod asciidoctor_pdf;
pub mod cargo_package;
pub mod cargo_release;
pub mod docker;
pub mod esphome;
pub mod node_red;
pub mod platformio;
pub mod r#static;
pub mod typst;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::Register;
use crate::names::VersionWriterName;
use crate::path::RelativePath;
use crate::repository::Repository;
use crate::setup::Environment;
use crate::setup::find;
use crate::workflow::{Log, Variables};

/// One of the builds `build` carries out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Build {
    /// A page and a PDF of every `AsciiDoc` document of the unit that no
    /// other includes, each page standing alone, in a site packed into one
    /// tar file.
    Asciidoctor,
    /// The one Cargo package at the unit's path, packaged and tested from its
    /// own contents.
    CargoPackage,
    /// The one binary of the Cargo package at the unit's path, built in
    /// release for the target of this machine, started and archived.
    CargoRelease,
    /// The image of the unit's `deploy/Dockerfile`, built, started, held to a
    /// user other than root and scanned.
    Docker,
    /// Every device configuration of the unit, compiled with `ESPHome`: the
    /// firmware in one archive, or the proof that they compile.
    Esphome,
    /// The Node-RED flow files of the unit with a manifest, in one archive.
    NodeRed,
    /// The firmware of every environment the unit's `platformio.ini` builds
    /// by default, in one archive.
    Platformio,
    /// The files of the unit that Git tracks, as they are, in a site packed
    /// into one tar file.
    Static,
    /// The PDF of the unit's one Typst document, the file of the unit that no
    /// other reads, compiled under the limits of the check `typst`.
    Typst,
}

impl Build {
    /// The build of this name, if `build` carries it out.
    #[must_use]
    pub fn of(name: &str) -> Option<Self> {
        match name {
            "asciidoctor" => Some(Self::Asciidoctor),
            "cargo-package" => Some(Self::CargoPackage),
            "cargo-release" => Some(Self::CargoRelease),
            "docker" => Some(Self::Docker),
            "esphome" => Some(Self::Esphome),
            "node-red" => Some(Self::NodeRed),
            "platformio" => Some(Self::Platformio),
            "static" => Some(Self::Static),
            "typst" => Some(Self::Typst),
            _ => None,
        }
    }

    /// The name the register gives it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Asciidoctor => "asciidoctor",
            Self::CargoPackage => "cargo-package",
            Self::CargoRelease => "cargo-release",
            Self::Docker => "docker",
            Self::Esphome => "esphome",
            Self::NodeRed => "node-red",
            Self::Platformio => "platformio",
            Self::Static => "static",
            Self::Typst => "typst",
        }
    }

    /// Whether it takes the unit's version of the run from the plan: the
    /// image build labels the image with it, the release build holds what
    /// the binary's `--version` prints to it, the firmware build hands it to
    /// the code and names the firmware after it, the build of flows writes it
    /// into the manifest, and the builds of a site and of a document name
    /// their artifacts after it. A crate carries the version
    /// the writer wrote into its manifest instead.
    #[must_use]
    pub fn takes_version(self) -> bool {
        matches!(
            self,
            Self::Asciidoctor
                | Self::Docker
                | Self::CargoRelease
                | Self::Esphome
                | Self::NodeRed
                | Self::Platformio
                | Self::Static
                | Self::Typst
        )
    }
}

/// The machine a build runs on, as far as the image build and the release
/// build ask about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    /// Its operating system, as `std::env::consts::OS` names it.
    pub os: String,
    /// Its processor, as `std::env::consts::ARCH` names it.
    pub arch: String,
    /// Where the kernel shows its processes: `/proc`.
    pub processes: PathBuf,
    /// How long a started image is given to become healthy.
    pub patience: Duration,
    /// How long the build waits between two looks at it.
    pub interval: Duration,
    /// How long a binary the release build made is given to answer
    /// `--version`.
    pub answer: Duration,
}

impl Machine {
    /// This machine: five minutes for an image to become healthy, looked at
    /// every second, and thirty seconds for a binary to answer `--version`.
    #[must_use]
    pub fn current() -> Self {
        Self {
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            processes: PathBuf::from("/proc"),
            patience: Duration::from_secs(300),
            interval: Duration::from_secs(1),
            answer: Duration::from_secs(30),
        }
    }
}

/// What a build runs with.
pub struct Context<'a> {
    /// The repository: the commit the artifact is built from.
    pub repository: &'a Repository,
    /// The files of the repository that a check of the register, by its
    /// name, covers below the unit, less what `[[exclude]]` takes out, in
    /// path order, as `nebensound-repo files` lists them for the unit that
    /// runs the check.
    pub covered: &'a dyn Fn(&str) -> Vec<RelativePath>,
    /// The files of the repository below the unit whose kind a check of the
    /// register, by its name, covers and that an `[[exclude]]` entry takes
    /// out as a whole, in path order: the files of that kind that `covered`
    /// leaves out. The build of a Typst document fails on each, since it
    /// needs every Typst file of the unit to tell which one is the document.
    pub excluded: &'a dyn Fn(&str) -> Vec<RelativePath>,
    /// The files of the repository that Git tracks below the unit, in path
    /// order, as [`crate::files::below`] lists them.
    pub files: &'a [RelativePath],
    /// Every file Git tracks, as a path from the repository root: the build
    /// of a document hands Typst the font files among them, as the check
    /// `typst` does.
    pub tracked: &'a [RelativePath],
    /// The repository root, as an absolute path without links.
    pub root: &'a Path,
    /// Where the programs are looked for: the `PATH`.
    pub search_path: &'a OsStr,
    /// Where a build makes the folders it removes again.
    pub temp: &'a Path,
    /// The variables of the run: where the outputs of the step and its
    /// summary go, and which repository it belongs to.
    pub variables: Variables<'a>,
    /// The register: the programs and images a build calls.
    pub register: &'a Register,
    /// This computer, for finding the programs of the register.
    pub env: &'a Environment,
    /// The machine the build runs on.
    pub machine: &'a Machine,
    /// The unit's name, [`None`] for the repository itself.
    pub component: Option<&'a str>,
    /// The unit's version of this run, as the plan gives it: on a pull
    /// request the one its merge would get, with `-pr.<number>` behind it.
    /// [`None`] when the plan gives it none.
    pub version: Option<&'a str>,
    /// The version writers the unit selects. The build `asciidoctor` holds
    /// its pages to the version of the run when the writer `asciidoc` is
    /// among them, and expects that version written into the documents: in a
    /// job the writers run before the build, and outside one
    /// `write-versions` does that. The build does not run them itself.
    pub writers: &'a [VersionWriterName],
    /// Whether the unit names a publish target. The build `esphome` hands
    /// firmware on for such a unit alone, and compiles any other with
    /// placeholders for its secrets.
    pub published: bool,
}

/// A program of the register that a build calls, `name` as the register names
/// it: the pinned copy in the tool's folder first, else the one on the
/// computer; or nothing, with why written, where `setup` is the call that
/// installs it.
pub(crate) fn program(
    context: &Context<'_>,
    name: &str,
    setup: &str,
    log: &mut Log<'_>,
) -> Option<PathBuf> {
    let entry = context
        .register
        .program
        .iter()
        .find(|(known, _)| known.as_str() == name);
    let location = entry.and_then(|(known, _)| find::locate(context.register, known, context.env));
    if let Some(location) = location {
        return Some(location.executable);
    }
    let version = entry.map_or_else(String::new, |(_, program)| format!(" {}", program.version));
    log.error(&format!(
        "{name}{version} is neither pinned in the tool's folder nor on the computer; `{setup}` \
         installs it"
    ));
    None
}

/// Runs the build of the unit, prints what its programs print, and returns
/// the exit code: 0 when it passed, 1 otherwise.
pub fn run(context: &Context<'_>, build: Build, unit: &RelativePath, log: &mut Log<'_>) -> u8 {
    let passed = match build {
        Build::Asciidoctor => asciidoctor::run(context, unit, log),
        Build::CargoPackage => cargo_package::run(context, unit, log),
        Build::CargoRelease => cargo_release::run(context, unit, log),
        Build::Docker => docker::run(context, unit, log),
        Build::Esphome => esphome::run(context, unit, log),
        Build::NodeRed => node_red::run(context, unit, log),
        Build::Platformio => platformio::run(context, unit, log),
        Build::Static => r#static::run(context, unit, log),
        Build::Typst => typst::run(context, unit, log),
    };
    u8::from(!passed)
}
