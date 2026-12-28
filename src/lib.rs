//! The tool `nebensound-repo` for the tasks of a repository: read, resolve and
//! check its `.nebensound/repo.toml`, run phase 0 on it and show the result.
//!
//! One package, a library and the program. What understands the declaration
//! ([`model`], [`register`], [`resolve`](mod@resolve),
//! [`validate`](mod@validate) and the modules they build on) is deliberately
//! free of input and output. It is handed a declaration, a register and a list
//! of the paths a repository holds, and it answers with resolved units and
//! findings. Walking a working tree, reading files and printing a report belong
//! to the modules around it, which is what keeps every rule of the declaration
//! testable without a filesystem.
//!
//! The binary is three lines. Everything else lives here so that it can be
//! checked without starting a process — and so that the interface and the
//! printed report use one analysis instead of two that can drift apart.
//!
//! What only the program needs is the feature `program`, on by default: the
//! downloading and unpacking of `setup` and the JSON Schema of the
//! declaration. Whatever builds on the library alone switches the default
//! features off and compiles neither.
//!
//! The interface is the `ui` feature and is off by default. What CI builds and
//! runs is the build without it: the report needs no terminal library, and the
//! most trusted code in the organization compiles nothing it does not call.

pub mod annotate;
pub mod assigned;
pub mod audience;
#[cfg(feature = "program")]
pub mod build;
pub mod central;
pub mod conformance;
pub mod console;
pub mod control;
#[cfg(feature = "program")]
pub mod declare;
pub mod dependabot;
#[cfg(feature = "ui")]
pub mod draw;
pub mod edit;
#[cfg(feature = "program")]
pub mod entry;
pub mod exception;
pub mod files;
pub mod finding;
#[cfg(feature = "program")]
pub mod gather;
pub mod history;
pub mod ignored;
pub mod init;
pub mod linter_config;
pub mod lockfiles;
pub mod lychee_config;
pub mod marker;
pub mod model;
pub mod names;
pub mod nesting;
#[cfg(feature = "program")]
pub mod new;
pub mod output;
pub mod packages;
pub mod path;
pub mod pattern;
pub mod plan;
pub mod programs;
pub mod publishable;
pub mod reference;
pub mod register;
#[cfg(feature = "program")]
pub mod release;
pub mod release_fields;
pub mod report;
pub mod repository;
pub mod requirements;
pub mod resolve;
pub(crate) mod ruff_config;
pub mod rules;
#[cfg(feature = "program")]
pub mod run;
pub mod rust_dependencies;
#[cfg(feature = "program")]
pub mod schema;
#[cfg(feature = "program")]
pub mod setup;
#[cfg(feature = "ui")]
pub mod terminal;
#[cfg(feature = "program")]
pub mod toolchain;
pub mod tree;
#[cfg(feature = "ui")]
pub mod ui;
pub mod unread;
pub mod validate;
pub mod version;
pub mod versions;
pub mod vscode;
#[cfg(feature = "program")]
pub mod workflow;
pub mod workspace;
pub mod writer;
#[cfg(feature = "program")]
pub mod xtask;

pub use annotate::{Annotated, Coverage, Kind, Node, annotate};
pub use central::{Central, Ruling};
pub use edit::DeclarationFile;
pub use finding::{Finding, Rule, Severity, UnitName};
pub use history::{History, UnitVersion, Versions};
pub use model::{Audience, Declaration, Edition, Pipeline, Publish, Versioning};
pub use register::Register;
pub use resolve::{Resolution, Unit, resolve};
pub use tree::Tree;
pub use validate::{Analysis, analyse, validate};
pub use version::{TagVersion, Version};

use std::ffi::OsString;
use std::fs;
use std::io::{self, IsTerminal as _, Write};
use std::path::PathBuf;

use clap::parser::ValueSource;
use clap::{Args, CommandFactory as _, FromArgMatches as _, Parser, Subcommand};
use thiserror::Error;

use crate::audience::Visibility;
use crate::console::Console;
use crate::output::Output;
use crate::path::RelativePath;
use crate::register::{BUILTIN_DEFAULTS, BUILTIN_REGISTER};
use crate::repository::{Repository, central_from};
use crate::versions::PullRequest;

/// Nothing to report.
const OK: u8 = 0;
/// The repository has a problem.
const FOUND: u8 = 1;
/// The call was wrong.
const MISUSE: u8 = 2;

/// Reads the declaration of a repository, runs phase 0 and shows the result.
#[derive(Debug, Parser)]
#[command(name = "nebensound-repo", version)]
pub struct Cli {
    /// The repository this is about.
    #[arg(short = 'C', long, default_value = ".", global = true)]
    pub repository: PathBuf,

    /// Whether the call names the repository with `-C`, rather than taking
    /// the folder it runs in.
    #[arg(skip)]
    pub repository_given: bool,

    /// What to do. Without one: check.
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// The individual calls.
#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    /// Run phase 0 and print the whole result. The default.
    Check {
        /// What GitHub knows about the repository and its declaration does
        /// not hold.
        #[command(flatten)]
        identity: IdentityArgs,
        /// How GitHub shows the repository, as a run knows it: phase 0 then
        /// holds the declared audience against it. Left out, as on a
        /// developer's machine, nothing is compared.
        #[arg(long, value_enum)]
        visibility: Option<Visibility>,
    },
    /// Write the first draft of the switch to the pipeline: the declaration,
    /// the caller of the workflow, the Dependabot configuration and the
    /// minimum files every repository holds, each only where it is missing,
    /// from the answers given as arguments and, on a terminal, asked for the
    // nebensound:allow(todo) the help of init names the marker it writes
    /// others, with a `TODO(init)` marker for every decision no answer takes,
    /// and say what it did. Overwrites nothing, stages nothing and starts no
    /// program but Git.
    Init {
        /// How GitHub shows the repository: `public` writes the audience
        /// `public`, the only one a public repository can have. Otherwise, and
        /// left out, the audience is a marker unless `--audience` answers it.
        #[arg(long, value_enum)]
        visibility: Option<Visibility>,
        /// The decisions `init` cannot take from the repository.
        #[command(flatten)]
        answers: AnswerArgs,
    },
    /// Create a repository on GitHub and open its pull request that adds the
    /// pipeline: create it with a first commit that holds no file, set and
    /// read back the merge settings of every repository of the
    /// organization, clone it into a folder of its name (or the folder `-C`
    /// names), run `init` on the branch `ci/central-pipeline` with the
    /// answers, and when no marker is left and `check` passes, commit, push
    /// and open the pull request. Checks everything it can before it
    /// creates anything, and deletes nothing. Starts gh and Git, as the
    /// person who runs it.
    #[cfg(feature = "program")]
    New {
        /// The repository to create, `<owner>/<name>`.
        #[arg(value_name = "OWNER/NAME", value_parser = new::address)]
        address: new::Address,
        /// The visibility it is created with.
        #[arg(long, value_enum)]
        visibility: Visibility,
        /// The decisions `init` cannot take from the repository. The licence
        /// follows from the visibility and the owner is the account signed
        /// in to gh unless an answer says otherwise.
        #[command(flatten)]
        answers: AnswerArgs,
    },
    /// Print the annotated tree and nothing else.
    Tree,
    /// Say what holds for one path, and why.
    Explain {
        /// The path inside the repository.
        path: String,
    },
    /// Print the `.github/dependabot.yml` the declaration and the
    /// organization's Dependabot policy give.
    Dependabot,
    /// Print which unit runs which check, as JSON for a matrix.
    Plan {
        /// For a pull request: its versions are those its squash merge would
        /// get, with `-pr.<number>` behind them.
        #[command(flatten)]
        pull_request: PullRequestArgs,
    },
    /// Print the files a check covers in a unit, less what `[[exclude]]` takes
    /// out: what its building block checks.
    Files {
        /// The check, as the register names it.
        check: String,
        /// The path of the unit, as the plan names it.
        unit: String,
        /// End every path with a zero byte instead of a line break.
        #[arg(short = 'z')]
        zero: bool,
    },
    /// Print the Rust packages `[[exclude]]` takes out as a whole, each with
    /// its reason, as JSON: what `check-rust` leaves out of every step.
    ExcludedPackages,
    /// Write the version of every unit with the version writer `cargo` that
    /// the commit touches, and the current version of each unit they depend
    /// on by path, into its Cargo.toml, its dependents and Cargo.lock, and the
    /// version of every unit with the version writer `asciidoc` that the
    /// commit touches into the header of each of its documents, in the
    /// working tree. Never committed: it is done in the checkout of a run,
    /// before building.
    WriteVersions {
        /// Take the versions from a plan `nebensound-repo plan` printed, for a
        /// checkout without the history to resolve them from. Without it they
        /// are resolved from the history, for the pull request the variables
        /// of a run name, as `declare` reads it.
        #[arg(long, value_name = "FILE")]
        plan: Option<PathBuf>,
        /// Start only from the units of the workspace Cargo finds at this
        /// path, as the package test of one workspace does; their path
        /// dependencies are followed wherever they lie. Only the writer
        /// `cargo` heeds it.
        #[arg(long, value_name = "PATH")]
        workspace: Option<String>,
    },
    /// Print the version of every unit that carries one: its current version
    /// and the version of the commit at hand.
    Version {
        /// Print the table as Markdown, for the summary of a run.
        #[arg(long)]
        markdown: bool,
        /// For a pull request: the versions its squash merge would get, with
        /// `-pr.<number>` behind them.
        #[command(flatten)]
        pull_request: PullRequestArgs,
    },
    // It describes the format, not a repository, so it reads none. Only the
    // program prints it, so it is part of the feature `program`.
    /// Print the JSON Schema of `.nebensound/repo.toml`, for editors and Taplo.
    #[cfg(feature = "program")]
    Schema,
    // Like the schema, it describes the format and reads no repository.
    /// Print the register as Markdown, as `docs/register.md` holds it.
    Register,
    /// Find or install the programs that the checks the declaration starts
    /// call: by default those on the computer, and the pinned version of what
    /// is missing.
    // Only the program downloads and unpacks, so it is part of the feature
    // `program`.
    #[cfg(feature = "program")]
    Setup {
        /// Install the pinned version of every program into the tool's folder
        /// in the user's cache directory, whatever the computer has.
        #[arg(long, conflicts_with = "check")]
        pinned: bool,
        /// Install a missing runtime without asking.
        #[arg(long, conflicts_with = "check")]
        with_runtimes: bool,
        /// Change nothing; say what is missing or differs.
        #[arg(long)]
        check: bool,
        /// Only the programs of these checks or builds, as the register
        /// names them, such as one entry of a job needs. Without any, those
        /// of every check the declaration starts.
        #[arg(value_name = "CHECK")]
        checks: Vec<String>,
    },
    /// Run one check over the files it covers in one unit, less what
    /// `[[exclude]]` takes out, with the programs `setup` finds or installs:
    /// what its building block runs. For the checks asciidoc, css,
    /// dockerfile, dotenv, html, json, markdown, node-red, platformio, python, rust,
    /// shell, toml, typst and yaml.
    // It starts the programs `setup` finds, so it is part of the feature
    // `program` as well.
    #[cfg(feature = "program")]
    Run {
        /// The versions the rust check writes before it tests a package: from
        /// a plan `nebensound-repo plan` printed, for a checkout without the
        /// history to resolve them from. Without it they are resolved from
        /// the history, as `plan` resolves them, for the pull request the
        /// variables of a run name, as `declare` reads it.
        #[arg(long, value_name = "FILE")]
        plan: Option<PathBuf>,
        /// The check, as the register names it.
        check: String,
        /// The path of the unit, as the plan names it.
        unit: String,
    },
    /// Run one build of one unit, as the job of its entry runs it after the
    /// version writers: for the builds asciidoctor, cargo-package,
    /// cargo-release, docker, esphome, node-red, platformio, static and
    /// typst. Names the artifact it leaves as outputs of the step.
    // It starts Cargo and the Rust toolchain, Docker and Trivy, Node.js with
    // Asciidoctor.js, or the Typst compiler, and unpacks what it built, so it
    // is part of the feature `program`.
    #[cfg(feature = "program")]
    Build {
        /// The unit's version of the run, which the build docker labels the
        /// image with, the build cargo-release holds the binary's `--version`
        /// to and the builds asciidoctor, static and typst name their artifacts
        /// after: from a plan `nebensound-repo plan` printed, for a checkout
        /// without the history to resolve it from. Without it, it is resolved
        /// from the history, as `plan` resolves it, for the pull request the
        /// variables of a run name, as `declare` reads it.
        #[arg(long, value_name = "FILE")]
        plan: Option<PathBuf>,
        /// The build, as the register names it.
        build: String,
        /// The path of the unit, as the plan names it.
        unit: String,
    },
    /// Write the records of this commit's versions, as the release stage on
    /// `main` does after a push: for every unit the commit touches, a tag on
    /// it and a full GitHub Release, with the archives of its build attached
    /// where it publishes to release-assets, which it fetches from the
    /// artifacts of the run, its crate uploaded where it publishes to
    /// crates.io, and its site deployed where it publishes to pages. Takes the
    /// repository, the tokens, the run and the summary of the run from the
    /// variables of a workflow run.
    // It calls GitHub through curl, as `setup` downloads, so it is part of
    // the feature `program`.
    #[cfg(feature = "program")]
    Release,
    /// Run the preparing job Declare: phase 0, the versions as a table into
    /// the log and the summary of the run, for a pull request what a release
    /// would need of them, and the plan, the units that run a check and the
    /// units that build handed on as outputs of the step. After a push to a
    /// pre-branch it says why no version is resolved instead of the table.
    /// Takes what the event says of the repository and its pull request from
    /// the variables of a workflow run, and asks GitHub for the visibility
    /// when the event names none.
    // It may call GitHub through curl, so it is part of the feature `program`.
    #[cfg(feature = "program")]
    Declare,
    /// Turn the results of the jobs the closing job Check waits for into one:
    /// the preparing job Declare, the jobs of the checks and the jobs of the
    /// builds.
    // Only a workflow run calls it, so it is part of the feature `program`.
    #[cfg(feature = "program")]
    Gather(GatherArgs),
    /// Run the repository's own checks, `cargo xtask check --all`, with the
    /// toolchain the xtask pins.
    // It starts Cargo and rustup, so it is part of the feature `program`.
    #[cfg(feature = "program")]
    Xtask,
    /// Run one entry of the check matrix or of the build matrix the preparing
    /// job hands on, when the plan of the commit at hand holds it: the reading
    /// checks of every unit, one executing check in one unit, the repository's
    /// own checks, or one build of one unit after its versions are written.
    /// Sets up the programs the entry needs first. Takes the pull request from
    /// the variables of a workflow run, as `declare` does, for a build or a
    /// check that writes the versions.
    // It starts the programs of the checks and the builds, so it is part of
    // the feature `program`.
    #[cfg(feature = "program")]
    Job {
        /// The entry, as one object of JSON, as the matrix holds it.
        entry: String,
    },
    /// Open the interface. Only in a build with the `ui` feature.
    #[cfg(feature = "ui")]
    Ui,
}

