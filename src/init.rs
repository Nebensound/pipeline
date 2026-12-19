//! `init`: the first draft of a repository's switch to the pipeline.
//!
//! It reads the repository, writes the three files a repository needs to call
//! the pipeline and the minimum files every repository holds where they are
//! missing, and says what it did. The declaration `.nebensound/repo.toml`
//! follows from what it recognises in the files Git tracks and from the call;
//! the caller `.github/workflows/nebensound.yml` is the documented caller,
//! pinned to the release of the pipeline this tool belongs to; the Dependabot
//! file `.github/dependabot.yml` is what [`dependabot::render`] gives for the
//! declaration in place, the draft included. Each minimum file that
//! `missing-minimum-file` would report is written from its template
//! ([`conformance::MINIMUM_FILES`]), complete or as a skeleton with a marker.
//!
//! What a person decides, `init` takes as [`Answers`]: from the arguments of
//! the call, and on a terminal from the questions it asks for the others
//! ([`ask`]). Where no answer decides, it writes a [`MARKER`] into the file
//! and names it in its report, and `check` reports every such marker left in
//! a file as the error `unresolved-init-marker` ([`crate::marker`]). An
//! answer that contradicts the repository or another answer ends the call
//! before anything is written ([`Survey::refusals`]). It never overwrites a
//! file, so a second run changes nothing. It stages, commits and pushes
//! nothing, starts no program but Git, and uses no network.
//!
//! Reading the repository ([`Survey::read`]), asking and writing
//! ([`Survey::write`]) are steps of their own, so that a caller can hand in
//! answers of its own and check them before it changes anything.

pub mod answers;
pub mod ask;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::Path;

use crate::EDITION;
use crate::annotate::Coverage;
use crate::audience::Visibility;
use crate::central::Central;
use crate::conformance::{
    self, CODEOWNERS, GITIGNORE, Guidelines, LICENCE, Minimum, README, name_from_address,
};
use crate::dependabot;
use crate::history::Tag;
use crate::ignored::Read;
use crate::marker;
use crate::model::{Audience, Declaration, Publish};
use crate::names::{CheckName, EcosystemName, PresetName, TargetName, VersionWriterName};
use crate::path::RelativePath;
use crate::register::{Preset, Register};
use crate::report::shown;
use crate::repository::{self, Repository};
use crate::tree::Tree;
use crate::version::{Change, TagVersion, Version};
use crate::{Analysis, analyse};

pub use answers::{Answer, Answers};
pub use ask::Terminal;

/// What marks a decision `init` left open, in every file it writes.
// nebensound:allow(todo) the marker init writes into the files it drafts, named once
pub const MARKER: &str = "TODO(init)";

/// Where `init` writes the declaration.
pub const DECLARATION: &str = ".nebensound/repo.toml";

/// Where `init` writes the caller of the pipeline.
pub const CALLER: &str = ".github/workflows/nebensound.yml";

/// Where `init` writes the Dependabot configuration.
pub const DEPENDABOT: &str = ".github/dependabot.yml";

/// The other name Dependabot reads its configuration from. Where a file
/// stands under it, `init` writes none under [`DEPENDABOT`].
const DEPENDABOT_YAML: &str = ".github/dependabot.yaml";

/// The caller as the README documents it, with `{pin}` where the reference of
/// the workflow ends and `nebensound` as its name.
pub const TEMPLATE: &str = include_str!("init/nebensound.yml");

/// What stands in [`TEMPLATE`] where the pin goes.
const PIN: &str = "{pin}";

/// What stands in the template of a minimum file where `init` writes its
/// marker: each on a line of its own, which the answer to the decision
/// replaces.
pub const MARKER_PLACE: &str = "{marker}";

/// What stands in the template of a minimum file where the address of the
/// organization's coding guidelines goes.
pub const GUIDELINES_PLACE: &str = "{guidelines}";

/// What stands in the README's template where the repository's name goes.
pub const NAME_PLACE: &str = "{name}";

/// The link to the licence as the README's template writes it, to
/// `LICENSE`. It is a link that leads somewhere in the template's own
/// folder, so that the template passes the link check as it is, and `init`
/// points it at the licence file the repository holds.
pub const LICENCE_LINK: &str = "[LICENSE](LICENSE)";

/// The pin of a tool that belongs to no release: a reference no branch, tag or
/// commit can have, since a reference holds no `..`, so that a forgotten
/// marker fails the run at once as well as `check`.
// nebensound:allow(todo) the marker init writes into a caller it cannot pin
pub const UNRESOLVED_PIN: &str = "TODO..init # TODO(init): pin the tag of a release of the pipeline, \
                                  vX.Y.Z; this nebensound-repo belongs to no release";

/// The first line of the declaration, which points an editor at the schema.
const SCHEMA: &str = "#:schema https://raw.githubusercontent.com/Nebensound/pipeline/main/schemas/nebensound-declaration.json";

/// The three lines under it, which point a reader at the reference.
const HEADER: &str = "\
# The declaration of this repository: what it consists of and what the
# pipeline does with it. Every field is described in
# https://github.com/Nebensound/pipeline/blob/main/docs/declaration.md
";

/// Where the documents of the pipeline stand, for the report.
const DOCS: &str = "https://github.com/Nebensound/pipeline/blob/main/docs";

/// The prefix of the repository's records: `vX.Y.Z`.
const REPOSITORY_PREFIX: &str = "v";

/// The release a version of this tool belongs to: a version of three numbers
/// other than `0.0.0`. A build from source prints `0.0.0`, and the build of a
/// pull request or of a pre-release carries more than three numbers; none of
/// them is the tag of a release.
#[must_use]
pub fn release(version: &str) -> Option<Version> {
    Version::parse(version)
        .ok()
        .filter(|version| *version != Version::ZERO)
}

/// The caller, pinned to the tag of `release`, or with [`UNRESOLVED_PIN`]
/// when there is none.
#[must_use]
pub fn caller(release: Option<Version>) -> String {
    let pin = release.map_or_else(
        || UNRESOLVED_PIN.to_owned(),
        |version| format!("v{version}"),
    );
    TEMPLATE.replace(PIN, &pin)
}

