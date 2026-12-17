//! Where a repository departs from the organization's conventions, as far as
//! that can be told for certain: its name, its default branch and the files
//! every repository holds.
//!
//! Each departure is a warning. It stops nothing: a repository is brought in
//! line when it is touched, and the warning says what to bring in line without
//! anyone having to remember the list. What needs judgement (the language of
//! comments and messages, naming, documentation) is not told here.
//!
//! Free of input and output like the rules of the declaration: the name and
//! the default branch are handed in, by the run or read from Git by
//! [`crate::repository`], and the files are the paths Git tracks.
//!
//! Beside the files themselves, the README and `AGENTS.md` are held to one
//! thing they say: that they refer to the organization's coding guidelines
//! ([`references`]).

use serde::Deserialize;

use crate::finding::{Finding, Rule};
use crate::path::RelativePath;

/// The one name that does not have to conform: GitHub requires it for the
/// repository that holds an organization's community health files.
const EXEMPT_NAME: &str = ".github";

/// The default branch of every repository: where every version is given out.
pub const DEFAULT_BRANCH: &str = "main";

/// What is known about a fact of the repository that its declaration does not
/// hold, because GitHub holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told {
    /// Known: handed in by the run, or read from Git.
    Known(String),
    /// Not known, with the sentence that says why. It is not guessed.
    Unknown(String),
}

/// The facts about a repository that GitHub holds and the declaration does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// The repository's name.
    pub name: Told,
    /// Its default branch.
    pub default_branch: Told,
}

/// Whether a repository's name conforms: lowercase letters and digits, in
/// words joined by single hyphens, `^[a-z0-9]+(-[a-z0-9]+)*$`. `.github` is
/// exempt.
#[must_use]
pub fn conforming_name(name: &str) -> bool {
    name == EXEMPT_NAME
        || name.split('-').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

/// The name a repository's name would conform as: lowercase, `_` and `.`
/// become `-`, hyphens that follow each other become one, and a hyphen at
/// either end goes. Words are never split at a change of case: `MyTool`
/// becomes `mytool`, not `my-tool`, since a split would have to guess.
#[must_use]
pub fn suggested_name(name: &str) -> String {
    let mut suggested = String::with_capacity(name.len());
    for character in name.chars().flat_map(char::to_lowercase) {
        let character = match character {
            '_' | '.' => '-',
            other => other,
        };
        if character == '-' && suggested.ends_with('-') {
            continue;
        }
        suggested.push(character);
    }
    suggested.trim_matches('-').to_owned()
}

/// A repository's name as an address of its remote names it: the last
/// segment, without `.git`. [`None`] when nothing is left.
///
/// Every form Git takes for an address ends in the name:
/// `https://github.com/<owner>/<name>.git`, `git@github.com:<owner>/<name>`,
/// a path on disk.
#[must_use]
pub fn name_from_address(address: &str) -> Option<String> {
    let trimmed = address.trim().trim_end_matches(['/', '\\']);
    let last = trimmed.rsplit(['/', ':', '\\']).next().unwrap_or(trimmed);
    let name = last.strip_suffix(".git").unwrap_or(last);
    (!name.is_empty()).then(|| name.to_owned())
}

/// The branch a symbolic `refs/remotes/origin/HEAD` names, from what
/// `git symbolic-ref` prints for it. [`None`] when it names no branch of
/// `origin`.
#[must_use]
pub fn branch_from_head(target: &str) -> Option<String> {
    target
        .trim()
        .strip_prefix("refs/remotes/origin/")
        .filter(|branch| !branch.is_empty())
        .map(ToOwned::to_owned)
}

/// How a minimum file may be named.
#[derive(Debug, Clone, Copy)]
enum Name {
    /// Exactly one of these, letter for letter.
    Exact(&'static [&'static str]),
    /// This word, in any case, alone or followed by an extension:
    /// `README`, `readme.md`, `README.rst`.
    Stem(&'static str),
    /// Anything that starts with one of these, in any case: `LICENSE`,
    /// `LICENSE-MIT`, `COPYING.txt`.
    Prefix(&'static [&'static str]),
}

