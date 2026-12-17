//! The answers `init` takes: what a person decides and `init` cannot tell
//! from the repository.
//!
//! Every answer has one parser here, which both an argument of the call and
//! an answer on a terminal go through, so that both write the same files.
//! What an answer is checked against in the repository, `init` checks
//! ([`super::Survey::refusals`]); the questions themselves are asked in
//! [`super::ask`].

use std::fmt;

use crate::model::Audience;
use crate::names::{ComponentName, PresetName};
use crate::path::RelativePath;
use crate::report::shown;

/// One answer: not given, given as "leave it open", or given.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Answer<T> {
    /// Neither an argument nor a question gave it. On a terminal it is asked.
    #[default]
    Unasked,
    /// Given empty, or as `open`: the marker stays.
    Open,
    /// Given.
    Is(T),
}

impl<T> Answer<T> {
    /// The value, where one was given.
    #[must_use]
    pub fn given(&self) -> Option<&T> {
        match self {
            Self::Is(value) => Some(value),
            Self::Unasked | Self::Open => None,
        }
    }

    /// Whether the call or a question gave it, empty or not.
    #[must_use]
    pub fn answered(&self) -> bool {
        !matches!(self, Self::Unasked)
    }
}

impl Answer<Vec<Owner>> {
    /// The owners of `--owner` given several times, as one answer: the owners
    /// of all, open where each was given empty, and not given where none was.
    #[must_use]
    pub fn joined(parts: Vec<Self>) -> Self {
        parts
            .into_iter()
            .fold(Self::Unasked, |joined, part| match (joined, part) {
                (Self::Is(mut owners), Self::Is(more)) => {
                    owners.extend(more);
                    Self::Is(owners)
                }
                (Self::Is(owners), _) | (_, Self::Is(owners)) => Self::Is(owners),
                (Self::Open, _) | (_, Self::Open) => Self::Open,
                (Self::Unasked, Self::Unasked) => Self::Unasked,
            })
    }
}

/// The text of a licence `init` writes into `LICENSE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Licence {
    /// The European Union Public Licence 1.2, the text of this repository's
    /// own `LICENSE`.
    Eupl,
    /// The proprietary notice of the organization's private repositories.
    Proprietary,
}

impl Licence {
    /// The name the argument and the question take.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Eupl => "eupl-1.2",
            Self::Proprietary => "proprietary",
        }
    }

    /// The text written into `LICENSE`.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Eupl => include_str!("../../LICENSE"),
            Self::Proprietary => include_str!("proprietary/LICENSE"),
        }
    }

    /// The licence a repository for this audience gets when the question is
    /// answered empty: the EUPL for the public, the notice for the others.
    #[must_use]
    pub fn default_for(audience: Audience) -> Self {
        match audience {
            Audience::Public => Self::Eupl,
            Audience::Internal | Audience::Customer => Self::Proprietary,
        }
    }
}

impl fmt::Display for Licence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What the repository is for: one line of text, as the person wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Purpose(String);

impl Purpose {
    /// The line as Markdown that reads as exactly this text: every ASCII
    /// punctuation character escaped with a backslash. Markdown takes such a
    /// character for itself alone, so the line can start no heading, list or
    /// quote, hold no link, emphasis, code or HTML, and form no bare address.
    /// Neither can it form the marker of an open task or an allowance for
    /// one, which need a `(` or a `:` behind the word. Prettier keeps every
    /// escape as it stands.
    #[must_use]
    pub fn markdown(&self) -> String {
        let mut text = String::with_capacity(self.0.len());
        for character in self.0.chars() {
            if character.is_ascii_punctuation() {
                text.push('\\');
            }
            text.push(character);
        }
        text
    }
}

impl fmt::Display for Purpose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Who owns the repository's files: `@user` or `@organization/team`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner(String);

impl fmt::Display for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A package `init` declares as a component, named after its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    /// Where the package lies.
    pub path: RelativePath,
    /// The name of its folder, the component's name.
    pub name: ComponentName,
}

/// Every answer `init` takes. The default answers nothing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Answers {
    /// For whom the repository is meant.
    pub audience: Answer<Audience>,
    /// What the repository is for, in the README.
    pub purpose: Answer<Purpose>,
    /// Who owns `*` in `CODEOWNERS`.
    pub owners: Answer<Vec<Owner>>,
    /// What `LICENSE` holds.
    pub licence: Answer<Licence>,
    /// Which of the presets that fit is written.
    pub preset: Answer<PresetName>,
    /// Whether the preset written publishes where it publishes by default.
    pub publish: Answer<bool>,
    /// Which of the packages found are components.
    pub components: Answer<Vec<Component>>,
}

/// How an answer that does not read is refused: what was wrong, said to the
/// person who gave it.
pub type Refusal = String;

/// The audience: `public`, `internal` or `customer`; empty leaves it open.
///
/// # Errors
///
/// Returns why any other text is no audience.
pub fn audience(text: &str) -> Result<Answer<Audience>, Refusal> {
    match text.trim() {
        "" => Ok(Answer::Open),
        "public" => Ok(Answer::Is(Audience::Public)),
        "internal" => Ok(Answer::Is(Audience::Internal)),
        "customer" => Ok(Answer::Is(Audience::Customer)),
        other => Err(format!(
            "{} is no audience: write public, internal or customer",
            quoted(other)
        )),
    }
}