/// Whether `init` writes a file at this path: the declaration, the caller,
/// the Dependabot configuration or a minimum file at the path it is written
/// at ([`conformance::MINIMUM_FILES`]).
#[must_use]
pub fn writes(path: &RelativePath) -> bool {
    let path = path.to_string();
    [DECLARATION, CALLER, DEPENDABOT]
        .into_iter()
        .chain(
            conformance::MINIMUM_FILES
                .iter()
                .map(|minimum| minimum.written),
        )
        .any(|written| written == path)
}

/// The text of a minimum file from its template: the marker, the first
/// address of the coding guidelines the defaults hold and the repository's
/// name in place of their placeholders, and the link to the licence pointed
/// at `licence`, the path of the licence file. Where the defaults hold no
/// address, a marker stands in its place. An `answer` takes the place of the
/// whole line that holds the marker, as it stands.
#[must_use]
pub fn minimum_file(
    template: &str,
    name: &str,
    licence: &str,
    guidelines: &Guidelines,
    answer: Option<&str>,
) -> String {
    let address = guidelines.addresses.first().map_or(MARKER, String::as_str);
    template
        .split_inclusive('\n')
        .map(|line| match answer {
            Some(answer) if line.contains(MARKER_PLACE) => format!("{}\n", answer.trim_end()),
            _ => line
                .replace(MARKER_PLACE, MARKER)
                .replace(GUIDELINES_PLACE, address)
                .replace(LICENCE_LINK, &format!("[{licence}]({licence})"))
                .replace(NAME_PLACE, name),
        })
        .collect()
}

/// The highest release of the unit whose records start with `prefix`, as
/// phase 0 reads a tag: `<prefix>X.Y.Z` or `<prefix>X.Y.Z-pre.N`, with the
/// name of the tag that records it.
#[must_use]
pub fn highest<'a>(prefix: &str, tags: &'a [Tag]) -> Option<(TagVersion, &'a str)> {
    tags.iter()
        .filter_map(|tag| {
            let version = TagVersion::parse(tag.name.strip_prefix(prefix)?)?;
            Some((version, tag.name.as_str()))
        })
        .max_by_key(|(version, _)| *version)
}

/// The lowest `minimum-version` that passes a release: its three numbers for
/// a pre-release, the next patch for a full one. [`None`] when no version
/// follows it.
#[must_use]
pub fn passing(release: TagVersion) -> Option<Version> {
    if release.is_pre() {
        Some(release.version)
    } else {
        release.version.raised(Change::Patch)
    }
}

/// What `init` did, as its report says it, and whether a file could not be
/// written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The report, ended by a line break.
    pub report: String,
    /// Whether a file `init` meant to write could not be written.
    pub failed: bool,
    /// How many markers the files written hold.
    pub markers: usize,
}

/// What the report gathers while `init` runs.
#[derive(Debug, Default)]
struct Report {
    /// Each file written, and whether it holds a marker.
    written: Vec<(&'static str, bool)>,
    left_alone: Vec<String>,
    failed: Vec<String>,
    recognised: Vec<String>,
    markers: Vec<String>,
    uncovered: Vec<String>,
    minimum: Vec<String>,
    workflows: Vec<String>,
}

/// Why `init` wrote nothing.
#[derive(Debug, thiserror::Error)]
pub enum Failure {
    /// The repository could not be read: Git does not run, or the folder is
    /// no repository.
    #[error(transparent)]
    Repository(#[from] repository::Error),
    /// The answers contradict the repository or each other, each said once.
    #[error("{}", .0.join("\n"))]
    Refused(Vec<String>),
}

/// Reads the repository, asks on `terminal` for the answers not given, writes
/// the three files and the minimum files where they are missing, and says what
/// it did. `visibility` is how GitHub shows the repository, as the call names
/// it; `version` is this tool's own.
///
/// # Errors
///
/// Returns what reading the repository failed at, or every answer given that
/// contradicts the repository or another, before anything is written or
/// asked. A file that cannot be written is no error but a line of the
/// report, and [`Outcome::failed`].
pub fn run(
    repository: &Repository,
    central: &Central,
    visibility: Option<Visibility>,
    answers: Answers,
    terminal: Option<&mut Terminal<'_>>,
    version: &str,
) -> Result<Outcome, Failure> {
    let survey = Survey::read(repository, central, visibility)?;
    let refusals = survey.refusals(&answers, terminal.is_some());
    if !refusals.is_empty() {
        return Err(Failure::Refused(refusals));
    }
    let answers = survey.asked(answers, terminal)?;
    Ok(survey.write(&answers, version, Reader::Person))
}

/// Who reads the report of `init`, and so how it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// A person who called `init`: the report ends with the next steps and
    /// with the steps of the organization's owner on the day the repository
    /// switches.
    Person,
    /// `new`, which takes the next steps over itself and says what is left:
    /// the report ends with what `init` wrote and found.
    New,
}

/// What `init` reads before it writes anything: the repository, and for each
/// file whether `init` writes it.
pub struct Survey<'a> {
    repository: &'a Repository,
    central: &'a Central,
    visibility: Option<Visibility>,
    tree: Tree,
    tags: Vec<Tag>,
    name: String,
    /// The declaration in place, as read, or [`None`] where `init` drafts
    /// one.
    in_place: Option<Result<String, String>>,
    /// The presets that fit, the first the one written unless an answer
    /// chooses another; none where a declaration is in place.
    fits: Vec<Fit<'a>>,
    /// What reading the manifests found beside the presets that fit.
    fit_notes: Vec<String>,
    /// The folders of the packages below the root: each can be a component.
    packages: Vec<RelativePath>,
    /// Each minimum file the repository lacks, with why `init` writes none
    /// where it does not.
    minimum: Vec<(Minimum, Result<(), String>)>,
    /// The path the README links the licence at.
    licence: String,
}

impl<'a> Survey<'a> {
    /// Reads the repository.
    ///
    /// # Errors
    ///
    /// Returns what reading it failed at: Git does not run, or the folder is
    /// no repository.
    pub fn read(
        repository: &'a Repository,
        central: &'a Central,
        visibility: Option<Visibility>,
    ) -> Result<Self, repository::Error> {
        let tree = repository.tree()?;
        let tags = repository.tags_held_by_head()?;
        let name = name(repository)?;
        let untracked = untracked(repository)?;
        let root = repository.root();
        Ok(Self::of(
            repository,
            central,
            visibility,
            (tree, tags, name),
            &untracked,
            &|written| present(root, written),
        ))
    }