impl Name {
    fn accepts(self, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        match self {
            Self::Exact(names) => names.contains(&name),
            Self::Stem(stem) => lower == stem || lower.starts_with(&format!("{stem}.")),
            Self::Prefix(prefixes) => prefixes.iter().any(|prefix| lower.starts_with(prefix)),
        }
    }
}

/// A file every repository holds once, at the places and under the names
/// GitHub itself honours for it.
#[derive(Debug, Clone, Copy)]
pub struct Minimum {
    /// What it is, in the message.
    what: &'static str,
    /// Where it belongs when it is written anew: what the message names, and
    /// where `init` writes it.
    pub written: &'static str,
    /// What `init` writes there: the template the tool carries beside the
    /// caller's, with the placeholders [`crate::init`] fills.
    pub template: &'static str,
    /// The folders it counts in; `""` is the root.
    folders: &'static [&'static str],
    /// The names it counts under.
    name: Name,
}

impl Minimum {
    /// The folders it counts in; `""` is the root.
    #[must_use]
    pub fn folders(self) -> &'static [&'static str] {
        self.folders
    }

    /// Whether the file at this path counts as it: in one of its folders,
    /// under one of its names.
    #[must_use]
    pub fn held_by(self, path: &RelativePath) -> bool {
        let text = path.to_string();
        let (folder, name) = text.rsplit_once('/').unwrap_or(("", &text));
        self.folders.contains(&folder) && self.name.accepts(name)
    }
}

/// The README, at the places and under the names GitHub honours for it.
pub const README: Minimum = Minimum {
    what: "README",
    written: "README.md",
    template: include_str!("init/minimum/README.md"),
    folders: &["", ".github", "docs"],
    name: Name::Stem("readme"),
};

/// The rules for those who work in the repository, people and agents alike.
const AGENTS: Minimum = Minimum {
    what: "AGENTS.md",
    written: "AGENTS.md",
    template: include_str!("init/minimum/AGENTS.md"),
    folders: &[""],
    name: Name::Exact(&["AGENTS.md"]),
};

/// The licence, or the proprietary notice, at the root.
pub const LICENCE: Minimum = Minimum {
    what: "licence or proprietary notice",
    written: "LICENSE",
    template: include_str!("init/minimum/LICENSE"),
    folders: &[""],
    name: Name::Prefix(&["license", "licence", "copying", "unlicense"]),
};

/// `CODEOWNERS`, in the folders GitHub reads it from.
pub const CODEOWNERS: Minimum = Minimum {
    what: "CODEOWNERS",
    written: ".github/CODEOWNERS",
    template: include_str!("init/minimum/.github/CODEOWNERS"),
    folders: &["", "docs", ".github"],
    name: Name::Exact(&["CODEOWNERS"]),
};

/// The `.gitignore` at the root.
pub const GITIGNORE: Minimum = Minimum {
    what: ".gitignore",
    written: ".gitignore",
    template: include_str!("init/minimum/.gitignore"),
    folders: &[""],
    name: Name::Exact(&[".gitignore"]),
};

/// The files every repository holds once, each with what `init` writes where
/// it is missing. The Dependabot configuration is one of them too;
/// [`crate::dependabot`] reports it missing, beside a file that departs from
/// what the declaration gives, with one code for both.
pub const MINIMUM_FILES: &[Minimum] = &[
    README,
    LICENCE,
    AGENTS,
    CODEOWNERS,
    GITIGNORE,
    Minimum {
        what: ".editorconfig",
        written: ".editorconfig",
        template: include_str!("init/minimum/.editorconfig"),
        folders: &[""],
        name: Name::Exact(&[".editorconfig"]),
    },
];