/// The results the closing job Check is handed, as GitHub names them.
#[cfg(feature = "program")]
#[derive(Debug, Clone, Args)]
pub struct GatherArgs {
    /// How the job Declare ended.
    #[arg(long, value_enum)]
    declare: gather::Outcome,
    /// How the jobs of the checks ended.
    #[arg(long, value_enum)]
    checks: gather::Outcome,
    /// How the jobs of the builds ended.
    #[arg(long, value_enum)]
    builds: gather::Outcome,
    /// The entries Declare handed the build matrix, as JSON.
    #[arg(long)]
    planned: String,
}

/// The answers `init` takes as arguments, each read as the question on a
/// terminal reads it ([`init::answers`]). Each one given empty, or `open`
/// for the licence, leaves its marker.
#[derive(Debug, Clone, Default, Args)]
pub struct AnswerArgs {
    /// For whom the repository is meant: `public`, `internal` or `customer`.
    #[arg(long, value_name = "AUDIENCE", value_parser = init::answers::audience)]
    pub audience: Option<init::Answer<model::Audience>>,
    /// What the repository is for, in one line, for the README.
    #[arg(long, value_name = "TEXT", value_parser = init::answers::purpose)]
    pub purpose: Option<init::Answer<init::answers::Purpose>>,
    /// Who owns the repository in `CODEOWNERS`: `@user` or
    /// `@organization/team`. Can be given several times.
    #[arg(long = "owner", value_name = "OWNER", value_parser = init::answers::owners)]
    pub owners: Vec<init::Answer<Vec<init::answers::Owner>>>,
    /// What `LICENSE` holds: `eupl-1.2`, `proprietary`, or `open` for a
    /// marker.
    #[arg(long, value_name = "LICENCE", value_parser = init::answers::licence)]
    pub license: Option<init::Answer<init::answers::Licence>>,
    /// Which of the presets that fit is written.
    #[arg(long, value_name = "NAME", value_parser = init::answers::preset)]
    pub preset: Option<init::Answer<names::PresetName>>,
    /// The preset written publishes where it publishes by default, instead
    /// of `publish = false`.
    #[arg(long)]
    pub publish: bool,
    /// A package `init` found that is a component, by the path of its folder.
    /// Can be given several times.
    #[arg(
        long = "component",
        value_name = "PATH",
        value_parser = init::answers::component,
        conflicts_with = "no_components"
    )]
    pub components: Vec<init::answers::Component>,
    /// None of the packages `init` found is a component.
    #[arg(long)]
    pub no_components: bool,
}

impl AnswerArgs {
    /// The answers the arguments give.
    #[must_use]
    pub fn answers(&self) -> init::Answers {
        init::Answers {
            audience: self.audience.clone().unwrap_or_default(),
            purpose: self.purpose.clone().unwrap_or_default(),
            owners: init::Answer::joined(self.owners.clone()),
            licence: self.license.clone().unwrap_or_default(),
            preset: self.preset.clone().unwrap_or_default(),
            publish: if self.publish {
                init::Answer::Is(true)
            } else {
                init::Answer::Unasked
            },
            components: if self.no_components {
                init::Answer::Is(Vec::new())
            } else if self.components.is_empty() {
                init::Answer::Unasked
            } else {
                init::Answer::Is(init::answers::once(self.components.clone()))
            },
        }
    }
}

/// The repository's name and default branch, as a run hands them in from its
/// event. Each one left out is read from Git where Git knows it.
#[derive(Debug, Clone, Default, Args)]
pub struct IdentityArgs {
    /// The repository's name, as GitHub knows it. Without it, the name the
    /// address of `origin` ends in.
    #[arg(long, value_name = "NAME", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub name: Option<String>,
    /// The repository's default branch, as GitHub knows it. Without it, the
    /// branch `refs/remotes/origin/HEAD` names.
    #[arg(long, value_name = "BRANCH", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub default_branch: Option<String>,
}

/// The pull request a call reads the repository for, if any.
#[derive(Debug, Clone, Args)]
pub struct PullRequestArgs {
    /// Read `HEAD` as the merge commit of this pull request: the versions are
    /// those its squash merge would get, with `-pr.<number>` behind them.
    #[arg(long, value_name = "NUMBER", requires = "message", value_parser = clap::value_parser!(u64).range(1..))]
    pub pull_request: Option<u64>,
    /// The message the squash merge of the pull request would carry: its
    /// title and description.
    #[arg(long, requires = "pull_request")]
    pub message: Option<String>,
}

impl PullRequestArgs {
    /// The pull request, when both are given; clap sees to it that neither
    /// comes alone.
    fn read(&self) -> Option<PullRequest> {
        self.pull_request
            .zip(self.message.clone())
            .map(|(number, message)| PullRequest { number, message })
    }
}

/// Why a call did not go through.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Failure {
    /// The repository could not be read.
    #[error(transparent)]
    Repository(#[from] repository::Error),
    /// The interface got no terminal.
    #[cfg(feature = "ui")]
    #[error("the interface got no terminal: {source}")]
    Terminal {
        /// What it was.
        source: std::io::Error,
    },
    /// The plan that was handed in does not read.
    #[error("the plan {path} does not read: {message}")]
    Plan {
        /// Where it was looked for.
        path: String,
        /// What it failed on.
        message: String,
    },
    /// The versions could not be written.
    #[error(transparent)]
    Write(#[from] writer::WriteError),
    /// The versions could not be written into the `AsciiDoc` documents.
    #[error(transparent)]
    WriteAsciidoc(#[from] writer::asciidoc::WriteError),
    /// The build that was named is not one `build` carries out.
    #[cfg(feature = "program")]
    #[error(
        "`build` carries out the builds asciidoctor, cargo-package, cargo-release, docker, \
         esphome, node-red, platformio, static and typst; {build:?} is not one of them"
    )]
    NotBuilt {
        /// What was named.
        build: String,
    },
    /// What the variables of the run hand in does not read.
    #[cfg(feature = "program")]
    #[error("{0}")]
    Run(String),
    /// The check that was named is not one `run` carries out.
    #[cfg(feature = "program")]
    #[error(
        "`run` carries out the checks asciidoc, css, dockerfile, dotenv, html, json, markdown, \
         node-red, platformio, python, rust, shell, toml, typst and yaml; {check:?} is not one of them, and its \
         building block runs it"
    )]
    NotRun {
        /// What was named.
        check: String,
    },
    /// The path that was named is not one.
    #[error("{value:?} is not a path inside the repository: {source}")]
    Path {
        /// What was named.
        value: String,
        /// What it failed on.
        source: crate::path::PathError,
    },
}