    /// A repository that does not exist yet, named `name`: what `init` will
    /// find in it once it is created with a first commit that holds no file.
    /// So the answers can be checked and asked before it is created.
    #[must_use]
    pub fn empty(
        repository: &'a Repository,
        central: &'a Central,
        visibility: Option<Visibility>,
        name: String,
    ) -> Self {
        // Nothing is read from the folder: once created, it holds only the
        // first commit, which holds no file.
        Self::of(
            repository,
            central,
            visibility,
            (Tree::default(), Vec::new(), name),
            &[],
            &|_| false,
        )
    }

    /// What `init` finds, from what was read of the repository.
    /// `present` says whether a file stands at a path of the repository.
    fn of(
        repository: &'a Repository,
        central: &'a Central,
        visibility: Option<Visibility>,
        (tree, tags, name): (Tree, Vec<Tag>, String),
        untracked: &[String],
        present: &dyn Fn(&str) -> bool,
    ) -> Self {
        let read = repository.reader();
        let in_place = present(DECLARATION).then(|| read(&path(DECLARATION)));
        let mut fit_notes = Vec::new();
        let fits = if in_place.is_none() {
            fits(&tree, &read, central.register(), &mut fit_notes)
        } else {
            Vec::new()
        };
        let licence = held(&tree, untracked, LICENCE).unwrap_or_else(|| LICENCE.written.to_owned());
        let minimum = conformance::missing(tree.files())
            .into_iter()
            .map(|minimum| {
                let place = if present(minimum.written) {
                    Err("it exists, and init never overwrites a file".to_owned())
                } else if let Some(other) = held(&tree, untracked, minimum) {
                    Err(format!(
                        "{} counts in its place, and init writes none beside it",
                        shown(&other)
                    ))
                } else {
                    Ok(())
                };
                (minimum, place)
            })
            .collect();
        Self {
            repository,
            central,
            visibility,
            packages: candidates(&tree),
            tree,
            tags,
            name,
            in_place,
            fits,
            fit_notes,
            minimum,
            licence,
        }
    }

    /// The answers, with every question asked on the terminal, if there is
    /// one, that applies.
    ///
    /// # Errors
    ///
    /// Returns every answer that contradicts another once the questions are
    /// asked: where the input ended before the preset was chosen, `--publish`
    /// is held to the preset written, as without a terminal.
    pub fn asked(
        &self,
        answers: Answers,
        terminal: Option<&mut Terminal<'_>>,
    ) -> Result<Answers, Failure> {
        let Some(terminal) = terminal else {
            return Ok(answers);
        };
        let answers = ask::ask(self, answers, terminal);
        let refusals = self.refusals(&answers, false);
        if refusals.is_empty() {
            Ok(answers)
        } else {
            Err(Failure::Refused(refusals))
        }
    }

    /// Whether `init` drafts the declaration.
    fn drafts(&self) -> bool {
        self.in_place.is_none()
    }

    /// Whether `init` writes the file at `written`, the declaration or a
    /// minimum file, or why not.
    fn writes(&self, written: &str) -> Result<(), String> {
        if written == DECLARATION {
            return if self.drafts() {
                Ok(())
            } else {
                Err("it exists, and init never overwrites a file".to_owned())
            };
        }
        self.minimum
            .iter()
            .find(|(minimum, _)| minimum.written == written)
            .map_or_else(
                || Err("Git tracks one in the repository already".to_owned()),
                |(_, place)| place.clone(),
            )
    }

    /// Every answer given that contradicts the repository or another answer,
    /// each as the argument that gives it names it. Nothing is written while
    /// there is one. `asking` says whether the questions are still to be
    /// asked: then `--publish` is refused only where no preset left to choose
    /// publishes, and the preset question holds its answer to it.
    #[must_use]
    pub fn refusals(&self, answers: &Answers, asking: bool) -> Vec<String> {
        let files = [
            ("--audience", answers.audience.answered(), DECLARATION),
            ("--preset", answers.preset.answered(), DECLARATION),
            ("--publish", answers.publish.answered(), DECLARATION),
            (
                "--component or --no-components",
                answers.components.answered(),
                DECLARATION,
            ),
            ("--purpose", answers.purpose.answered(), README.written),
            ("--owner", answers.owners.answered(), CODEOWNERS.written),
            ("--license", answers.licence.answered(), LICENCE.written),
        ];
        let mut refusals: Vec<String> = files
            .into_iter()
            .filter(|(_, given, _)| *given)
            .filter_map(|(argument, _, written)| {
                self.writes(written).err().map(|why| {
                    format!("{argument} answers for {written}, which init does not write: {why}")
                })
            })
            .collect();
        let checks = [
            answers
                .audience
                .given()
                .map(|audience| self.check_audience(*audience)),
            answers.preset.given().map(|name| self.check_preset(name)),
            answers
                .publish
                .given()
                .filter(|publish| **publish)
                .map(|_| self.check_publish(&answers.preset, asking)),
            answers
                .components
                .given()
                .map(|components| self.check_components(components)),
        ];
        refusals.extend(checks.into_iter().flatten().filter_map(Result::err));
        refusals
    }

    /// The audience of the repository, as far as it is known: the answer,
    /// else what `--visibility public` says for a draft, else what the
    /// declaration in place says.
    fn audience(&self, answers: &Answers) -> Option<Audience> {
        if let Some(audience) = answers.audience.given() {
            return Some(*audience);
        }
        match &self.in_place {
            None => (self.visibility == Some(Visibility::Public)).then_some(Audience::Public),
            Some(text) => text
                .as_ref()
                .ok()
                .and_then(|text| Declaration::parse(text).ok())
                .and_then(|declaration| declaration.repo.audience),
        }
    }

    /// An audience, read and checked.
    fn audience_answer(&self, text: &str) -> Result<Answer<Audience>, String> {
        let answer = answers::audience(text)?;
        if let Some(audience) = answer.given() {
            self.check_audience(*audience)?;
        }
        Ok(answer)
    }