/// Every departure from the conventions, as warnings: the name, the default
/// branch, then each minimum file the repository does not hold, at the path
/// where it belongs. A fact that is not known is not checked; [`notes`] says
/// so.
#[must_use]
pub fn findings<'a>(
    identity: &Identity,
    files: impl IntoIterator<Item = &'a RelativePath>,
) -> Vec<Finding> {
    let mut found = Vec::new();
    if let Told::Known(name) = &identity.name
        && !conforming_name(name)
    {
        // The suggestion conforms only when the name keeps to GitHub's own
        // alphabet. A name read from a local path can hold anything, and a
        // suggestion that does not conform itself is left out.
        let suggested = suggested_name(name);
        let suggestion = if conforming_name(&suggested) {
            format!("; {suggested} would conform")
        } else {
            String::new()
        };
        found.push(Finding::warning(
            Rule::NonconformingName,
            format!(
                "the repository is named {name}, and a name is lowercase letters and digits \
                 joined by single hyphens{suggestion}"
            ),
        ));
    }
    if let Told::Known(branch) = &identity.default_branch
        && branch != DEFAULT_BRANCH
    {
        found.push(Finding::warning(
            Rule::NonconformingDefaultBranch,
            format!(
                "the default branch is {branch}, and every repository's is {DEFAULT_BRANCH}: \
                 the pipeline gives every version out on {DEFAULT_BRANCH}"
            ),
        ));
    }
    for minimum in missing(files) {
        let path = minimum
            .written
            .split('/')
            .fold(RelativePath::root(), |path, segment| path.join(segment));
        found.push(
            Finding::warning(
                Rule::MissingMinimumFile,
                format!(
                    "the repository holds no {}, which every repository holds; write it at {}",
                    minimum.what, minimum.written
                ),
            )
            .at(path),
        );
    }
    found
}

/// The minimum files none of these files counts as, in the order of
/// [`MINIMUM_FILES`]: what [`findings`] reports as `missing-minimum-file`.
#[must_use]
pub fn missing<'a>(files: impl IntoIterator<Item = &'a RelativePath>) -> Vec<Minimum> {
    let files: Vec<&RelativePath> = files.into_iter().collect();
    MINIMUM_FILES
        .iter()
        .filter(|minimum| !files.iter().any(|path| minimum.held_by(path)))
        .copied()
        .collect()
}

/// One line for each fact that is not known and so not checked.
#[must_use]
pub fn notes(identity: &Identity) -> Vec<String> {
    let mut lines = Vec::new();
    if let Told::Unknown(why) = &identity.name {
        lines.push(format!("The repository's name is not checked: {why}."));
    }
    if let Told::Unknown(why) = &identity.default_branch {
        lines.push(format!("The default branch is not checked: {why}."));
    }
    lines
}

/// The organization's coding guidelines, as the defaults hold them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guidelines {
    /// The addresses a reference may lead to: the guidelines' repository and
    /// any other place they are published. The first is the one a finding
    /// names.
    pub addresses: Vec<String>,
}

/// The folders a README counts in, in the order GitHub shows the first it
/// finds: the one that counts is the first of them that holds one.
const README_ORDER: &[&str] = &[".github", "", "docs"];

/// A warning at the README and at `AGENTS.md` for each that is there and
/// does not refer to the coding guidelines ([`refers`]). A missing file is the
/// matter of [`findings`]. The README that counts is the first GitHub shows,
/// from `.github/`, the root, then `docs/`. A repository whose own address,
/// the address of `origin`, is one of the guidelines' gets none, and neither
/// does any repository where the defaults name no address.
#[must_use]
pub fn references<'a>(
    guidelines: &Guidelines,
    own: Option<&str>,
    files: impl IntoIterator<Item = &'a RelativePath>,
    read: &dyn Fn(&RelativePath) -> Result<String, String>,
) -> Vec<Finding> {
    let Some(first) = guidelines.addresses.first() else {
        return Vec::new();
    };
    if own.is_some_and(|own| {
        guidelines
            .addresses
            .iter()
            .any(|address| located(address) == located(own))
    }) {
        return Vec::new();
    }
    let files: Vec<&RelativePath> = files.into_iter().collect();
    let readme = README_ORDER.iter().find_map(|wanted| {
        files
            .iter()
            .copied()
            .find(|path| README.held_by(path) && folder(path) == *wanted)
    });
    let agents = files.iter().copied().find(|path| AGENTS.held_by(path));
    readme
        .into_iter()
        .chain(agents)
        .filter(|path| {
            !read(path).is_ok_and(|text| {
                guidelines
                    .addresses
                    .iter()
                    .any(|address| refers(&text, address))
            })
        })
        .map(|path| {
            Finding::warning(
                Rule::MissingGuidelinesReference,
                format!(
                    "the file does not refer to the organization's coding guidelines; link to \
                     {first}, so that the general rules are one link away"
                ),
            )
            .at(path.clone())
        })
        .collect()
}