/// Runs one call and returns the exit code.
///
/// 0 when there is nothing to report; 1 when the repository has a problem; 2
/// when the call itself was wrong.
pub fn run<I, T>(args: I, out: &mut dyn Write) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    run_against(
        args,
        BUILTIN_REGISTER,
        BUILTIN_DEFAULTS,
        Output::current(),
        out,
    )
}

/// The same against a given register, given defaults and a given output.
///
/// There is no switch for any of it. The central data is compiled in so that no
/// repository holds a copy that can fall behind, and where the output goes is
/// what the process happens to have. This form stands beside it so that "the
/// built-in data does not read" and "there is no terminal here" are checked
/// messages rather than claimed ones — and so that no check can take over the
/// terminal it runs in.
pub fn run_against<I, T>(
    args: I,
    register: &str,
    defaults: &str,
    output: Output,
    out: &mut dyn Write,
) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    run_with(
        args,
        register,
        defaults,
        output,
        &|name| std::env::var(name).ok(),
        out,
    )
}

/// The same with the variables of the process read through `variables`.
///
/// The calls only a workflow run makes read the run from its variables
/// ([`workflow`](mod@workflow)): what a step hands in, the files it writes to and the search
/// path of the programs it starts. This form stands beside the others so that
/// a test can hand in the run it needs without changing the variables every
/// test of the process shares.
pub fn run_with<I, T>(
    args: I,
    register: &str,
    defaults: &str,
    output: Output,
    variables: &dyn Fn(&str) -> Option<String>,
    out: &mut dyn Write,
) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    // Everything the call prints goes through the console, the one place
    // that keeps text from outside the pipeline from starting a workflow
    // command.
    let mut console = Console::new(out, output == Output::Workflow);
    let parsed = Cli::command()
        .try_get_matches_from(args)
        .and_then(|matches| {
            // An error of clap's takes the path of every other below.
            Cli::from_arg_matches(&matches).map(|mut cli| {
                cli.repository_given =
                    matches.value_source("repository") == Some(ValueSource::CommandLine);
                cli
            })
        });
    let code = match parsed {
        Ok(cli) => dispatch(&cli, register, defaults, output, variables, &mut console),
        Err(error) => {
            // --help and --version are not a failure, only an output.
            say(&mut console, &error.render().to_string());
            if error.use_stderr() { MISUSE } else { OK }
        }
    };
    #[cfg(feature = "program")]
    let code = listed(code, variables, &mut console);
    console.end(code)
}

/// Lists every finding of the call, whatever it did, in the summary of the
/// run: the exit code of the call, which fails when that cannot be written.
///
/// Not generic, for the reason [`dispatch`] is not.
#[cfg(feature = "program")]
fn listed(code: u8, variables: workflow::Variables<'_>, console: &mut Console<'_>) -> u8 {
    if workflow::list_findings(variables, console) {
        code
    } else {
        code.max(FOUND)
    }
}

/// Everything after the arguments were read.
///
/// Not generic, unlike its caller: it is compiled once, so every test binary
/// runs the same copy of it, and a call that only one of them makes still
/// counts as run.
fn dispatch(
    cli: &Cli,
    register: &str,
    defaults: &str,
    output: Output,
    variables: &dyn Fn(&str) -> Option<String>,
    out: &mut Console<'_>,
) -> u8 {
    // Every call of `run` or `build` outside a workflow run opens with the
    // line that the gate decides, also one that ends in a refusal or an error.
    #[cfg(feature = "program")]
    if matches!(
        cli.command,
        Some(Command::Run { .. } | Command::Build { .. } | Command::Job { .. })
    ) && output != Output::Workflow
    {
        say(out, &format!("{}\n", run::OUTSIDE));
    }
    // Whether a call makes sense does not depend on what it would have been
    // called on, so the path is checked before the repository is read at all.
    let job = match call(cli, variables) {
        #[cfg(feature = "program")]
        Ok(Call::Schema) => {
            let schema = crate::schema::json_schema();
            say(out, &format!("{:#}\n", schema.as_value()));
            return OK;
        }
        Ok(Call::Register) => {
            return match central_from(register, defaults) {
                Ok(central) => {
                    say(out, &reference::register(&central));
                    OK
                }
                Err(failure) => {
                    say(out, &format!("{failure}\n"));
                    FOUND
                }
            };
        }
        Ok(Call::Init(visibility, answers)) => {
            return init_call(cli, register, defaults, visibility, answers, out);
        }
        #[cfg(feature = "program")]
        Ok(Call::New(address, visibility, answers)) => {
            let call = (address, visibility, answers);
            return new_call(cli, register, defaults, variables, call, out);
        }
        #[cfg(feature = "program")]
        Ok(Call::Alone(alone)) => return alone_call(cli, &alone, variables, out),
        #[cfg(feature = "program")]
        Ok(Call::Declare(pull_request)) => Deferred::Declare(pull_request),
        Ok(Call::Repository(job)) => Deferred::Job(job),
        Err(failure) => {
            say(out, &format!("{failure}\n"));
            return MISUSE;
        }
    };
    let context = Execution {
        cli,
        register,
        defaults,
        output,
        variables,
    };
    let done = match &job {
        #[cfg(feature = "program")]
        Deferred::Declare(pull_request) => declare(&context, pull_request.as_ref(), out),
        Deferred::Job(job) => execute(&context, job, out),
    };
    match done {
        Ok(code) => code,
        Err(failure) => {
            say(out, &format!("{failure}\n"));
            FOUND
        }
    }
}

/// `init`: the files written where they are missing, and the report of
/// what was done. On a terminal, standard input and output both one, it asks
/// for the answers the call does not give. Answers that contradict the
/// repository are a wrong call; a file that could not be written, a
/// repository that could not be read and central data that does not read
/// are a problem of the repository or of the tool, not of the call.
fn init_call(
    cli: &Cli,
    register: &str,
    defaults: &str,
    visibility: Option<Visibility>,
    answers: init::Answers,
    out: &mut Console<'_>,
) -> u8 {
    let central = match central_from(register, defaults) {
        Ok(central) => central,
        Err(failure) => {
            say(out, &format!("{failure}\n"));
            return FOUND;
        }
    };
    let repository = Repository::at(&cli.repository);
    let version = env!("CARGO_PKG_VERSION");
    let done = if io::stdin().is_terminal() && io::stdout().is_terminal() {
        let mut input = io::stdin().lock();
        let mut terminal = init::Terminal {
            input: &mut input,
            output: out,
        };
        init::run(
            &repository,
            &central,
            visibility,
            answers,
            Some(&mut terminal),
            version,
        )
    } else {
        init::run(&repository, &central, visibility, answers, None, version)
    };
    match done {
        Ok(outcome) => {
            say(out, &outcome.report);
            if outcome.failed { FOUND } else { OK }
        }
        Err(init::Failure::Refused(refusals)) => {
            for refusal in refusals {
                say(out, &format!("{refusal}\n"));
            }
            MISUSE
        }
        Err(init::Failure::Repository(failure)) => {
            say(out, &format!("{failure}\n"));
            FOUND
        }
    }
}

/// Writes text: in a workflow run inside a stopped stretch ([`Console`]).
fn say(out: &mut Console<'_>, text: &str) {
    out.text(text);
}

/// One call, with everything about it already checked.
enum Call {
    /// Print the schema of the declaration. It is the same for every
    /// repository, so none is read for it.
    #[cfg(feature = "program")]
    Schema,
    /// Print the register as a page. It is the same for every repository too.
    Register,
    /// Write the first draft of the switch to the pipeline. The repository has
    /// no declaration yet, so it runs no phase 0.
    Init(Option<Visibility>, init::Answers),
    /// Create a repository and open its adoption pull request.
    #[cfg(feature = "program")]
    New(new::Address, Visibility, init::Answers),
    /// A call of a workflow run that needs no phase 0.
    #[cfg(feature = "program")]
    Alone(Alone),
    /// Run the preparing job Declare: phase 0, the versions, and the plan
    /// handed on, for the pull request if there is one.
    #[cfg(feature = "program")]
    Declare(Option<PullRequest>),
    /// Something about the repository.
    Repository(Job),
}

/// A call that reads the repository.
enum Deferred {
    /// `declare`, which reads it twice.
    #[cfg(feature = "program")]
    Declare(Option<PullRequest>),
    /// Every other one.
    Job(Job),
}

/// A call of a workflow run that needs no phase 0: it reads only what it is
/// handed, or files of the repository it names itself.
#[cfg(feature = "program")]
enum Alone {
    /// Turn the results of the jobs the closing job waits for into one.
    Gather(GatherArgs),
    /// Run the repository's xtask.
    Xtask,
}

/// What `write-versions` is asked for.
struct Writing {
    /// The plan to take the versions from; [`None`] resolves them from the
    /// history.
    plan: Option<PathBuf>,
    /// Without a plan, the pull request of the run, whose squash merge the
    /// history is read as.
    pull_request: Option<PullRequest>,
    /// A folder of the workspace whose units start the writing; [`None`]
    /// starts from every unit.
    workspace: Option<RelativePath>,
}

/// A call about the repository.
enum Job {
    /// Run phase 0 and print the whole result, with the name and the default
    /// branch the call gives, holding the declared audience against the
    /// visibility if one is given.
    Check(IdentityArgs, Option<Visibility>),
    /// Print the annotated tree.
    Tree,
    /// Say what holds for this path.
    Explain(RelativePath),
    /// Print the Dependabot configuration.
    Dependabot,
    /// Print which unit runs which check, for the pull request if there is
    /// one.
    Plan(Option<PullRequest>),
    /// Print the files a check covers in a unit.
    Files {
        check: String,
        unit: RelativePath,
        zero: bool,
    },
    /// Print the packages taken out as a whole.
    ExcludedPackages,
    /// Write the versions.
    WriteVersions(Writing),
    /// Print the versions.
    Version {
        markdown: bool,
        pull_request: Option<PullRequest>,
    },
    /// Find or install the programs of the checks: those named, or those of
    /// every check the declaration starts.
    #[cfg(feature = "program")]
    Setup(setup::Options, Vec<String>),
    /// Run a check over the files it covers in a unit, with the versions of
    /// this plan if one is given, else those of the history, read for the
    /// pull request of the run if there is one.
    #[cfg(feature = "program")]
    Run {
        check: run::Check,
        unit: RelativePath,
        plan: Option<PathBuf>,
        pull_request: Option<PullRequest>,
    },
    /// Write the records of this commit's versions, with the archives the
    /// run's builds handed on.
    #[cfg(feature = "program")]
    Release,
    /// Run a build of a unit, with the versions of this plan if one is given,
    /// else those of the history, read for the pull request of the run if
    /// there is one.
    #[cfg(feature = "program")]
    Build {
        build: build::Build,
        unit: RelativePath,
        plan: Option<PathBuf>,
        pull_request: Option<PullRequest>,
    },
    /// Run an entry of the check matrix, when the plan holds it; with the
    /// whole history for one that writes the versions, read for the pull
    /// request of the run if there is one.
    #[cfg(feature = "program")]
    Entry {
        given: serde_json::Value,
        history: bool,
        pull_request: Option<PullRequest>,
    },
    /// Open the interface.
    #[cfg(feature = "ui")]
    Ui,
}