    /// Whether an audience fits how GitHub shows the repository, where the
    /// call names it: `public` exactly when the repository is public.
    fn check_audience(&self, audience: Audience) -> Result<(), String> {
        match self.visibility {
            Some(visibility)
                if (audience == Audience::Public) != (visibility == Visibility::Public) =>
            {
                Err(format!(
                    "the audience {audience} does not fit a repository that is {visibility} on \
                     GitHub (--visibility {visibility}): public is declared exactly when the \
                     repository is public"
                ))
            }
            _ => Ok(()),
        }
    }

    /// A preset, read and checked.
    fn preset_answer(&self, text: &str) -> Result<Answer<PresetName>, String> {
        let answer = answers::preset(text)?;
        if let Some(name) = answer.given() {
            self.check_preset(name)?;
        }
        Ok(answer)
    }

    /// Whether a preset fits the repository.
    fn check_preset(&self, name: &PresetName) -> Result<(), String> {
        if self.fits.iter().any(|fit| fit.name == name) {
            return Ok(());
        }
        let names: Vec<&str> = self.fits.iter().map(|fit| fit.name.as_str()).collect();
        Err(if names.is_empty() {
            format!("the preset {name} does not fit: no preset fits what init recognised")
        } else {
            format!(
                "the preset {name} does not fit; what fits is {}",
                names.join(", ")
            )
        })
    }

    /// The preset `init` writes for the repository: the one answered, else
    /// the first that fits.
    fn written_fit(&self, preset: &Answer<PresetName>) -> Option<&Fit<'a>> {
        match preset.given() {
            Some(name) => self.fits.iter().find(|fit| fit.name == name),
            None => self.fits.first(),
        }
    }

    /// The preset written and the targets it publishes to, where it publishes.
    fn publication(&self, preset: &Answer<PresetName>) -> Option<(&PresetName, Vec<&str>)> {
        let fit = self.written_fit(preset)?;
        targets(fit.preset).map(|targets| (fit.name, targets))
    }

    /// Whether a preset that can still be written publishes, so that
    /// publishing means something: where the preset question is still to be
    /// asked (`asking`), any preset that fits can be; otherwise the one
    /// written.
    fn check_publish(&self, preset: &Answer<PresetName>, asking: bool) -> Result<(), String> {
        let open = asking && !preset.answered() && self.fits.len() > 1;
        let candidates: Vec<&Fit<'_>> = if open {
            self.fits.iter().collect()
        } else {
            self.written_fit(preset).into_iter().collect()
        };
        if candidates.is_empty() {
            return Err(
                "--publish: no preset that fits is written, so nothing is there to publish"
                    .to_owned(),
            );
        }
        if candidates.iter().any(|fit| targets(fit.preset).is_some()) {
            return Ok(());
        }
        let nowhere: Vec<String> = candidates
            .iter()
            .map(|fit| format!("the preset {} publishes nowhere", fit.name))
            .collect();
        Err(format!("--publish: {}", nowhere.join("; ")))
    }

    /// The components, read and checked.
    fn components_answer(&self, text: &str) -> Result<Answer<Vec<answers::Component>>, String> {
        let answer = answers::components(text)?;
        if let Some(components) = answer.given() {
            self.check_components(components)?;
        }
        Ok(answer)
    }

    /// Whether each component is a package `init` found, and no two share a
    /// name.
    fn check_components(&self, components: &[answers::Component]) -> Result<(), String> {
        for (index, component) in components.iter().enumerate() {
            if !self.packages.contains(&component.path) {
                let found: Vec<String> = self
                    .packages
                    .iter()
                    .map(|package| shown(&package.to_string()))
                    .collect();
                return Err(if found.is_empty() {
                    format!(
                        "{} is none of the packages init found: it found none below the root",
                        shown(&component.path.to_string())
                    )
                } else {
                    format!(
                        "{} is none of the packages init found: {}",
                        shown(&component.path.to_string()),
                        found.join(", ")
                    )
                });
            }
            if let Some(other) = components[..index]
                .iter()
                .find(|other| other.name == component.name && other.path != component.path)
            {
                return Err(format!(
                    "{} and {} would both be the component {}",
                    shown(&other.path.to_string()),
                    shown(&component.path.to_string()),
                    component.name
                ));
            }
        }
        Ok(())
    }

    /// Writes the files with these answers and says what it did.
    #[must_use]
    pub fn write(&self, answers: &Answers, version: &str, reader: Reader) -> Outcome {
        let root = self.repository.root();
        let mut report = Report::default();

        let in_place = match &self.in_place {
            None => {
                let text = self.draft(answers, &mut report);
                if put(root, DECLARATION, &text, &mut report) {
                    Ok(text)
                } else {
                    Err("init could not write its draft".to_owned())
                }
            }
            Some(text) => {
                report.left_alone.push(format!(
                    "{DECLARATION}: it exists, and init never overwrites a file"
                ));
                text.clone()
            }
        };
        let analysis = in_place
            .and_then(|text| Declaration::parse(&text).map_err(|error| error.to_string()))
            .map(|declaration| analyse(&declaration, self.central, &self.tree));
        if self.drafts()
            && let Ok(analysis) = &analysis
        {
            report.uncovered = uncovered(analysis);
        }

        if present(root, CALLER) {
            report.left_alone.push(format!(
                "{CALLER}: it exists, and init never overwrites a file"
            ));
        } else {
            let release = release(version);
            report.recognised.push(release.map_or_else(
                || {
                    format!(
                        "pin left open: this tool prints the version {version}, and so belongs \
                         to no release of the pipeline"
                    )
                },
                |release| {
                    format!("pin v{release}: the release of the pipeline this tool belongs to")
                },
            ));
            put(root, CALLER, &caller(release), &mut report);
        }

        dependabot_file(root, &analysis, self.central, &mut report);

        for (minimum, place) in &self.minimum {
            if let Err(why) = place {
                report
                    .left_alone
                    .push(format!("{}: {why}", minimum.written));
                continue;
            }
            let answer = answer_for(*minimum, answers, &mut report);
            let text = minimum_file(
                minimum.template,
                &self.name,
                &self.licence,
                self.central.guidelines(),
                answer.as_deref(),
            );
            if !put(root, minimum.written, &text, &mut report) {
                report.minimum.push(minimum.written.to_owned());
            }
        }
        report.workflows = self
            .tree
            .files()
            .filter(|file| workflow(file) && file.to_string() != CALLER)
            .map(|file| shown(&file.to_string()))
            .collect();

        Outcome {
            report: render(&report, self.visibility, reader),
            failed: !report.failed.is_empty(),
            markers: report.markers.len(),
        }
    }
}

