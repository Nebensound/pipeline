//! The schema a YAML or a JSON file names, and how the YAML check and the JSON
//! check hold the file against it: one resolver for both.
//!
//! A file names its schema the way an editor reads it: a YAML file by the
//! comment `# yaml-language-server: $schema=<reference>` among the comment
//! lines before its first key or document marker ([`yaml_reference`]), a JSON
//! file by a string `$schema` at its top level. A reference resolves without
//! the network, never with it, and a `$ref` inside a schema the same way:
//!
//! - a relative path to the file at that path, seen from the file that names
//!   it; one that leaves the repository, through `..` or a link, is a finding
//!   and is not read;
//! - a URL to the `.json` file of the repository whose top-level `$id` it is
//!   ([`Schemas`]), or to the meta-schema of a JSON Schema draft, which the
//!   tool carries: a file that names one is a schema and is held against its
//!   draft.
//!
//! A schema file that is missing, unreadable or no usable JSON Schema is a
//! finding, and so is a `$ref` that resolves to nothing. A URL the file names
//! itself and nothing resolves is not fetched: the file gets a warning that it
//! was not held against that schema, and no other finding.
//!
//! The validator gets every document from the tool's resolver alone:
//! `jsonschema` is built without the features that fetch over HTTP or read a
//! file itself.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use jsonc_parser::ast;
use jsonc_parser::common::Ranged as _;
use jsonschema::error::ValidationErrorKind;
use jsonschema::{Draft, PatternOptions, Retrieve, Uri, ValidationError};
use serde_json::{Value, json};

use super::yaml::json_path;
use super::{BOM, Finding, Session, has_extension};
use crate::Register;

/// How many steps of backtracking the pattern engine takes for one match
/// before it gives up. A match it gives up on is a finding that names the
/// pattern, not a run that hangs. It is the engine's own default, set here so
/// that the tool decides it.
pub const BACKTRACK_LIMIT: usize = 1_000_000;

/// The prefix of the comment by which a YAML file names its schema, after the
/// `#` and the white space behind it.
const YAML_COMMENT: &str = "yaml-language-server:";

/// One document of a file: its value, and where each value of it starts, by
/// its JSON path, as line and column from 1.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Document {
    /// The value, as the validator reads it.
    pub value: Value,
    /// Where each value starts, by its JSON path, as [`json_path`] writes it.
    pub places: BTreeMap<String, (usize, usize)>,
}

/// What a file's schema makes of it.
#[derive(Debug, PartialEq)]
pub enum Held {
    /// It was held against the schema: what it breaks, empty when nothing.
    Findings(Vec<Finding>),
    /// It names a URL nothing resolves, so it was not held against anything:
    /// the warning that says so.
    NotHeld(String),
}

/// Why a reference resolves to no document.
enum Missing {
    /// It is a URL that no schema file of the repository carries as its
    /// `$id`.
    Unknown,
    /// It points at something that cannot be read as a schema, or that the
    /// tool does not read: a finding.
    Problem(String),
}

/// The schema files of a repository by their `$id`, and how a reference
/// resolves among them and the repository's files.
pub struct Schemas {
    /// The repository root, an absolute path without links.
    root: PathBuf,
    /// The repository root as a `file:` URI, ending in `/`.
    base: String,
    /// Each top-level `$id` of a `.json` file, with every file that carries
    /// it and what the file holds.
    by_id: BTreeMap<String, Vec<(String, Value)>>,
}