/// `new`: creates the repository, in the folder `-C` names or else in a
/// folder of its name, and runs phase 0 there as `check --visibility` does.
#[cfg(feature = "program")]
fn new_call(
    cli: &Cli,
    register: &str,
    defaults: &str,
    variables: &dyn Fn(&str) -> Option<String>,
    (address, visibility, answers): (new::Address, Visibility, init::Answers),
    out: &mut Console<'_>,
) -> u8 {
    let central = match central_from(register, defaults) {
        Ok(central) => central,
        Err(failure) => {
            say(out, &format!("{failure}\n"));
            return FOUND;
        }
    };
    let folder = if cli.repository_given {
        cli.repository.clone()
    } else {
        cli.repository.join(&address.name)
    };
    let call = new::Call {
        address,
        visibility,
        answers,
        folder,
        central: &central,
        version: env!("CARGO_PKG_VERSION"),
        variables,
        register,
        defaults,
    };
    let ended = if io::stdin().is_terminal() && io::stdout().is_terminal() {
        new::run(&call, Some(&mut io::stdin().lock()), out)
    } else {
        new::run(&call, None, out)
    };
    ended.code()
}

/// Phase 0 on the repository in `folder`, as `check --visibility` runs it
/// outside a workflow run: its report, and whether it passed.
#[must_use]
pub fn phase_zero(
    folder: &std::path::Path,
    visibility: Visibility,
    register: &str,
    defaults: &str,
    variables: &dyn Fn(&str) -> Option<String>,
) -> (String, bool) {
    let cli = Cli {
        repository: folder.to_path_buf(),
        repository_given: true,
        command: Some(Command::Check {
            identity: IdentityArgs::default(),
            visibility: Some(visibility),
        }),
    };
    let mut text = Vec::new();
    let mut console = Console::new(&mut text, false);
    let code = dispatch(
        &cli,
        register,
        defaults,
        Output::Elsewhere,
        variables,
        &mut console,
    );
    let code = console.end(code);
    (String::from_utf8_lossy(&text).into_owned(), code == OK)
}

/// What the call asks for, refusing a path that is not one.
fn call(cli: &Cli, variables: &dyn Fn(&str) -> Option<String>) -> Result<Call, Failure> {
    Ok(Call::Repository(match &cli.command {
        #[cfg(feature = "program")]
        Some(Command::Schema) => return Ok(Call::Schema),
        Some(Command::Register) => return Ok(Call::Register),
        Some(Command::Init {
            visibility,
            answers,
        }) => return Ok(Call::Init(*visibility, answers.answers())),
        #[cfg(feature = "program")]
        Some(Command::New {
            address,
            visibility,
            answers,
        }) => return Ok(Call::New(address.clone(), *visibility, answers.answers())),
        None => Job::Check(IdentityArgs::default(), None),
        Some(Command::Check {
            identity,
            visibility,
        }) => Job::Check(identity.clone(), *visibility),
        Some(Command::Tree) => Job::Tree,
        Some(Command::Dependabot) => Job::Dependabot,
        Some(Command::Plan { pull_request }) => Job::Plan(pull_request.read()),
        Some(Command::ExcludedPackages) => Job::ExcludedPackages,
        Some(Command::WriteVersions { plan, workspace }) => Job::WriteVersions(Writing {
            plan: plan.clone(),
            pull_request: event(variables, plan.is_none())?,
            workspace: workspace.as_deref().map(path_of).transpose()?,
        }),
        Some(Command::Version {
            markdown,
            pull_request,
        }) => Job::Version {
            markdown: *markdown,
            pull_request: pull_request.read(),
        },
        #[cfg(feature = "program")]
        Some(Command::Setup {
            pinned,
            with_runtimes,
            check,
            checks,
        }) => Job::Setup(
            setup::Options {
                mode: match (*check, *pinned) {
                    (true, _) => setup::Mode::Check,
                    (false, true) => setup::Mode::Pinned,
                    (false, false) => setup::Mode::Missing,
                },
                with_runtimes: *with_runtimes,
            },
            checks.clone(),
        ),
        #[cfg(feature = "program")]
        Some(Command::Run { plan, check, unit }) => {
            let check = run::Check::of(check).ok_or_else(|| Failure::NotRun {
                check: check.clone(),
            })?;
            Job::Run {
                check,
                unit: path_of(unit)?,
                plan: plan.clone(),
                pull_request: event(variables, plan.is_none() && check.writes_versions())?,
            }
        }
        #[cfg(feature = "program")]
        Some(Command::Release) => Job::Release,
        #[cfg(feature = "program")]
        Some(Command::Build { plan, build, unit }) => {
            let build = build::Build::of(build).ok_or_else(|| Failure::NotBuilt {
                build: build.clone(),
            })?;
            Job::Build {
                build,
                unit: path_of(unit)?,
                plan: plan.clone(),
                pull_request: event(variables, plan.is_none() && build.takes_version())?,
            }
        }
        #[cfg(feature = "program")]
        Some(Command::Declare) => {
            return Ok(Call::Declare(
                workflow::pull_request(variables).map_err(Failure::Run)?,
            ));
        }
        #[cfg(feature = "program")]
        Some(Command::Gather(args)) => return Ok(Call::Alone(Alone::Gather(args.clone()))),
        #[cfg(feature = "program")]
        Some(Command::Xtask) => return Ok(Call::Alone(Alone::Xtask)),
        #[cfg(feature = "program")]
        Some(Command::Job { entry }) => entry_job(entry, variables)?,
        #[cfg(feature = "ui")]
        Some(Command::Ui) => Job::Ui,
        Some(Command::Explain { path }) => Job::Explain(path_of(path)?),
        Some(Command::Files { check, unit, zero }) => Job::Files {
            check: check.clone(),
            unit: path_of(unit)?,
            zero: *zero,
        },
    }))
}

/// The entries of the checks of `plan`, with a line in the log for every
/// Cargo file of the key of a cache that is not read ([`entry::left_out`]).
#[cfg(feature = "program")]
fn said_entries(
    plan: &plan::Plan,
    register: &Register,
    tracked: &[RelativePath],
    root: &std::path::Path,
    out: &mut Console<'_>,
) -> Vec<entry::Entry> {
    let entries = entry::entries(plan, register, tracked, root);
    for line in entry::left_out(&entries, tracked, root) {
        say(out, &format!("{line}\n"));
    }
    entries
}

/// `job`: the entry it is handed, read, with the pull request of the run for
/// one that writes the versions.
#[cfg(feature = "program")]
fn entry_job(entry: &str, variables: &dyn Fn(&str) -> Option<String>) -> Result<Job, Failure> {
    let given: serde_json::Value = serde_json::from_str(entry)
        .ok()
        .filter(serde_json::Value::is_object)
        .ok_or_else(|| {
            Failure::Run(format!(
                "the entry {} is no object of JSON, as the matrix holds one",
                report::shown(entry)
            ))
        })?;
    let history = entry::writes_versions(&given);
    Ok(Job::Entry {
        given,
        history,
        pull_request: event(variables, history)?,
    })
}

/// The pull request of the run, as the preparing job reads it from the event
/// ([`workflow::pull_request`]), for a call that resolves the versions from
/// the history: `wanted` when no plan hands them in and the call writes or
/// takes them. Its squash merge is what the history is then read as, so that
/// the versions carry `-pr.<number>` as the plan gives them. Outside a pull
/// request, and on a developer's computer, the event names none.
#[cfg(feature = "program")]
fn event(
    variables: &dyn Fn(&str) -> Option<String>,
    wanted: bool,
) -> Result<Option<PullRequest>, Failure> {
    if !wanted {
        return Ok(None);
    }
    workflow::pull_request(variables).map_err(Failure::Run)
}

/// Without the program, no call runs in a workflow, so there is no event to
/// read a pull request from.
#[cfg(not(feature = "program"))]
#[allow(
    clippy::unnecessary_wraps,
    reason = "the same signature as the program's, which reads the event and can refuse it"
)]
fn event(_: &dyn Fn(&str) -> Option<String>, _: bool) -> Result<Option<PullRequest>, Failure> {
    Ok(None)
}

fn path_of(value: &str) -> Result<RelativePath, Failure> {
    RelativePath::new(value).map_err(|source| Failure::Path {
        value: value.to_owned(),
        source,
    })
}

/// The repository the call reads: for the versions or the plan of a pull
/// request, `HEAD` as the squash merge of that pull request would put it on
/// its base branch.
fn repository_of(cli: &Cli, job: &Job) -> Repository {
    let pull_request = match job {
        Job::Plan(pull_request) => pull_request.as_ref(),
        _ => resolved_for(job).or_else(|| versions_of(job)),
    };
    match pull_request {
        Some(pull_request) => {
            Repository::at(&cli.repository).as_pull_request(pull_request.message.clone())
        }
        None => Repository::at(&cli.repository),
    }
}

/// The pull request whose squash merge a call resolves the versions it writes
/// or takes for, when no plan hands them in.
fn resolved_for(job: &Job) -> Option<&PullRequest> {
    match job {
        Job::WriteVersions(Writing { pull_request, .. }) => pull_request.as_ref(),
        #[cfg(feature = "program")]
        Job::Run { pull_request, .. }
        | Job::Build { pull_request, .. }
        | Job::Entry { pull_request, .. } => pull_request.as_ref(),
        _ => None,
    }
}

/// The pull request a call reports the versions for, if it is one that does.
fn versions_of(job: &Job) -> Option<&PullRequest> {
    match job {
        Job::Version { pull_request, .. } => pull_request.as_ref(),
        _ => None,
    }
}