/// The line an answer writes in place of the marker of a minimum file, if
/// one answers it: the purpose in the README, the owners in `CODEOWNERS`,
/// the licence in `LICENSE`.
fn answer_for(minimum: Minimum, answers: &Answers, report: &mut Report) -> Option<String> {
    let (what, line) = if minimum.written == README.written {
        let purpose = answers.purpose.given()?;
        ("purpose".to_owned(), purpose.markdown())
    } else if minimum.written == CODEOWNERS.written {
        let owners: Vec<String> = answers
            .owners
            .given()?
            .iter()
            .map(ToString::to_string)
            .collect();
        (
            format!("owners {}", owners.join(" ")),
            format!("* {}", owners.join(" ")),
        )
    } else if minimum.written == LICENCE.written {
        let licence = answers.licence.given()?;
        (format!("licence {licence}"), licence.text().to_owned())
    } else {
        return None;
    };
    report
        .recognised
        .push(format!("{what}: as answered, in {}", minimum.written));
    Some(line)
}

/// Writes the Dependabot configuration the declaration in place gives, the
/// draft included, unless one stands under either name Dependabot reads.
fn dependabot_file(
    root: &Path,
    analysis: &Result<Analysis, String>,
    central: &Central,
    report: &mut Report,
) {
    if present(root, DEPENDABOT) {
        report.left_alone.push(format!(
            "{DEPENDABOT}: it exists, and init never overwrites a file"
        ));
        return;
    }
    if present(root, DEPENDABOT_YAML) {
        report.left_alone.push(format!(
            "{DEPENDABOT}: {DEPENDABOT_YAML} exists, which Dependabot reads in its place"
        ));
        return;
    }
    match analysis {
        Ok(analysis) => {
            let text = dependabot::render(&dependabot::entries(analysis, central));
            put(root, DEPENDABOT, &text, report);
        }
        Err(why) => report.left_alone.push(format!(
            "{DEPENDABOT}: no declaration that reads is in place ({}), and the file follows \
             from it; `nebensound-repo dependabot` prints it once one reads",
            shown(why)
        )),
    }
}

/// The repository's name as `check` takes it from Git, the last part of the
/// address of `origin`, else the name of the repository's folder.
fn name(repository: &Repository) -> Result<String, repository::Error> {
    let origin = repository.origin()?;
    Ok(origin
        .as_deref()
        .and_then(name_from_address)
        .unwrap_or_else(|| folder_name(repository.root())))
}

/// A name as a key of a TOML table: bare where TOML reads it as one key,
/// quoted where it holds a dot, which TOML would read as a key inside
/// another. A component's name holds only letters, digits, `-` and `.`, none
/// of which a quoted key needs to escape.
fn key(name: &str) -> String {
    if name.contains('.') {
        format!("\"{name}\"")
    } else {
        name.to_owned()
    }
}

/// The name of the folder at `root`, also where the call names it as `.`.
fn folder_name(root: &Path) -> String {
    let absolute = fs::canonicalize(root).unwrap_or(root.to_path_buf());
    absolute
        .file_name()
        .map_or(String::new(), |name| name.to_string_lossy().into_owned())
}

/// The files in the folders of the minimum files that Git does not track and
/// does not ignore, read before anything is written. Where `init` is to write
/// the `.gitignore`, what it will ignore counts as ignored already: a file it
/// names can never be tracked, so it never counts as a minimum file.
fn untracked(repository: &Repository) -> Result<Vec<String>, repository::Error> {
    let mut folders: Vec<&str> = conformance::MINIMUM_FILES
        .iter()
        .flat_map(|minimum| minimum.folders().iter().copied())
        .collect();
    folders.sort_unstable();
    folders.dedup();
    let excludes: Vec<&str> = if present(repository.root(), GITIGNORE.written) {
        Vec::new()
    } else {
        GITIGNORE
            .template
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect()
    };
    repository.untracked(&folders, &excludes)
}

/// The path of the file that counts as this minimum file, as
/// `missing-minimum-file` counts one: a file Git tracks, else one it could
/// track, `untracked`; the first in name order of each. Folders and files Git
/// ignores never count.
fn held(tree: &Tree, untracked: &[String], minimum: Minimum) -> Option<String> {
    let first = |mut found: Vec<String>| {
        found.sort();
        found.into_iter().next()
    };
    first(
        tree.files()
            .filter(|file| minimum.held_by(file))
            .map(ToString::to_string)
            .collect(),
    )
    .or_else(|| {
        first(
            untracked
                .iter()
                .filter(|file| minimum.held_by(&path(file)))
                .cloned()
                .collect(),
        )
    })
}

/// A path `init` writes, as a path in the repository.
fn path(written: &str) -> RelativePath {
    written
        .split('/')
        .fold(RelativePath::root(), |path, segment| path.join(segment))
}

/// Whether anything stands at this path of the repository: a file, a folder or
/// a link, even one that points nowhere.
fn present(root: &Path, written: &str) -> bool {
    fs::symlink_metadata(root.join(written)).is_ok()
}

/// Writes a file `init` writes, records in the report how that went, with
/// every marker it holds, and says whether the file was written.
fn put(root: &Path, written: &'static str, text: &str, report: &mut Report) -> bool {
    match write_new(root, written, text) {
        Ok(()) => {
            let markers = marker::init_markers(text);
            report.written.push((written, !markers.is_empty()));
            for (position, rest) in markers {
                report.markers.push(format!(
                    "{written}:{}:{}: {rest}",
                    position.line, position.column
                ));
            }
            true
        }
        Err(why) => {
            report.failed.push(format!("{written}: {why}"));
            false
        }
    }
}

/// Writes a new file below the root, with the folders it needs. Every folder
/// on the way that exists has to be a folder and no link, and the file must
/// not exist yet: what stands there is never written over, and a link could
/// point the write out of the repository.
fn write_new(root: &Path, written: &str, text: &str) -> Result<(), String> {
    let (folders, file) = written.rsplit_once('/').unwrap_or(("", written));
    let mut place = root.to_path_buf();
    for folder in folders.split('/') {
        place.push(folder);
        match fs::symlink_metadata(&place) {
            Ok(entry) if entry.is_dir() => {}
            Ok(_) => {
                return Err(format!(
                    "{} is no folder but a file or a link, and init writes below folders only",
                    shown(&place.display().to_string())
                ));
            }
            Err(_) => fs::create_dir(&place).map_err(|error| error.to_string())?,
        }
    }
    let target = place.join(file);
    let mut opened = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(|error| error.to_string())?;
    fill(&target, &mut opened, text)
}