/// The folder of a path, `""` at the root.
fn folder(path: &RelativePath) -> String {
    let text = path.to_string();
    text.rsplit_once('/')
        .map_or_else(String::new, |(folder, _)| folder.to_owned())
}

/// Whether a text refers to an address where a reader can follow it: outside
/// an HTML comment (`<!-- … -->`, which runs to the end of the text when it is
/// not closed), the text holds the address, in any letter case, as an address
/// of its own that ends there or goes on below it. It is an address of its
/// own when the text starts with it or the character before it neither
/// continues a name nor joins it to another address as its path, query or
/// fragment (`/ = . : ? & # % + @ ~`), so it is no parameter or path of
/// something else. It ends there or goes on below it when the character
/// after it is none, or none that continues the last segment of a name: any
/// character but a letter, a digit, `-` and `_`, and a `.` only when such a
/// character does not follow it. So `…/coding-guidelines`,
/// `…/coding-guidelines/blob/…`, `…/coding-guidelines#rules` and
/// `…/coding-guidelines.)` count, and `…/coding-guidelines-old` and
/// `…/coding-guidelines.io` do not. The text is not parsed as Markdown:
/// GitHub turns an address written out into a link as well, and an address
/// in a code span or a code block counts too.
#[must_use]
pub fn refers(text: &str, address: &str) -> bool {
    let text = uncommented(&text.to_ascii_lowercase());
    let address = address.trim_end_matches('/').to_ascii_lowercase();
    text.match_indices(&address).any(|(at, _)| {
        let starts = text[..at]
            .chars()
            .next_back()
            .is_none_or(|before| !(continues(before) || JOINING.contains(before)));
        let mut after = text[at + address.len()..].chars();
        let ends = match after.next() {
            Some('.') => after.next().is_none_or(|next| !continues(next)),
            next => next.is_none_or(|next| !continues(next)),
        };
        starts && ends
    })
}

/// The characters that join what follows them to an address before them, as
/// its path, its query or its fragment.
const JOINING: &str = "/=.:?&#%+@~";

/// Whether a character continues the last segment of a name.
fn continues(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '-' || character == '_'
}

/// A text without its HTML comments, each replaced by a space; a comment that
/// is not closed runs to the end of the text, as in HTML.
fn uncommented(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, comment)) = rest.split_once("<!--") {
        kept.push_str(before);
        kept.push(' ');
        rest = comment.split_once("-->").map_or("", |(_, after)| after);
    }
    kept.push_str(rest);
    kept
}

/// An address of a repository, as it is compared: without its scheme, its
/// user, a trailing `/` and `.git`, in lowercase, with the `:` of an address
/// for SSH as a `/`. So `https://github.com/Owner/Name` and
/// `git@github.com:owner/name.git` are the same.
#[must_use]
pub fn located(address: &str) -> String {
    let address = address.trim().trim_end_matches('/');
    let address = address.strip_suffix(".git").unwrap_or(address);
    let address = address.split_once("://").map_or(address, |(_, rest)| rest);
    let address = address.split_once('@').map_or(address, |(_, rest)| rest);
    address.replacen(':', "/", 1).to_ascii_lowercase()
}