/// Whether the call reads the files of the repository alone, without its
/// history.
///
/// Which programs `setup` needs follows from the checks the plan starts,
/// never from a version, so a question about a release does not keep anyone
/// from setting up the programs, and Dependabot needs no version. A check that
/// writes versions, and a build that takes the unit's version of the run, read
/// the history only when no plan hands them in. An entry of a matrix reads it
/// only when it is a build or a check that writes versions: the reading entry
/// and the repository's own checks run on the commit at hand.
fn files_alone(job: &Job) -> bool {
    match job {
        Job::Files { .. }
        | Job::Dependabot
        | Job::ExcludedPackages
        | Job::WriteVersions(Writing { plan: Some(_), .. }) => true,
        #[cfg(feature = "program")]
        Job::Setup(..) => true,
        #[cfg(feature = "program")]
        Job::Run { check, plan, .. } => plan.is_some() || !check.writes_versions(),
        #[cfg(feature = "program")]
        Job::Build { build, plan, .. } => plan.is_some() || !build.takes_version(),
        #[cfg(feature = "program")]
        Job::Entry { history, .. } => !history,
        _ => false,
    }
}

/// Phase 0 on the repository as the call needs it: without the history for a
/// call that reads the files alone, and for `check` with a visibility, with
/// the declared audience held against it.
///
/// For the versions of a pull request, what a package it would publish to a
/// registry requires by path is held against the records
/// ([`requirements`](mod@requirements)), unless phase 0 found errors already:
/// a version read off a declaration with errors could be one the history does
/// not give.
fn analysis_for(
    repository: &Repository,
    central: &Central,
    job: &Job,
) -> Result<Analysis, Failure> {
    let mut analysis = if files_alone(job) {
        repository.analyse_files(central)
    } else {
        repository.analyse(central)
    }?;
    if let Job::Check(_, Some(visibility)) = job {
        return Ok(analysis.with_visibility(*visibility));
    }
    if let Some(pull_request) = versions_of(job)
        && !analysis.failed()
    {
        let found = requirements::findings(repository, &analysis, central, pull_request.number)?;
        analysis.loose.extend(found);
    }
    Ok(analysis)
}

/// What every call about the repository runs with.
struct Execution<'a> {
    cli: &'a Cli,
    register: &'a str,
    defaults: &'a str,
    #[cfg_attr(not(feature = "ui"), allow(dead_code))]
    output: Output,
    #[cfg_attr(not(feature = "program"), allow(dead_code))]
    variables: &'a dyn Fn(&str) -> Option<String>,
}

/// What a call says instead of its answer when phase 0 found errors, if it
/// gives none then.
///
/// A plan read off a declaration with errors would start the wrong things
/// with a straight face, so there is none; what is printed then is a
/// sentence, which no matrix takes for a plan. The same holds for the rest: a
/// Dependabot configuration could watch the wrong folders, a file list would
/// check the wrong files, a package could be left out without
/// a valid reason, a version could be written into the wrong package or be
/// one the history does not give, the programs could be those of the wrong
/// checks, and a build could be that of the wrong unit.
fn refusal(job: &Job) -> Option<&'static str> {
    Some(match job {
        Job::Plan(_) => "there is no plan: phase 0 found errors, and `check` says which\n",
        Job::Dependabot => {
            "there is no Dependabot configuration: phase 0 found errors, and `check` says which\n"
        }
        Job::Files { .. } => {
            "there is no file list: phase 0 found errors, and `check` says which\n"
        }
        Job::ExcludedPackages => {
            "there is no list of excluded packages: phase 0 found errors, and `check` says which\n"
        }
        Job::WriteVersions(_) => {
            "no version is written: phase 0 found errors, and `check` says which\n"
        }
        #[cfg(feature = "program")]
        Job::Setup(..) => {
            "there is nothing to set up: phase 0 found errors, and `check` says which\n"
        }
        #[cfg(feature = "program")]
        Job::Entry { given, .. } if entry::is_build(given) => {
            "nothing is built: phase 0 found errors, and `check` says which\n"
        }
        #[cfg(feature = "program")]
        Job::Run { .. } | Job::Entry { .. } => {
            "nothing is checked: phase 0 found errors, and `check` says which\n"
        }
        #[cfg(feature = "program")]
        Job::Release => "nothing is released: phase 0 found errors, and `check` says which\n",
        #[cfg(feature = "program")]
        Job::Build { .. } => "nothing is built: phase 0 found errors, and `check` says which\n",
        _ => return None,
    })
}

/// The repository a call reads, read: the repository, the central data and
/// phase 0 on it.
fn read(context: &Execution<'_>, job: &Job) -> Result<(Repository, Central, Analysis), Failure> {
    let repository = repository_of(context.cli, job);
    let central = central_from(context.register, context.defaults)?;
    let analysis = analysis_for(&repository, &central, job)?;
    Ok((repository, central, analysis))
}

fn execute(context: &Execution<'_>, job: &Job, out: &mut Console<'_>) -> Result<u8, Failure> {
    let (repository, central, mut analysis) = read(context, job)?;
    if analysis.failed()
        && let Some(refusal) = refusal(job)
    {
        say(out, refusal);
        return Ok(FOUND);
    }

    match job {
        Job::Check(given, _) => check(&repository, &mut analysis, &central, given, out)?,
        Job::Tree => say(out, &format!("{}\n", report::tree(&analysis))),
        Job::Explain(wanted) => {
            let Some(text) = report::explain(&analysis, wanted) else {
                say(
                    out,
                    &format!("{wanted} is not in the tree: git does not list it\n"),
                );
                return Ok(FOUND);
            };
            say(out, &format!("{text}\n"));
        }
        Job::Plan(pull_request) => say(out, &plan_of(&analysis, &central, pull_request.as_ref())),
        Job::Dependabot => say(
            out,
            &dependabot::render(&dependabot::entries(&analysis, &central)),
        ),
        Job::Files { check, unit, zero } => match files::files(&analysis, &central, check, unit) {
            Ok(list) => say(out, &files::render(&list, *zero)),
            Err(refusal) => {
                say(out, &format!("{refusal}\n"));
                return Ok(FOUND);
            }
        },
        Job::ExcludedPackages => say(
            out,
            &format!(
                "{}\n",
                packages::to_json(&repository.excluded_packages(&analysis))
            ),
        ),
        Job::WriteVersions(writing) => say(
            out,
            &write_versions(&repository, &analysis, &central, writing)?,
        ),
        // A version read off a declaration with errors could be one the
        // history does not give, so what is printed then is every finding.
        Job::Version {
            markdown,
            pull_request,
        } => say(
            out,
            &versions::report(&analysis, *markdown, pull_request.as_ref()),
        ),
        #[cfg(feature = "program")]
        Job::Setup(options, named) => {
            return Ok(set_up(&analysis, &central, *options, named, out));
        }
        #[cfg(feature = "program")]
        Job::Run {
            check, unit, plan, ..
        } => {
            let orders = orders(plan.as_ref(), &analysis, &central, resolved_for(job))?;
            let checked = Checked {
                repository: &repository,
                analysis: &analysis,
                central: &central,
                orders: &orders,
            };
            // The computer the variables describe, as for `build` and `job`.
            let environment = setup::Environment::of(context.variables);
            return Ok(run_check(
                context.cli,
                &checked,
                (*check, unit),
                &environment,
                out,
            ));
        }
        #[cfg(feature = "program")]
        Job::Release => {
            return release_stage(&repository, &analysis, &central, out);
        }
        #[cfg(feature = "program")]
        Job::Build {
            build, unit, plan, ..
        } => {
            let orders = orders(plan.as_ref(), &analysis, &central, resolved_for(job))?;
            let at = (&repository, &analysis, &central);
            return Ok(build_unit(context, at, (*build, unit), &orders, out));
        }
        #[cfg(feature = "program")]
        Job::Entry { given, .. } => {
            let orders = resolved(&analysis, &central, resolved_for(job));
            let checked = (&repository, &analysis, &central, orders.as_slice());
            return Ok(run_entry(context, checked, given, out));
        }
        #[cfg(feature = "ui")]
        Job::Ui => {
            terminal::open(&analysis, context.output)
                .map_err(|source| Failure::Terminal { source })?;
        }
    }

    Ok(if analysis.failed() { FOUND } else { OK })
}

/// `setup`: the programs of the checks and builds named, or of every check
/// the declaration starts, found or installed on this computer.
#[cfg(feature = "program")]
fn set_up(
    analysis: &Analysis,
    central: &Central,
    options: setup::Options,
    named: &[String],
    out: &mut Console<'_>,
) -> u8 {
    let (builds, rest) = setup::builds_named(central.register(), named);
    let checks = if named.is_empty() {
        setup::started(&plan::plan(analysis, central))
    } else {
        match setup::named(central.register(), &rest) {
            Ok(checks) => checks,
            Err(unknown) => {
                say(
                    out,
                    &format!("the register has no check {:?}\n", report::shown(&unknown)),
                );
                return MISUSE;
            }
        }
    };
    let mut environment = setup::Environment::current();
    setup::run_for(
        central.register(),
        &checks,
        &builds,
        options,
        &mut environment,
        out,
    )
}

/// The repository a check runs on, read: phase 0 on it, and the versions its
/// packages are given.
#[cfg(feature = "program")]
struct Checked<'a> {
    repository: &'a Repository,
    analysis: &'a Analysis,
    central: &'a Central,
    orders: &'a [writer::Order],
}

/// `run`: the check over the files it covers in the unit, at the repository
/// root without links, with the programs on this computer. In a workflow run
/// every finding is an annotation.
#[cfg(feature = "program")]
fn run_check(
    cli: &Cli,
    checked: &Checked<'_>,
    (check, unit): (run::Check, &RelativePath),
    environment: &setup::Environment,
    out: &mut Console<'_>,
) -> u8 {
    let Checked {
        repository,
        analysis,
        central,
        orders,
    } = *checked;
    let list = match files::files(analysis, central, check.name(), unit) {
        Ok(list) => list,
        Err(refusal) => {
            say(out, &format!("{refusal}\n"));
            return FOUND;
        }
    };
    // The repository was read, so it is there.
    let root = fs::canonicalize(&cli.repository).unwrap_or(cli.repository.clone());
    let tracked: Vec<RelativePath> = analysis
        .tree
        .files()
        .into_iter()
        .map(|(node, _)| node.path.clone())
        .collect();
    let kept: Vec<RelativePath> = analysis
        .tree
        .files()
        .into_iter()
        .filter(|(_, coverage)| !matches!(coverage, Coverage::Excluded { .. }))
        .map(|(node, _)| node.path.clone())
        .collect();
    let excluded = repository.excluded_packages(analysis);
    let context = run::Context {
        register: central.register(),
        rust_dependencies: central.rust_dependencies(),
        audience: analysis.audience,
        env: environment,
        root: &root,
        temp: &std::env::temp_dir(),
        packages: run::Packages {
            repository,
            tracked: &tracked,
            kept: &kept,
            excluded: &excluded,
            orders,
        },
        assigned: &analysis.assigned,
        units: &analysis.units,
    };
    run::run(&context, check, unit, &list, out)
}