/// What the repository is for: one line; empty leaves it open.
///
/// # Errors
///
/// Returns why a text of more than one line, or one with another control
/// character such as a tab, is no purpose.
pub fn purpose(text: &str) -> Result<Answer<Purpose>, Refusal> {
    let line = text.trim();
    if line.contains(['\n', '\r']) {
        return Err("the purpose is one line, and this holds a line break".to_owned());
    }
    if line.chars().any(char::is_control) {
        return Err(format!(
            "the purpose is a line of text, and {} holds a control character",
            quoted(line)
        ));
    }
    if line.is_empty() {
        Ok(Answer::Open)
    } else {
        Ok(Answer::Is(Purpose(line.to_owned())))
    }
}

/// The owners, separated by white space, each `@user` or
/// `@organization/team`; empty leaves them open.
///
/// # Errors
///
/// Returns why the first that is neither is no owner.
pub fn owners(text: &str) -> Result<Answer<Vec<Owner>>, Refusal> {
    let owners = text
        .split_whitespace()
        .map(owner)
        .collect::<Result<Vec<Owner>, Refusal>>()?;
    if owners.is_empty() {
        Ok(Answer::Open)
    } else {
        Ok(Answer::Is(owners))
    }
}

/// One owner: `@user` or `@organization/team`, as GitHub names accounts and
/// teams.
fn owner(text: &str) -> Result<Owner, Refusal> {
    let account = |name: &str| {
        (1..=39).contains(&name.len())
            && name
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
            && !name.starts_with('-')
            && !name.ends_with('-')
            && !name.contains("--")
    };
    let team = |name: &str| {
        name.starts_with(|character: char| character.is_ascii_alphanumeric())
            && name.chars().all(|character| {
                character.is_ascii_alphanumeric() || character == '-' || character == '_'
            })
    };
    let fits = text
        .strip_prefix('@')
        .is_some_and(|name| match name.split_once('/') {
            Some((organization, slug)) => account(organization) && team(slug),
            None => account(name),
        });
    if fits {
        Ok(Owner(text.to_owned()))
    } else {
        Err(format!(
            "{} is no owner: write @user or @organization/team",
            quoted(text)
        ))
    }
}

/// The licence: `eupl-1.2` or `proprietary`; `open` or empty leaves it
/// open.
///
/// # Errors
///
/// Returns why any other text is no licence.
pub fn licence(text: &str) -> Result<Answer<Licence>, Refusal> {
    match text.trim() {
        "" | "open" => Ok(Answer::Open),
        "eupl-1.2" => Ok(Answer::Is(Licence::Eupl)),
        "proprietary" => Ok(Answer::Is(Licence::Proprietary)),
        other => Err(format!(
            "{} is no licence init writes: write eupl-1.2, proprietary or open",
            quoted(other)
        )),
    }
}

/// The name of a preset; empty leaves it open.
///
/// # Errors
///
/// Returns why the text can be no preset's name.
pub fn preset(text: &str) -> Result<Answer<PresetName>, Refusal> {
    match text.trim() {
        "" => Ok(Answer::Open),
        name => PresetName::new(name)
            .map(Answer::Is)
            .map_err(|error| error.to_string()),
    }
}

/// Whether to publish: `yes` or `no`, or `y` or `n`; empty leaves it open.
///
/// # Errors
///
/// Returns why any other text is no yes or no.
pub fn publish(text: &str) -> Result<Answer<bool>, Refusal> {
    match text.trim().to_ascii_lowercase().as_str() {
        "" => Ok(Answer::Open),
        "yes" | "y" => Ok(Answer::Is(true)),
        "no" | "n" => Ok(Answer::Is(false)),
        other => Err(format!("{} is no yes or no", quoted(other))),
    }
}

/// The packages that are components, their paths separated by white space,
/// or `none`; empty leaves them open.
///
/// # Errors
///
/// Returns why the first path can name no component.
pub fn components(text: &str) -> Result<Answer<Vec<Component>>, Refusal> {
    match text.trim() {
        "" => Ok(Answer::Open),
        "none" => Ok(Answer::Is(Vec::new())),
        paths => paths
            .split_whitespace()
            .map(component)
            .collect::<Result<Vec<Component>, Refusal>>()
            .map(Answer::Is),
    }
}

/// One package that is a component: the path of its folder, whose name the
/// component takes.
///
/// # Errors
///
/// Returns why the path names no folder in the repository, or why its name
/// can be no component's.
pub fn component(text: &str) -> Result<Component, Refusal> {
    let path = RelativePath::new(text.trim()).map_err(|error| error.to_string())?;
    let Some(folder) = path.file_name() else {
        return Err("the repository itself is no component of it".to_owned());
    };
    let name = ComponentName::new(folder).map_err(|error| {
        format!(
            "a component is named after its folder, and {} cannot be its name: {error}",
            quoted(folder)
        )
    })?;
    Ok(Component { path, name })
}

/// Text a person gave, as an answer quotes it back.
fn quoted(text: &str) -> String {
    format!("\"{}\"", shown(text))
}