/// Writes `text` into the file `init` just created at `target`, opened as
/// `opened`. When the write fails, it removes the file again: a file cut off
/// halfway would stay, and every later run would leave it alone as one that
/// exists.
///
/// # Errors
///
/// Returns why the write failed, and why removing the file failed too, if it
/// did.
pub fn fill(target: &Path, opened: &mut impl Write, text: &str) -> Result<(), String> {
    opened.write_all(text.as_bytes()).map_err(|error| {
        fs::remove_file(target).map_or_else(
            |removing| {
                format!(
                    "{error}; what was written of it stays at {}, since removing it failed: \
                     {removing}",
                    shown(&target.display().to_string())
                )
            },
            |()| format!("{error}; init removed what it had written of it"),
        )
    })
}

impl Survey<'_> {
    /// The draft of the declaration, from the tree, the tags `HEAD` contains,
    /// the call and the answers. What it recognises goes into the report.
    fn draft(&self, answers: &Answers, report: &mut Report) -> String {
        // A new declaration names the newest edition.
        let mut text = format!("{SCHEMA}\n\n{HEADER}\nedition = {EDITION}\n\n[repo]\n");
        text.push_str(&audience(self.visibility, &answers.audience, report));
        text.push_str(&floor(&self.tags, report));
        report.recognised.extend(self.fit_notes.iter().cloned());
        text.push_str(&self.preset(answers, report));
        text.push_str(&self.components(&answers.components, report));
        text
    }

    /// The lines of the declaration that name the repository's pipeline.
    fn preset(&self, answers: &Answers, report: &mut Report) -> String {
        let Some(written) = self.written_fit(&answers.preset) else {
            let checks: Vec<&str> = self
                .central
                .base_checks()
                .iter()
                .map(CheckName::as_str)
                .collect();
            report
                .recognised
                .push("preset none: no preset fits, so only the base set runs".to_owned());
            return format!(
                "# No preset fits what init recognised, so only the base set runs: the checks\n\
                 # {}.\n\
                 pipeline = \"none\"\n",
                checks.join(", ")
            );
        };
        let mut text = String::new();
        if answers.preset.given().is_some() {
            report.recognised.push(format!(
                "preset {}: as answered; {}",
                written.name, written.why
            ));
        } else {
            for other in self.fits.iter().skip(1) {
                let _ = write!(
                    text,
                    // nebensound:allow(todo) the marker init writes for each further preset that fits
                    "# TODO(init): keep the pipeline below, or write the preset {} instead.\n\
                     # It fits as well: {}.\n",
                    other.name, other.why
                );
                report.recognised.push(format!(
                    "preset {} left open: it fits as well, as {}",
                    other.name, other.why
                ));
            }
            report
                .recognised
                .push(format!("preset {}: {}", written.name, written.why));
        }
        let publish = answers.publish.given() == Some(&true);
        text.push_str(&pipeline(written, "repo", publish, report));
        text
    }

    /// The components the answer names, each a table of its own, or the
    /// marker that lists the packages where none answers.
    fn components(&self, answer: &Answer<Vec<answers::Component>>, report: &mut Report) -> String {
        if self.packages.is_empty() {
            return String::new();
        }
        let shown_packages = || -> Vec<String> {
            self.packages
                .iter()
                .map(|package| shown(&package.to_string()))
                .collect()
        };
        let Some(components) = answer.given() else {
            let mut text = String::from(
                // nebensound:allow(todo) the marker init writes for the components it cannot name
                "\n# TODO(init): declare the Cargo packages below that are components.\n\
                 # Each can be a component of its own, with a version and releases of its own:\n\
                 # declare those that are under [component], each with its path, and remove\n\
                 # this comment.\n",
            );
            for package in shown_packages() {
                let _ = writeln!(text, "# - {package}");
            }
            report.recognised.push(format!(
                "components left open: the Cargo packages {}",
                shown_packages().join(", ")
            ));
            return text;
        };
        if components.is_empty() {
            report.recognised.push(format!(
                "components: none, as answered; the Cargo packages {} stay part of the repository",
                shown_packages().join(", ")
            ));
        }
        let read = self.repository.reader();
        let mut text = String::new();
        for component in components {
            let name = &component.name;
            let table = format!("component.{}", key(name.as_str()));
            let path = toml::Value::String(component.path.to_string());
            let _ = write!(text, "\n[{table}]\npath = {path}\n");
            let manifest = component.path.join("Cargo.toml");
            let fit = read(&manifest)
                .and_then(|text| {
                    text.parse::<toml::Table>()
                        .map_err(|error| error.to_string())
                })
                .map(|table| rust(&table, &self.tree, &component.path));
            match fit {
                Ok((wanted, why)) => {
                    report.recognised.push(format!(
                        "component {name}: {}, as answered",
                        shown(&component.path.to_string())
                    ));
                    // A preset the register does not hold writes no pipeline.
                    text.push_str(
                        &fit_named(self.central.register(), wanted, why)
                            .map(|fit| pipeline(&fit, &table, false, report))
                            .unwrap_or_default(),
                    );
                }
                Err(why) => report.recognised.push(format!(
                    "component {name}: {}, as answered, without a preset: {} does not read ({})",
                    shown(&component.path.to_string()),
                    shown(&manifest.to_string()),
                    shown(why.trim())
                )),
            }
        }
        text
    }
}