/// `job`: the entry it is handed, when the plan of the commit at hand holds
/// it, with the programs it needs set up first in their pinned versions, and
/// in a run on GitHub Actions, for an entry with a cache, the cache pruned
/// after it ran. A build is held against the builds of the run, which a push
/// to a pre-branch has none of, and writes the unit's version before it
/// builds. The computer is the one the variables of the run describe.
#[cfg(feature = "program")]
fn run_entry(
    context: &Execution<'_>,
    (repository, analysis, central, orders): (&Repository, &Analysis, &Central, &[writer::Order]),
    given: &serde_json::Value,
    out: &mut Console<'_>,
) -> u8 {
    let checked = &Checked {
        repository,
        analysis,
        central,
        orders,
    };
    let plan = plan::plan(analysis, central);
    let tracked: Vec<RelativePath> = analysis
        .tree
        .files()
        .into_iter()
        .map(|(node, _)| node.path.clone())
        .collect();
    let entries = if entry::is_build(given) {
        entry::builds(
            &plan,
            central.register(),
            workflow::off_main(context.variables).is_some(),
        )
    } else {
        said_entries(&plan, central.register(), &tracked, repository.root(), out)
    };
    let Some(held) = entries.iter().find(|held| held.to_json() == *given) else {
        say(
            out,
            &format!(
                "the plan holds no such entry: {}\nIt holds these:\n{:#}\n",
                report::shown(&given.to_string()),
                entry::matrix(&entries)
            ),
        );
        return FOUND;
    };
    let environment = setup::Environment::of(context.variables);
    let pinned = setup::Options {
        mode: setup::Mode::Pinned,
        with_runtimes: true,
    };
    let mut set_up = |checks: &[names::CheckName], out: &mut Console<'_>| {
        let mut environment = setup::Environment::of(context.variables);
        setup::run_for(
            central.register(),
            checks,
            &[],
            pinned,
            &mut environment,
            out,
        ) == OK
    };
    let passed = match &held.work {
        entry::Work::Reading => entry::reading(
            &entry::Reading {
                plan: &plan,
                units: &analysis.units,
                register: central.register(),
                variables: context.variables,
            },
            &mut set_up,
            &mut |check, unit, out| {
                run_check(context.cli, checked, (check, unit), &environment, out) == OK
            },
            out,
        ),
        entry::Work::Check { check, name, unit } => {
            set_up(std::slice::from_ref(name), out)
                && run_check(context.cli, checked, (*check, unit), &environment, out) == OK
        }
        entry::Work::Xtask => xtask::run(&context.cli.repository, &environment.search_path, out),
        entry::Work::Build { build, unit, .. } => {
            let at = (repository, analysis, central);
            build_entry(context, at, (*build, unit), (&plan, orders), out)
        }
    };
    // After the entry and before the cache step saves the cache: what the
    // workspace's own packages built changes with every commit. The step is
    // there only in a run on GitHub Actions; elsewhere nothing saves a cache,
    // and what Cargo built is left alone.
    if let Some(cache) = &held.cache
        && workflow::on_github(context.variables)
    {
        entry::prune(cache, repository.root(), out);
    }
    if passed { OK } else { FOUND }
}

/// The entry of one build, each step only after the one before passed: the
/// programs the register names for the build set up in their pinned versions,
/// the versions written with each version writer the unit selects, cargo and
/// asciidoc, for every unit of the plan that selects it, as `write-versions`
/// writes them, and the build. Whether it passed. A version writer nobody has
/// written yet fails the reading entry, and no build starts after it.
#[cfg(feature = "program")]
fn build_entry(
    context: &Execution<'_>,
    (repository, analysis, central): (&Repository, &Analysis, &Central),
    (which, unit): (build::Build, &RelativePath),
    (plan, orders): (&plan::Plan, &[writer::Order]),
    out: &mut Console<'_>,
) -> bool {
    let register = central.register();
    let named: Vec<names::BuildName> = register
        .build
        .keys()
        .filter(|name| name.as_str() == which.name())
        .cloned()
        .collect();
    let mut environment = setup::Environment::of(context.variables);
    let pinned = setup::Options {
        mode: setup::Mode::Pinned,
        with_runtimes: true,
    };
    if setup::run_for(register, &[], &named, pinned, &mut environment, out) != OK {
        return false;
    }
    let selects = |name: &str| {
        plan.versions.iter().any(|versioned| {
            versioned.unit.path == *unit
                && versioned
                    .writers
                    .iter()
                    .any(|writer| writer.as_str() == name)
        })
    };
    if selects(writer::CARGO) {
        out.command("::group::Write the versions");
        let written = writer::write(repository, &manifests(analysis), orders, None);
        let passed = match written {
            Ok(text) => {
                say(out, &format!("{text}\n"));
                true
            }
            Err(error) => {
                out.error(&format!("The versions could not be written: {error}"));
                false
            }
        };
        out.command("::endgroup::");
        if !passed {
            return false;
        }
    }
    if selects(writer::asciidoc::ASCIIDOC) && !write_asciidoc(repository, analysis, orders, out) {
        return false;
    }
    build_unit(
        context,
        (repository, analysis, central),
        (which, unit),
        orders,
        out,
    ) == OK
}

/// The versions written into the `AsciiDoc` documents, in a group of the log,
/// each finding at its document where it has one. Whether it passed.
#[cfg(feature = "program")]
fn write_asciidoc(
    repository: &Repository,
    analysis: &Analysis,
    orders: &[writer::Order],
    out: &mut Console<'_>,
) -> bool {
    out.command("::group::Write the versions into the AsciiDoc documents");
    let passed = match writer::asciidoc::write(repository, analysis, orders) {
        Ok(text) => {
            say(out, &format!("{text}\n"));
            true
        }
        Err(writer::asciidoc::WriteError(found)) => {
            for finding in found {
                match &finding.document {
                    Some(document) => out.error_on(document, &finding.message),
                    None => out.error(&finding.message),
                }
            }
            false
        }
    };
    out.command("::endgroup::");
    passed
}

/// `release`: the release stage on the commit at hand, with the settings the
/// variables of the workflow run give. Without the variables the call is
/// wrong.
#[cfg(feature = "program")]
fn release_stage(
    repository: &Repository,
    analysis: &Analysis,
    central: &Central,
    out: &mut Console<'_>,
) -> Result<u8, Failure> {
    let settings = match release::Settings::read(
        &|name| std::env::var(name).ok(),
        std::env::var_os("PATH").unwrap_or_default(),
    ) {
        Ok(settings) => settings,
        Err(message) => {
            say(out, &format!("{message}\n"));
            return Ok(MISUSE);
        }
    };
    let records = repository.records()?;
    let declared = release::assets::declared(analysis, central);
    let crates = release::crates_io::with_packages(
        release::assets::declared_for(analysis, central, release::crates_io::TARGET),
        &|path| repository.read(path).ok(),
    );
    let sites = release::assets::declared_for(analysis, central, release::pages::TARGET);
    let images = release::ghcr::with_limit(release::assets::declared_for(
        analysis,
        central,
        release::ghcr::TARGET,
    ));
    Ok(release::run(
        &analysis.versions,
        &release::Declarations {
            assets: &declared,
            crates: &crates,
            sites: &sites,
            images: &images,
        },
        &records,
        &settings,
        out,
    ))
}

/// The search path of the programs a call starts: the `PATH` among the
/// variables of the run.
#[cfg(feature = "program")]
fn search_path(variables: &dyn Fn(&str) -> Option<String>) -> OsString {
    variables("PATH").unwrap_or_default().into()
}

/// A call of a workflow run that needs no phase 0.
#[cfg(feature = "program")]
fn alone_call(
    cli: &Cli,
    alone: &Alone,
    variables: &dyn Fn(&str) -> Option<String>,
    log: &mut Console<'_>,
) -> u8 {
    let passed = match alone {
        Alone::Gather(args) => gather::gather(
            &gather::Run {
                declare: args.declare,
                checks: args.checks,
                builds: args.builds,
                planned: &args.planned,
                off_main: workflow::off_main(variables).is_some(),
            },
            log,
        ),
        Alone::Xtask => xtask::run(&cli.repository, &search_path(variables), log),
    };
    if passed { OK } else { FOUND }
}

/// `declare`: phase 0 with what the run knows of the repository, then, when
/// it passed, the versions reported, held against the records on a pull
/// request, and the plan and the matrices handed on.
#[cfg(feature = "program")]
fn declare(
    context: &Execution<'_>,
    pull_request: Option<&PullRequest>,
    out: &mut Console<'_>,
) -> Result<u8, Failure> {
    let run = match declare::Run::read(context.variables) {
        Ok(run) => run,
        Err(message) => {
            say(out, &format!("{}\n", report::shown(&message)));
            return Ok(FOUND);
        }
    };
    let given = IdentityArgs {
        name: run.name.clone(),
        default_branch: run.default_branch.clone(),
    };
    let checked = Job::Check(given.clone(), Some(run.visibility));
    let planned = Job::Plan(pull_request.cloned());
    // Phase 0 as `check` runs it, its report said as soon as it is there, and
    // when it passed the repository read for the plan. One chain, so that a
    // repository that cannot be read stops the call wherever it is found; a
    // read for the plan that fails still leaves the report in the log.
    let read_for_plan = read(context, &checked)
        .and_then(|(repository, central, mut analysis)| {
            check(&repository, &mut analysis, &central, &given, out).map(|()| analysis.failed())
        })
        .and_then(|failed| {
            if failed {
                Ok(None)
            } else {
                read(context, &planned).map(Some)
            }
        })?;
    let Some((repository, central, mut analysis)) = read_for_plan else {
        return Ok(FOUND);
    };
    // What a release of the pull request's merge would need has a release
    // already, unless the read for it found errors: a version read off a
    // declaration with errors could be one the history does not give.
    if let Some(pull_request) = pull_request
        && !analysis.failed()
    {
        let found = requirements::findings(&repository, &analysis, &central, pull_request.number)?;
        analysis.loose.extend(found);
    }
    // A finding of either kind fails the job, which starts nothing after it:
    // the versions say which.
    if !report_versions(context, &analysis, &run, pull_request, out) || analysis.failed() {
        return Ok(FOUND);
    }
    let mut plan = plan::plan(&analysis, &central);
    plan.pull_request = pull_request.map(|pull_request| pull_request.number);
    let excluded = repository.excluded_packages(&analysis);
    let tracked: Vec<RelativePath> = analysis
        .tree
        .files()
        .into_iter()
        .map(|(node, _)| node.path.clone())
        .collect();
    let entries = entry::matrix(&said_entries(
        &plan,
        central.register(),
        &tracked,
        repository.root(),
        out,
    ));
    let builds = entry::matrix(&entry::builds(
        &plan,
        central.register(),
        run.off_main.is_some(),
    ));
    let crates_io = run.off_main.is_none() && declare::publishes_to_crates_io(&plan);
    Ok(
        if declare::hand_on(
            &declare::Handed {
                plan: &plan,
                entries: &entries,
                builds: &builds,
                excluded: &excluded,
                crates_io,
            },
            &run,
            context.variables,
            out,
        ) {
            OK
        } else {
            FOUND
        },
    )
}

