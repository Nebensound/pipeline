//! What an exclusion or an inclusion may name.
//!
//! A concrete path, a type (`*.png`), a name anywhere (`**/LICENSE`) or the
//! start of a file name anywhere (`**/LICENSE-*`). Nothing more: each is
//! recognizable by its first and last characters, so no glob library is needed
//! and no edge cases nobody reads.

use std::fmt;

use serde::{Deserialize, Deserializer, de};
use thiserror::Error;

use crate::names::{Extension, NameError};
use crate::path::{PathError, RelativePath};

/// Why a string could not become a pattern.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum PatternError {
    /// After `*.` came no valid extension.
    #[error("{value:?} names no type: {source}")]
    Type {
        /// The rejected string.
        value: String,
        /// What was wrong with the extension.
        source: NameError,
    },
    /// After `**/` came no plain name and no start of one.
    #[error(
        "{value:?} names nothing after `**/`; exactly one path segment goes there, with no `/` in \
         it, or the start of a file name with a `*` behind it"
    )]
    Name {
        /// The rejected string.
        value: String,
    },
    /// Neither a pattern nor a valid path.
    #[error("{value:?} is neither a pattern nor a path: {source}")]
    Path {
        /// The rejected string.
        value: String,
        /// What was wrong with the path.
        source: PathError,
    },
}

/// A path, or a pattern over paths.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Pattern {
    /// A concrete path. Matches everything below it.
    Path(RelativePath),
    /// A name anywhere, written `**/<name>`.
    ///
    /// It matches **every** segment: a file of that name as well as everything
    /// below a folder of that name. Otherwise the form would be useless for the
    /// case it is written for — `**/node_modules` means the directory, not a
    /// file of the same name.
    Name(String),
    /// The start of a file name anywhere, written `**/<start>*`.
    ///
    /// It matches a file whose name starts this way, goes on, and has no
    /// extension: `**/LICENSE-*` is `LICENSE-MIT`, and neither `LICENSE-`
    /// nor `LICENSE-MIT.md`, since an extension names a kind of file, and a
    /// kind of file has its check. What follows the last dot is no extension
    /// here when it starts with a digit, but the end of a version, as in
    /// `LICENSE-APACHE-2.0`. Unlike a name it matches no folder: what lies
    /// below one is not told by how the folder's name starts.
    Start(String),
    /// A type, written `*.<extension>`.
    Type(Extension),
}

impl Pattern {
    /// Reads a pattern or a path.
    ///
    /// # Errors
    ///
    /// Returns [`PatternError`] when the string is neither.
    pub fn new(value: &str) -> Result<Self, PatternError> {
        if let Some(suffix) = value.strip_prefix("*.") {
            return Extension::new(&format!(".{suffix}"))
                .map(Self::Type)
                .map_err(|source| PatternError::Type {
                    value: value.to_owned(),
                    source,
                });
        }
        if let Some(name) = value.strip_prefix("**/") {
            let start = name.strip_suffix('*');
            if start.unwrap_or(name).is_empty() || name.contains('/') {
                return Err(PatternError::Name {
                    value: value.to_owned(),
                });
            }
            return Ok(start.map_or_else(
                || Self::Name(name.to_owned()),
                |start| Self::Start(start.to_owned()),
            ));
        }
        RelativePath::new(value)
            .map(Self::Path)
            .map_err(|source| PatternError::Path {
                value: value.to_owned(),
                source,
            })
    }

    /// Whether this pattern matches the file.
    #[must_use]
    pub fn matches(&self, file: &RelativePath) -> bool {
        match self {
            Self::Path(path) => path.contains(file),
            Self::Name(name) => file.segments().iter().any(|segment| segment == name),
            Self::Start(start) => file.file_name().is_some_and(|name| {
                name.len() > start.len()
                    && name.starts_with(start.as_str())
                    && Extension::of(name).is_none_or(|extension| {
                        extension.as_str()[1..].starts_with(|first: char| first.is_ascii_digit())
                    })
            }),
            Self::Type(extension) => Extension::of(&file.to_string()).as_ref() == Some(extension),
        }
    }

    /// How specific the pattern is. Greater beats smaller.
    ///
    /// A concrete path beats every pattern, a longer path a shorter one, and a
    /// name beats the start of one, which beats a type: a name names a place in
    /// the tree, its start a few of them, the type a class of files everywhere.
    #[must_use]
    pub fn specificity(&self) -> (u8, usize) {
        match self {
            Self::Path(path) => (3, path.segments().len()),
            Self::Name(_) => (2, 0),
            Self::Start(_) => (1, 0),
            Self::Type(_) => (0, 0),
        }
    }

    /// Whether it is a pattern and not a concrete path: a type, a name or its
    /// start anywhere, or a path with `*` or `?` in a segment, which a reader
    /// takes for a glob whatever this format makes of it. `[` stays a character
    /// of a file name.
    ///
    /// A repository may only use a pattern to add work.
    #[must_use]
    pub fn is_wildcard(&self) -> bool {
        match self {
            Self::Path(path) => path
                .segments()
                .iter()
                .any(|segment| segment.contains(['*', '?'])),
            Self::Name(_) | Self::Start(_) | Self::Type(_) => true,
        }
    }
}

impl fmt::Display for Pattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(path) => write!(f, "{path}"),
            Self::Name(name) => write!(f, "**/{name}"),
            Self::Start(start) => write!(f, "**/{start}*"),
            Self::Type(extension) => write!(f, "*{extension}"),
        }
    }
}

impl<'de> Deserialize<'de> for Pattern {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::new(&raw).map_err(de::Error::custom)
    }
}