/// The lines of `[repo]` that say for whom the repository is meant: the
/// answer, `public` for a public repository, the only audience that fits it,
/// and a marker otherwise.
fn audience(
    visibility: Option<Visibility>,
    answer: &Answer<Audience>,
    report: &mut Report,
) -> String {
    if let Some(audience) = answer.given() {
        report
            .recognised
            .push(format!("audience {audience}: as answered"));
        return format!("audience = \"{audience}\"\n");
    }
    match visibility {
        Some(Visibility::Public) => {
            report.recognised.push(
                "audience public: the repository is public on GitHub (--visibility public), and \
                 a public repository is meant for the public"
                    .to_owned(),
            );
            "audience = \"public\"\n".to_owned()
        }
        Some(other) => {
            report.recognised.push(format!(
                "audience left open: the repository is {other} on GitHub, which fits internal \
                 and customer alike"
            ));
            // nebensound:allow(todo) the marker init writes for an audience it cannot tell
            "# TODO(init): write audience = \"internal\" or \"customer\".\n\
             # For whom the repository is meant: \"internal\" for the organization alone,\n\
             # \"customer\" when a customer can see it.\n"
                .to_owned()
        }
        None => {
            report.recognised.push(
                "audience left open: the call names no --visibility, and init does not guess it"
                    .to_owned(),
            );
            // nebensound:allow(todo) the marker init writes for an audience it cannot tell
            "# TODO(init): write audience = \"public\", \"internal\" or \"customer\".\n\
             # For whom the repository is meant: \"public\" when it is public on GitHub,\n\
             # \"internal\" for the organization alone, \"customer\" when a customer can see\n\
             # it.\n"
                .to_owned()
        }
    }
}

/// The line of `[repo]` that lifts the repository's versions above the
/// releases its old tags record, if any do.
fn floor(tags: &[Tag], report: &mut Report) -> String {
    let Some((release, tag)) = highest(REPOSITORY_PREFIX, tags) else {
        return String::new();
    };
    let tag = shown(tag);
    if let Some(floor) = passing(release) {
        report.recognised.push(format!(
            "minimum-version {floor}: above {tag}, the highest release the tags HEAD contains \
             record"
        ));
        format!(
            "# Above {tag}, the highest release the old tags record.\n\
             minimum-version = \"{floor}\"\n"
        )
    } else {
        report.recognised.push(format!(
            "minimum-version left open: no version passes the tag {tag}"
        ));
        format!(
            // nebensound:allow(todo) the marker init writes for a tag no version follows
            "# TODO(init): delete the tag {tag} if nobody published it.\n\
             # No version follows it, so no minimum-version can pass it.\n"
        )
    }
}

/// A preset that fits the repository, and why.
struct Fit<'a> {
    name: &'a PresetName,
    preset: &'a Preset,
    why: String,
}

/// The presets that fit the repository, the first the one written unless an
/// answer chooses another: Rust by the manifest at the root, then a Python
/// service by its lockfile and Dockerfile. A preset the register does not
/// hold fits nothing. What keeps a preset from fitting goes into `notes`.
fn fits<'a>(
    tree: &Tree,
    read: &Read<'_>,
    register: &'a Register,
    notes: &mut Vec<String>,
) -> Vec<Fit<'a>> {
    let root = RelativePath::root();
    let manifest = root.join("Cargo.toml");
    let dockerfile = root.join("deploy").join("Dockerfile");
    let mut named: Vec<(&str, String)> = Vec::new();
    if tree.holds(&manifest) {
        match read(&manifest).and_then(|text| {
            text.parse::<toml::Table>()
                .map_err(|error| error.to_string())
        }) {
            Ok(table) => named.push(rust(&table, tree, &root)),
            Err(why) => notes.push(format!(
                "no Rust preset: Cargo.toml at the root does not read ({})",
                shown(why.trim())
            )),
        }
    }
    if tree.holds(&root.join("uv.lock")) && tree.holds(&dockerfile) {
        named.push((
            "python-service",
            "uv.lock and deploy/Dockerfile stand at the root".to_owned(),
        ));
    }
    named
        .into_iter()
        .filter_map(|(wanted, why)| fit_named(register, wanted, why))
        .collect()
}

/// The preset of the register with this name, as one that fits for `why`.
fn fit_named<'a>(register: &'a Register, wanted: &str, why: String) -> Option<Fit<'a>> {
    register
        .preset
        .iter()
        .find(|(name, _)| name.as_str() == wanted)
        .map(|(name, preset)| Fit { name, preset, why })
}

/// The Rust preset the manifest in `folder` names, and why.
fn rust(manifest: &toml::Table, tree: &Tree, folder: &RelativePath) -> (&'static str, String) {
    let source = folder.join("src");
    let dockerfile = folder.join("deploy").join("Dockerfile");
    let place = if folder.is_root() {
        "at the root".to_owned()
    } else {
        format!("in {}", shown(&folder.to_string()))
    };
    let binary = tree.holds(&source.join("main.rs"))
        || tree.files().any(|file| source.join("bin").contains(file))
        || manifest.contains_key("bin");
    if !manifest.contains_key("package") {
        (
            "rust-workspace",
            format!("Cargo.toml {place} holds no package of its own"),
        )
    } else if tree.holds(&dockerfile) {
        (
            "rust-service",
            format!("Cargo.toml {place} holds a package, and deploy/Dockerfile stands beside it"),
        )
    } else if binary {
        (
            "rust-binary",
            format!("Cargo.toml {place} holds a package with a binary"),
        )
    } else {
        (
            "rust-library",
            format!("Cargo.toml {place} holds a package without a binary"),
        )
    }
}

/// The targets a preset publishes to, where it publishes.
fn targets(preset: &Preset) -> Option<Vec<&str>> {
    match &preset.publish {
        Publish::To(targets) if !targets.is_empty() => {
            Some(targets.iter().map(TargetName::as_str).collect())
        }
        _ => None,
    }
}