/// `build`: the build of the unit, when the plan starts it there.
#[cfg(feature = "program")]
fn build_unit(
    context: &Execution<'_>,
    (repository, analysis, central): (&Repository, &Analysis, &Central),
    (which, unit): (build::Build, &RelativePath),
    orders: &[writer::Order],
    out: &mut Console<'_>,
) -> u8 {
    let plan = plan::plan(analysis, central);
    let started = plan.units.iter().find(|planned| {
        planned.path == *unit
            && planned
                .build
                .as_ref()
                .is_some_and(|name| name.as_str() == which.name())
    });
    let Some(started) = started else {
        say(
            out,
            &format!(
                "'{}' does not build {}: the plan starts no such build there\n",
                report::shown(&unit.to_string()),
                which.name()
            ),
        );
        return FOUND;
    };
    // The repository was read, so it is there.
    let root = fs::canonicalize(&context.cli.repository).unwrap_or(context.cli.repository.clone());
    let search_path = search_path(context.variables);
    let mut environment = setup::Environment::current();
    environment.search_path.clone_from(&search_path);
    let component = match &started.name {
        UnitName::Repository => None,
        UnitName::Component(name) => Some(name.to_string()),
    };
    let order = orders.iter().find(|order| order.path == *unit);
    let version = order.and_then(|order| order.version.clone());
    let writers = order.map_or(&[][..], |order| order.writers.as_slice());
    let temp = workflow::given(context.variables, "RUNNER_TEMP")
        .map_or_else(std::env::temp_dir, PathBuf::from);
    // What a check covers below the unit, as `files` lists it.
    let covered = |check: &str| -> Vec<RelativePath> {
        files::covered(analysis, check, unit)
            .into_iter()
            .cloned()
            .collect()
    };
    // Every file Git tracks below the unit.
    let unit_files: Vec<RelativePath> = files::below(analysis, unit).into_iter().cloned().collect();
    // What an `[[exclude]]` takes out of a check below the unit as a whole.
    let excluded = |check: &str| -> Vec<RelativePath> {
        files::excluded(analysis, central, check, unit)
            .into_iter()
            .cloned()
            .collect()
    };
    let tracked: Vec<RelativePath> = analysis
        .tree
        .files()
        .into_iter()
        .map(|(node, _)| node.path.clone())
        .collect();
    let settings = build::Context {
        repository,
        covered: &covered,
        excluded: &excluded,
        files: &unit_files,
        tracked: &tracked,
        root: &root,
        search_path: &search_path,
        temp: &temp,
        variables: context.variables,
        register: central.register(),
        env: &environment,
        machine: &build::Machine::current(),
        component: component.as_deref(),
        version: version.as_deref(),
        writers,
        published: plan
            .versions
            .iter()
            .any(|versioned| versioned.unit.path == *unit && !versioned.targets.is_empty()),
    };
    build::run(&settings, which, unit, out)
}

/// The versions of the run: the table of `version` into the log and as
/// Markdown into the summary of the run, for the pull request if there is
/// one; with errors, which instead. Whether the summary was written.
///
/// A run outside a pull request off `main`, as after a push to a pre-branch,
/// resolves no version ([`workflow::off_main`]). It says so instead, as a
/// notice and as a line in the summary.
#[cfg(feature = "program")]
fn report_versions(
    context: &Execution<'_>,
    analysis: &Analysis,
    run: &declare::Run,
    pull_request: Option<&PullRequest>,
    out: &mut Console<'_>,
) -> bool {
    let summary = if let Some(branch) = &run.off_main {
        let line = format!(
            "This run is on `{branch}`, outside a pull request and not on main. Only main gives \
             versions outside a pull request, and versions and pre-releases of pre-branches are \
             not built yet, so no version is resolved, nothing is built and nothing is \
             published."
        );
        out.command(&workflow::notice("Not on main", &line));
        format!("{line}\n")
    } else {
        say(out, &versions::report(analysis, false, pull_request));
        versions::report(analysis, true, pull_request)
    };
    match workflow::summary(context.variables, &summary) {
        Ok(()) => true,
        Err(message) => {
            out.error(&message);
            false
        }
    }
}

/// The whole report of phase 0, ended by a line break, with what departs from
/// the organization's conventions and every marker of an open task that
/// names no issue among the findings ([`marker`]). The Dependabot
/// configuration is compared only when phase 0 found no error: what a
/// declaration with errors gives could watch the wrong folders. In a workflow
/// run every finding is an annotation, a command of the tool's own; everything
/// else of the report is text.
fn check(
    repository: &Repository,
    analysis: &mut Analysis,
    central: &Central,
    given: &IdentityArgs,
    out: &mut Console<'_>,
) -> Result<(), Failure> {
    let identity = repository.identity(given.name.as_deref(), given.default_branch.as_deref())?;
    let mut found = conformance::findings(
        &identity,
        analysis
            .tree
            .files()
            .into_iter()
            .map(|(node, _)| &node.path),
    );
    // Where Git cannot tell the address of origin, the repository is not
    // taken for the guidelines' own, and the worst that follows is a warning.
    let own = repository.origin().unwrap_or_default();
    found.extend(conformance::references(
        central.guidelines(),
        own.as_deref(),
        analysis
            .tree
            .files()
            .into_iter()
            .map(|(node, _)| &node.path),
        &repository.reader(),
    ));
    if !analysis.failed() {
        found.extend(dependabot::findings(
            analysis,
            central,
            &repository.reader(),
        ));
    }
    // After the comparison, so that a marker left in the Dependabot
    // configuration does not hide how the rest of it departs.
    let files = analysis.tree.files();
    let searched = marker::search(
        files.iter().map(|(node, coverage)| (&node.path, *coverage)),
        &repository.byte_reader(),
    );
    found.extend(searched.findings);
    let exceptions = exceptions(repository, analysis, central, searched.excepted);
    let loose = analysis.tree.attach(found);
    analysis.loose.extend(loose);
    say(
        out,
        &format!(
            "{}\n\n{}\n\n{}\n\n{}\n\n",
            report::configuration(analysis, central),
            rules::report(
                analysis,
                &repository.reader(),
                rules::Defaults::BUILT_IN,
                central.register()
            ),
            report::tree(analysis),
            exception::report(&exceptions)
        ),
    );
    // In a run every finding is an annotation, so that it shows on the run
    // and on the pull request; elsewhere it is a line.
    let commands = report::commands(analysis);
    if out.workflow() && !commands.is_empty() {
        say(out, "Findings\n\n");
        for command in &commands {
            out.command(command);
        }
        say(out, "\n");
    } else {
        say(out, &format!("{}\n\n", report::findings(analysis)));
    }
    let mut notes = String::new();
    for note in conformance::notes(&identity) {
        notes.push_str(&report::shown(&note));
        notes.push_str("\n\n");
    }
    say(out, &format!("{notes}{}\n", report::summary(analysis)));
    Ok(())
}

/// Every exception that takes effect in the repository, in one list
/// ([`exception`]): the `[[exclude]]` entries of its declaration that take
/// out a file, the allowances that let a place stay, those of markers of open
/// tasks (`allowed`), those of the example of an environment file and those of
/// the stretches clang-format leaves as written, and the
/// entries of its file of exceptions to the policy for the dependencies of
/// Rust. Phase 0 has read the declaration before; should it no longer read,
/// that read has said why, and the list holds no exclusion.
fn exceptions(
    repository: &Repository,
    analysis: &Analysis,
    central: &Central,
    allowed: Vec<exception::Exception>,
) -> Vec<exception::Exception> {
    let files = analysis.tree.files();
    let tracked: Vec<&RelativePath> = files.iter().map(|(node, _)| &node.path).collect();
    let exclude = repository
        .declaration()
        .map(|declaration| declaration.exclude)
        .unwrap_or_default();
    let mut exceptions = exception::excluded(&exclude, &tracked);
    exceptions.extend(allowed);
    #[cfg(feature = "program")]
    exceptions.extend(run::dotenv::excepted(
        files.iter().map(|(node, coverage)| (&node.path, *coverage)),
        &repository.byte_reader(),
    ));
    #[cfg(feature = "program")]
    exceptions.extend(run::cpp::format::excepted(
        files.iter().map(|(node, coverage)| (&node.path, *coverage)),
        &repository.byte_reader(),
    ));
    exceptions.extend(rust_dependencies::excepted(
        analysis,
        central.register(),
        &repository.reader(),
    ));
    exceptions
}

/// The plan as one line of JSON, for the pull request if there is one.
fn plan_of(analysis: &Analysis, central: &Central, pull_request: Option<&PullRequest>) -> String {
    let mut plan = plan::plan(analysis, central);
    plan.pull_request = pull_request.map(|pull_request| pull_request.number);
    format!("{}\n", plan.to_json())
}

/// Writes the versions as `writing` asks and returns what was done, ended by a
/// line break: with the writer `cargo`, unless only the writer `asciidoc` is
/// selected, and then with the writer `asciidoc` where a unit selects it.
fn write_versions(
    repository: &Repository,
    analysis: &Analysis,
    central: &Central,
    writing: &Writing,
) -> Result<String, Failure> {
    let orders = orders(
        writing.plan.as_ref(),
        analysis,
        central,
        writing.pull_request.as_ref(),
    )?;
    let selected = |name: &str| {
        orders
            .iter()
            .any(|order| order.writers.iter().any(|writer| writer.as_str() == name))
    };
    let mut said = String::new();
    if selected(writer::CARGO) || !selected(writer::asciidoc::ASCIIDOC) {
        said.push_str(&writer::write(
            repository,
            &manifests(analysis),
            &orders,
            writing.workspace.as_ref(),
        )?);
        said.push('\n');
    }
    if selected(writer::asciidoc::ASCIIDOC) {
        said.push_str(&writer::asciidoc::write(repository, analysis, &orders)?);
        said.push('\n');
    }
    Ok(said)
}