impl Schemas {
    /// The `.json` files among `files`, paths from `root`, an absolute path
    /// without links, by the `$id` at their top level. A file that cannot be
    /// read or is no JSON is no schema source; the JSON check names it.
    #[must_use]
    pub fn collect<'f>(root: &Path, files: impl IntoIterator<Item = &'f str>) -> Self {
        let mut by_id: BTreeMap<String, Vec<(String, Value)>> = BTreeMap::new();
        for file in files.into_iter().filter(|file| has_extension(file, "json")) {
            let found = fs::read(root.join(file))
                .ok()
                .and_then(|bytes| {
                    let bytes = bytes.strip_prefix(BOM.as_bytes()).unwrap_or(&bytes);
                    serde_json::from_slice::<Value>(bytes).ok()
                })
                .and_then(|value| Some((identifier(&value)?, value)));
            if let Some((id, value)) = found {
                by_id.entry(id).or_default().push((file.to_owned(), value));
            }
        }
        Self {
            root: root.to_path_buf(),
            base: format!("{}/", uri_of(root)),
            by_id,
        }
    }

    /// How many `$id`s the files carry.
    #[must_use]
    pub fn ids(&self) -> usize {
        self.by_id.len()
    }

    /// The finding that `file` carries a `$id` another file carries as well:
    /// a schema is found by its `$id`, so neither is.
    #[must_use]
    pub fn shared(&self, file: &str) -> Option<Finding> {
        self.by_id
            .iter()
            .find(|(_, holders)| holders.len() > 1 && holders.iter().any(|(at, _)| at == file))
            .map(|(id, holders)| Finding {
                position: None,
                message: format!(
                    "its `$id` {id} is the `$id` of {} as well: a schema is found by its `$id`, \
                     so no two files carry the same",
                    holders
                        .iter()
                        .map(|(at, _)| at.as_str())
                        .filter(|at| *at != file)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            })
    }

    /// `documents` of `file`, a path from the root, against the schema
    /// `reference` names.
    #[must_use]
    pub fn hold(self: &Arc<Self>, file: &str, reference: &str, documents: &[Document]) -> Held {
        let one = |message: String| {
            Held::Findings(vec![Finding {
                position: None,
                message,
            }])
        };
        let named = format!("{}{}", self.base, encoded(file));
        let uri = jsonschema::uri::from_str(&named)
            .and_then(|named| jsonschema::uri::resolve_against(&named.borrow(), reference));
        let uri = match uri {
            Ok(uri) => uri,
            Err(error) => {
                return one(format!(
                    "the schema it names, {reference}, is no reference: {error}"
                ));
            }
        };
        if uri
            .fragment()
            .is_some_and(|fragment| !fragment.as_str().is_empty())
        {
            return one(format!(
                "the schema it names, {reference}, is a part of a schema file: a file names a \
                 whole schema file"
            ));
        }
        let address = whole(uri.as_str());
        // A draft's meta-schema is one the validator carries itself; the
        // reference to it stands in a schema of its own, whose base is the
        // file, so that it does not point at itself.
        let (schema, base) = if Draft::from_schema_uri(address) == Draft::Unknown {
            match self.find(address) {
                Ok(schema) => (schema, address),
                Err(Missing::Unknown) => {
                    return Held::NotHeld(format!(
                        "not held against its schema {reference}: no file of the repository \
                         carries it as its `$id`, and the tool fetches nothing; a copy of the \
                         schema in the repository, a `.json` file with the `$id` {address}, \
                         holds the file against it"
                    ));
                }
                Err(Missing::Problem(message)) => return one(message),
            }
        } else {
            (json!({ "$ref": address }), named.as_str())
        };
        let validator = jsonschema::options()
            .with_retriever(Resolver(Arc::clone(self)))
            .with_base_uri(base)
            .with_pattern_options(PatternOptions::fancy_regex().backtrack_limit(BACKTRACK_LIMIT))
            .build(&schema);
        let validator = match validator {
            Ok(validator) => validator,
            Err(error) => {
                return one(format!(
                    "the schema {} cannot be used: {}",
                    self.shown(address),
                    self.shown(&error.to_string())
                ));
            }
        };
        let several = documents.len() > 1;
        let mut found = Vec::new();
        for (index, document) in documents.iter().enumerate() {
            for error in validator.iter_errors(&document.value) {
                let path = json_path(error.instance_path());
                let message = match error.kind() {
                    ValidationErrorKind::BacktrackLimitExceeded { .. } => {
                        Self::undecided(&error, &schema)
                    }
                    _ => error.to_string(),
                };
                let which = if several {
                    format!("document {}, ", index + 1)
                } else {
                    String::new()
                };
                found.push(Finding {
                    position: document.places.get(&path).copied(),
                    message: format!("{which}{path}: {message}"),
                });
            }
        }
        Held::Findings(found)
    }

    /// What a pattern the engine gave up on is a finding of: the pattern,
    /// where the schema holds it in its own document, and the way to it
    /// from the schema the file names.
    fn undecided(error: &ValidationError<'_>, schema: &Value) -> String {
        let pattern = schema
            .pointer(error.schema_path().as_str())
            .and_then(Value::as_str)
            .map(|pattern| format!("the pattern {pattern}"));
        format!(
            "{} at {} of its schema is not decided: the pattern engine gave up after \
             {BACKTRACK_LIMIT} steps of backtracking",
            pattern.unwrap_or_else(|| "a pattern".to_owned()),
            error.evaluation_path()
        )
    }

    /// The document an address without a fragment names: the schema file
    /// that carries it as its `$id`, or the file it points at in the
    /// repository.
    fn find(&self, address: &str) -> Result<Value, Missing> {
        if let Some(holders) = self.by_id.get(address) {
            return match holders.as_slice() {
                [(_, value)] => Ok(value.clone()),
                _ => Err(Missing::Problem(format!(
                    "the `$id` {address} is carried by more than one file, {}: a schema is found \
                     by its `$id`, so none of them is",
                    holders
                        .iter()
                        .map(|(at, _)| at.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))),
            };
        }
        if let Some(path) = address.strip_prefix(&self.base) {
            return self.read(&decoded(path));
        }
        if address.starts_with("file:") {
            return Err(Missing::Problem(format!(
                "the schema {address} lies outside the repository and is not read"
            )));
        }
        Err(Missing::Unknown)
    }

    /// The schema file at `path`, from the root.
    fn read(&self, path: &str) -> Result<Value, Missing> {
        let problem = |what: String| Missing::Problem(format!("the schema file {path} {what}"));
        let real = fs::canonicalize(self.root.join(path))
            .map_err(|error| problem(format!("cannot be found: {error}")))?;
        if !real.starts_with(&self.root) {
            return Err(problem(
                "leads out of the repository through a link and is not read".to_owned(),
            ));
        }
        let bytes = fs::read(&real).map_err(|error| problem(format!("cannot be read: {error}")))?;
        let bytes = bytes.strip_prefix(BOM.as_bytes()).unwrap_or(&bytes);
        serde_json::from_slice(bytes).map_err(|error| problem(format!("is no JSON: {error}")))
    }

    /// A message or an address with the repository root left out, so that a
    /// file of the repository reads as its path from the root.
    fn shown(&self, text: &str) -> String {
        text.replace(&self.base, "")
    }
}

/// What hands the validator every document it does not hold: [`Schemas`],
/// and nothing else. It sends no request and reads no file outside the
/// repository.
struct Resolver(Arc<Schemas>);

impl Retrieve for Resolver {
    fn retrieve(
        &self,
        uri: &Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        let address = whole(uri.as_str());
        self.0.find(address).map_err(|missing| {
            match missing {
                Missing::Unknown => format!(
                    "no file of the repository carries {address} as its `$id`, and the tool \
                     fetches nothing"
                ),
                Missing::Problem(message) => message,
            }
            .into()
        })
    }
}

/// The `$id` at the top level of a value, as an address without a fragment.
fn identifier(value: &Value) -> Option<String> {
    let id = value.get("$id")?.as_str()?;
    let uri = jsonschema::uri::from_str(id).ok()?;
    Some(whole(uri.as_str()).to_owned())
}

/// An address without its fragment.
fn whole(address: &str) -> &str {
    address.split('#').next().unwrap_or_default()
}

/// A path as a `file:` URI: each part of it percent-encoded.
fn uri_of(path: &Path) -> String {
    let mut uri = "file://".to_owned();
    for part in path
        .components()
        .filter(|part| !matches!(part, std::path::Component::RootDir))
    {
        uri.push('/');
        uri.push_str(&encoded(&part.as_os_str().to_string_lossy()));
    }
    uri
}

/// Text as the path of a URI: every byte but an unreserved character and `/`
/// percent-encoded.
fn encoded(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

/// Percent-encoded text as it reads.
fn decoded(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        let escaped = tail
            .get(..2)
            .and_then(|hex| u8::from_str_radix(&String::from_utf8_lossy(hex), 16).ok());
        if let (b'%', Some(byte)) = (first, escaped) {
            bytes.push(byte);
            rest = &tail[2..];
        } else {
            bytes.push(first);
            rest = tail;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The reference a YAML file names its schema by: the comment
/// `# yaml-language-server: $schema=<reference>` among the comment lines
/// before its first key or document marker. [`None`] when it names none.
#[must_use]
pub fn yaml_reference(text: &str) -> Option<&str> {
    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        let comment = line.strip_prefix('#')?;
        if let Some(reference) = comment
            .trim_start()
            .strip_prefix(YAML_COMMENT)
            .and_then(|rest| rest.trim_start().strip_prefix("$schema="))
        {
            return Some(reference.trim());
        }
    }
    None
}

/// A JSON or a JSONC file that parses, as one [`Document`]: the value and
/// where each value of it starts.
#[must_use]
pub fn json_document(text: &str) -> Document {
    let mut places = BTreeMap::new();
    let value = jsonc_parser::parse_to_ast(
        text,
        &jsonc_parser::CollectOptions::default(),
        &super::json::JSONC,
    )
    .ok()
    .and_then(|parsed| parsed.value)
    .map_or(Value::Null, |node| {
        walk(&node, "$".to_owned(), text, &mut places)
    });
    Document { value, places }
}

/// A node of the syntax tree as the value it stands for, with the place of
/// every value in it written into `places`.
fn walk(
    node: &ast::Value<'_>,
    path: String,
    text: &str,
    places: &mut BTreeMap<String, (usize, usize)>,
) -> Value {
    let value = match node {
        ast::Value::Object(object) => Value::Object(
            object
                .properties
                .iter()
                .map(|property| {
                    let name = property.name.as_str();
                    let value = walk(&property.value, format!("{path}.{name}"), text, places);
                    (name.to_owned(), value)
                })
                .collect(),
        ),
        ast::Value::Array(array) => Value::Array(
            array
                .elements
                .iter()
                .enumerate()
                .map(|(index, item)| walk(item, format!("{path}[{index}]"), text, places))
                .collect(),
        ),
        ast::Value::StringLit(string) => Value::String(string.value.to_string()),
        ast::Value::NumberLit(number) => number.value.parse().map_or(Value::Null, Value::Number),
        ast::Value::BooleanLit(flag) => Value::Bool(flag.value),
        ast::Value::NullKeyword(_) => Value::Null,
    };
    places.insert(path, place(text, node.range().start));
    value
}

/// The line and the column, both from 1, of a byte offset into `text`.
fn place(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset];
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    (
        before.matches('\n').count() + 1,
        before[start..].chars().count() + 1,
    )
}

/// Whether a file is one of a linter's configuration as the register names
/// them, read by its reader: its `$schema` is passed over.
#[must_use]
pub fn is_configuration(register: &Register, file: &str) -> bool {
    register
        .program
        .values()
        .flat_map(|program| {
            program
                .configuration
                .iter()
                .chain(&program.configuration_not_read)
        })
        .any(|name| file == name || file.ends_with(&format!("/{name}")))
}

/// The schema files of the repository the check runs in, collected once for
/// the run: the `.json` files no `[[exclude]]` entry takes out.
pub(super) fn collect(session: &mut Session<'_, '_, '_>) -> Arc<Schemas> {
    let kept: Vec<String> = session
        .context
        .packages
        .kept
        .iter()
        .map(ToString::to_string)
        .collect();
    let schemas = Schemas::collect(session.context.root, kept.iter().map(String::as_str));
    session.log.line(&format!(
        "{} `$id`(s) of schema files in the repository.",
        schemas.ids()
    ));
    Arc::new(schemas)
}

/// Holds `documents` of `file` against the schema `reference` names and
/// writes what that found: whether it passed. A file that was not held gets
/// its warning and passes.
pub(super) fn report(
    session: &mut Session<'_, '_, '_>,
    schemas: &Arc<Schemas>,
    file: &str,
    reference: &str,
    documents: &[Document],
) -> bool {
    match schemas.hold(file, reference, documents) {
        Held::Findings(found) => {
            session.log.line(&format!(
                "{file} against its schema {reference}: {} finding(s).",
                found.len()
            ));
            for finding in &found {
                session.finding(file, finding);
            }
            found.is_empty()
        }
        Held::NotHeld(warning) => {
            session.log.warning(Some(file), None, &warning);
            true
        }
    }
}