/// The pipeline of a unit as the declaration writes it, in the table
/// `table` (`repo` or `component.<name>`): a preset that publishes written
/// out with `publish = false`, since only a person decides to publish, and
/// one that publishes nothing, or that is to publish as answered, by its
/// name.
fn pipeline(fit: &Fit<'_>, table: &str, publish: bool, report: &mut Report) -> String {
    let Fit { name, preset, why } = fit;
    let unit = if table == "repo" {
        String::new()
    } else {
        format!(" of {}", table.replacen('.', " ", 1))
    };
    let Some(targets) = targets(preset) else {
        return format!("# The preset {name}: {why}.\npipeline = \"{name}\"\n");
    };
    if publish {
        report.recognised.push(format!(
            "publication{unit}: to {}, as answered, as the preset {name} publishes",
            targets.join(", ")
        ));
        return format!(
            "# The preset {name}: {why}. It publishes to {}.\npipeline = \"{name}\"\n",
            targets.join(", ")
        );
    }
    report.recognised.push(format!(
        "publication{unit}: none. The preset {name} publishes to {}; init wrote it out with \
         publish = false, since only a person decides to publish",
        targets.join(", ")
    ));
    let list = |names: Vec<&str>| {
        let quoted: Vec<String> = names.iter().map(|name| format!("\"{name}\"")).collect();
        format!("[{}]", quoted.join(", "))
    };
    let mut text = format!(
        "\n# The preset {name}, written out with publish = false: nothing is published\n\
         # until a person decides it. To publish, name the targets under publish, or\n\
         # write pipeline = \"{name}\" in [{table}] in place of this table.\n\
         [{table}.pipeline]\n"
    );
    if !preset.version.is_empty() {
        let writers = preset
            .version
            .iter()
            .map(VersionWriterName::as_str)
            .collect();
        let _ = writeln!(text, "version = {}", list(writers));
    }
    let checks = preset.check.iter().map(CheckName::as_str).collect();
    let _ = writeln!(text, "check = {}", list(checks));
    // Every preset that publishes builds what it publishes; one that does not
    // would get no line here.
    text.push_str(
        &preset
            .build
            .as_ref()
            .map(|build| format!("build = \"{build}\"\n"))
            .unwrap_or_default(),
    );
    text.push_str("publish = false\n");
    let ecosystems = preset
        .dependabot
        .iter()
        .map(EcosystemName::as_str)
        .collect();
    let _ = writeln!(text, "dependabot = {}", list(ecosystems));
    text
}

/// The folders of the Cargo packages below the root: each can be a component
/// of its own.
fn candidates(tree: &Tree) -> Vec<RelativePath> {
    tree.files()
        .filter(|file| file.file_name() == Some("Cargo.toml") && file.segments().len() > 1)
        .map(|file| {
            let segments = file.segments();
            segments[..segments.len() - 1]
                .iter()
                .fold(RelativePath::root(), |folder, segment| folder.join(segment))
        })
        .collect()
}

/// Whether a file is a workflow: a YAML file directly in `.github/workflows`.
fn workflow(file: &RelativePath) -> bool {
    matches!(
        file.segments(),
        [github, workflows, name]
            if github == ".github"
                && workflows == "workflows"
                && Path::new(name)
                    .extension()
                    .is_some_and(|extension| extension == "yml" || extension == "yaml")
    )
}

/// The files no check of the draft covers, by the check that would cover
/// them, or by none where the register knows no check for them: what phase 0
/// fails on until a check runs for them or an `[[exclude]]` gives a reason.
fn uncovered(analysis: &Analysis) -> Vec<String> {
    let mut by_check: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (node, coverage) in analysis.tree.files() {
        let check = match coverage {
            Coverage::Uncovered(check) => format!("the check {check}"),
            Coverage::Unknown => "no check of the register".to_owned(),
            Coverage::Covered(_) | Coverage::Excluded { .. } => continue,
        };
        by_check
            .entry(check)
            .or_default()
            .push(shown(&node.path.to_string()));
    }
    by_check
        .into_iter()
        .map(|(check, files)| {
            let shown: Vec<&str> = files.iter().take(3).map(String::as_str).collect();
            let more = if files.len() > 3 { ", …" } else { "" };
            format!(
                "{check}, {} file(s): {}{more}",
                files.len(),
                shown.join(", ")
            )
        })
        .collect()
}

/// The report, from what was gathered.
fn render(report: &Report, visibility: Option<Visibility>, reader: Reader) -> String {
    let mut text =
        String::from("nebensound-repo init: the first draft of the switch to the pipeline\n");
    let written = |marked: bool| -> Vec<String> {
        report
            .written
            .iter()
            .filter(|(_, with)| *with == marked)
            .map(|(path, _)| (*path).to_owned())
            .collect()
    };
    let sections: [(&str, Vec<String>); 9] = [
        ("Written complete", written(false)),
        ("Written with markers", written(true)),
        ("Left alone", report.left_alone.clone()),
        ("Not written", report.failed.clone()),
        ("Recognised", report.recognised.clone()),
        (
            // nebensound:allow(todo) the report names the marker init writes
            "Decisions left open, each marked TODO(init) in its file",
            report.markers.clone(),
        ),
        ("Files no check covers yet", report.uncovered.clone()),
        (
            "Minimum files the repository does not hold, since init could not write them",
            report.minimum.clone(),
        ),
        ("Workflows init did not touch", report.workflows.clone()),
    ];
    for (title, lines) in &sections {
        if lines.is_empty() {
            continue;
        }
        let _ = write!(text, "\n{title}:\n");
        for line in lines {
            let _ = writeln!(text, "  {line}");
        }
    }
    if reader == Reader::New {
        return text;
    }
    let mut steps = Vec::new();
    if !report.markers.is_empty() {
        steps.push(
            "Take the decision each marker names, write it in its place and remove the marker. \
             `nebensound-repo check` reports every marker left as unresolved-init-marker."
                .to_owned(),
        );
    }
    if !report.written.is_empty() {
        let paths: Vec<&str> = report.written.iter().map(|(path, _)| *path).collect();
        steps.push(format!(
            "Add what init wrote, since phase 0 reads only the files Git tracks: git add {}",
            paths.join(" ")
        ));
    }
    let given = visibility.map_or_else(String::new, |visibility| {
        format!(" --visibility {visibility}")
    });
    steps.push(format!(
        "Run nebensound-repo check{given} and fix what it finds."
    ));
    if !report.workflows.is_empty() {
        steps.push(
            "Decide for each workflow init did not touch whether the pipeline replaces it; init \
             deletes none."
                .to_owned(),
        );
    }
    steps.push(
        "Open a pull request with the change. nebensound / Declare fails on it while a marker \
         is left."
            .to_owned(),
    );
    text.push_str("\nNext steps:\n");
    for (number, step) in steps.iter().enumerate() {
        let _ = writeln!(text, "  {}. {step}", number + 1);
    }
    let _ = write!(
        text,
        "\nFor the organization owner, on the day the repository switches:\n  \
         - the merge settings of {DOCS}/repository-settings.md#every-repository-of-the-organization\n  \
         - the steps of {DOCS}/organization/README.md#the-day-a-repository-switches\n"
    );
    text
}