/// Every `Cargo.toml` of the tree: the manifests a version writer may write.
fn manifests(analysis: &Analysis) -> Vec<RelativePath> {
    analysis
        .tree
        .files()
        .into_iter()
        .map(|(node, _)| node.path.clone())
        .filter(|path| path.file_name() == Some("Cargo.toml"))
        .collect()
}

/// The versions of the units: from the plan in `file`, or, without one,
/// resolved from the history as `plan` resolves them, for the pull request
/// if there is one: the analysis then read the history as its squash merge,
/// and every version of the commit carries `-pr.<number>`, as the plan the
/// preparing job prints for it gives them.
fn orders(
    file: Option<&PathBuf>,
    analysis: &Analysis,
    central: &Central,
    pull_request: Option<&PullRequest>,
) -> Result<Vec<writer::Order>, Failure> {
    let Some(file) = file else {
        return Ok(resolved(analysis, central, pull_request));
    };
    fs::read_to_string(file)
        .map_err(|error| error.to_string())
        .and_then(|text| {
            // A step that was handed no plan hands on an empty one.
            if text.trim().is_empty() {
                return Err("it is empty, so no plan was handed in".to_owned());
            }
            writer::Order::read(&text).map_err(|error| error.to_string())
        })
        .map_err(|message| Failure::Plan {
            path: file.display().to_string(),
            message,
        })
}

/// The versions of the units resolved from the history, as `plan` resolves
/// them, for the pull request if there is one.
fn resolved(
    analysis: &Analysis,
    central: &Central,
    pull_request: Option<&PullRequest>,
) -> Vec<writer::Order> {
    let mut plan = plan::plan(analysis, central);
    plan.pull_request = pull_request.map(|pull_request| pull_request.number);
    writer::Order::of(&plan)
}

/// Why a declaration could not be read.
///
/// A pattern or path from the declaration is written the way
/// [`report::shown`] writes it: a TOML string can hold a line break or
/// another control character, and the message goes into a step's log.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ReadError {
    /// The TOML did not read, or did not match the shape.
    #[error("the declaration is not readable: {}", quoted(.0))]
    Unreadable(#[from] toml::de::Error),
    /// The same pattern stands twice under `[[exclude]]`.
    #[error(
        "{} stands twice under [[exclude]]. A list can say the same thing twice, a statement \
         cannot: of two reasons for the same file, one is untrue",
        report::shown(.pattern)
    )]
    DuplicateExclusion {
        /// The duplicated pattern.
        pattern: String,
    },
    /// A repository excluded a pattern rather than a path.
    #[error(
        "{} takes a whole type or name out of the check. Here a pattern may only add work, \
         never excuse any — write the path, or pull it back in with `include`",
        report::shown(.pattern)
    )]
    WildcardExclusion {
        /// The rejected pattern.
        pattern: String,
    },
    /// A repository made an exclusion depend on the file being empty.
    #[error(
        "{} sets only-if-empty, which only the central list of what nobody checks may set. Here \
         an exclusion takes its path out as it stands — leave the field out",
        report::shown(.path)
    )]
    ConditionalExclusion {
        /// The path of the rejected entry.
        path: String,
    },
    /// A `[[schema]]` entry names a pattern rather than a path.
    #[error(
        "{} under [[schema]] is a pattern. An entry assigns its schema to a file or a folder, \
         named by its path — write the path",
        report::shown(.pattern)
    )]
    WildcardAssignment {
        /// The rejected pattern.
        pattern: String,
    },
    /// The same pair of path and schema stands twice under `[[schema]]`.
    #[error(
        "the [[schema]] entry with the path {} and the schema {} stands twice. One entry \
         holds the files against the schema; remove the other",
        report::shown(.path),
        report::shown(.schema)
    )]
    DuplicateAssignment {
        /// The path of the duplicated entry.
        path: String,
        /// Its schema.
        schema: String,
    },
    /// The declaration is written for an edition this tool does not know.
    #[error(
        "it is written for edition {edition}, and this tool knows only editions 1 to {EDITION}: \
         a newer pipeline is needed to read it"
    )]
    UnknownEdition {
        /// The edition it names.
        edition: i64,
    },
    /// `edition` is a whole number below 1.
    #[error("edition {edition} does not exist: an edition is a whole number from 1")]
    InvalidEdition {
        /// The number it names.
        edition: i64,
    },
}

/// The first words of what the TOML reader writes when it knows where it
/// stopped: four lines of its own before the message.
const READER_LAYOUT: &str = "TOML parse error at line ";

/// What the TOML reader says of a declaration that does not read, with each
/// control character in it written as [`report::shown`] writes it.
///
/// Where the reader knows where it stopped, it writes four lines of its own
/// first: the position, a gutter, the line it stopped at and a caret under it.
/// Those stay lines of their own. The quoted line can hold a raw carriage
/// return, such as one in a path. Everything after them is the message, and it
/// is written as one line: it can quote a string of the declaration as the
/// reader decoded it, such as an unknown field or value, and a `\n` in that
/// string is a real line break by then. Either would otherwise reach the log
/// as it stands, before phase 0 could refuse a path by name ([`control`]).
fn quoted(error: &toml::de::Error) -> String {
    let text = error.to_string();
    let text = text.strip_suffix('\n').unwrap_or(&text);
    let layout = if text.starts_with(READER_LAYOUT) {
        4
    } else {
        0
    };
    let mut lines: Vec<String> = text.splitn(layout + 1, '\n').map(report::shown).collect();
    lines.push(String::new());
    lines.join("\n")
}

/// The newest edition this tool reads; it reads every edition from 1 up to
/// it. A declaration that leaves `edition` out is read in edition 1.
pub const EDITION: u64 = 2;

/// The top level of a declaration as far as its edition goes, read before
/// anything else of the file: a newer edition may hold what this reader does
/// not know.
#[derive(serde::Deserialize)]
struct EditionOnly {
    #[serde(default)]
    edition: Option<toml::Value>,
}

impl Declaration {
    /// The edition this declaration is read in: the one it names, `1` when it
    /// names none.
    #[must_use]
    pub fn edition(&self) -> u64 {
        self.edition.map_or(1, |edition| edition.0)
    }

    /// The edition a declaration is written for, read before anything else
    /// of it: `1` when it names none.
    ///
    /// A whole number above the editions this tool knows is
    /// [`ReadError::UnknownEdition`], whatever else the file holds, so that a
    /// file written for a newer pipeline says so instead of failing on a
    /// field this reader does not know. A value that is no whole number is
    /// left to [`Declaration::parse`], which refuses it as a value of the
    /// wrong type.
    ///
    /// # Errors
    ///
    /// Returns [`ReadError::Unreadable`] when the TOML does not read,
    /// [`ReadError::UnknownEdition`] for an edition this tool does not know,
    /// and [`ReadError::InvalidEdition`] for a whole number below 1.
    pub fn read_edition(source: &str) -> Result<u64, ReadError> {
        let top: EditionOnly = toml::from_str(source)?;
        match top.edition {
            Some(toml::Value::Integer(edition)) if edition < 1 => {
                Err(ReadError::InvalidEdition { edition })
            }
            Some(toml::Value::Integer(edition)) if edition.cast_unsigned() > EDITION => {
                Err(ReadError::UnknownEdition { edition })
            }
            Some(toml::Value::Integer(edition)) => Ok(edition.cast_unsigned()),
            _ => Ok(1),
        }
    }

    /// Reads the declaration of a repository.
    ///
    /// # Errors
    ///
    /// Returns [`ReadError`] when the TOML does not read, names an edition
    /// this tool does not know, carries a field the shape does not have,
    /// writes an exclusion as a pattern, or makes one depend on the file
    /// being empty, or writes a `[[schema]]` entry as a pattern or twice.
    pub fn parse(source: &str) -> Result<Self, ReadError> {
        let declaration = Self::parse_central(source)?;
        for entry in &declaration.exclude {
            if entry.path.is_wildcard() {
                return Err(ReadError::WildcardExclusion {
                    pattern: entry.path.to_string(),
                });
            }
            if entry.only_if_empty {
                return Err(ReadError::ConditionalExclusion {
                    path: entry.path.to_string(),
                });
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for entry in &declaration.schema {
            if entry.path.is_wildcard() {
                return Err(ReadError::WildcardAssignment {
                    pattern: entry.path.to_string(),
                });
            }
            if !seen.insert((&entry.path, &entry.schema)) {
                return Err(ReadError::DuplicateAssignment {
                    path: entry.path.to_string(),
                    schema: entry.schema.to_string(),
                });
            }
        }
        Ok(declaration)
    }

    /// Reads a centrally kept declaration: the shape of the defaults, without
    /// the Dependabot policy, which only [`Central::parse`] takes out first.
    /// Pointed at the real defaults, it refuses `[dependabot]` as an unknown
    /// key; read those with [`Central::parse`].
    ///
    /// The same shape, one freedom more: here an exclusion may be a pattern.
    /// Centrally, work may be excused; locally it may only be added.
    ///
    /// # Errors
    ///
    /// Returns [`ReadError`] when the TOML does not read, names an edition
    /// this tool does not know, or does not match the shape.
    pub fn parse_central(source: &str) -> Result<Self, ReadError> {
        Self::read_edition(source)?;
        toml::from_str::<Self>(source)?.unique_exclusions()
    }

    /// The defaults once [`Central::parse`] has taken out the table only they
    /// hold, read as [`Declaration::parse_central`] reads them. The edition
    /// was read off the whole text before; the text gives an error its line
    /// and column.
    pub(crate) fn from_central_table(
        table: toml::Spanned<toml::de::DeTable<'_>>,
        source: &str,
    ) -> Result<Self, ReadError> {
        <Self as serde::Deserialize>::deserialize(toml::de::Deserializer::from(table))
            .map_err(|mut error| {
                error.set_input(Some(source));
                error
            })?
            .unique_exclusions()
    }

    /// The declaration, once no pattern stands twice under `[[exclude]]`.
    fn unique_exclusions(self) -> Result<Self, ReadError> {
        let declaration = self;
        // As a table, uniqueness came for free: TOML forbids the same key
        // twice. A list does not, so the rule stands here now.
        let mut seen = std::collections::BTreeSet::new();
        for entry in &declaration.exclude {
            if !seen.insert(&entry.path) {
                return Err(ReadError::DuplicateExclusion {
                    pattern: entry.path.to_string(),
                });
            }
        }
        Ok(declaration)
    }
}
