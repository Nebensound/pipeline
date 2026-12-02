//! The schema a YAML or a JSON file names, and how the YAML check and the JSON
//! check hold the file against it: one resolver for both.
//!
//! A file names its schema the way an editor reads it: a YAML file by the
//! comment `# yaml-language-server: $schema=<reference>` among the comment
//! lines before its first key, past a document marker and directives
//! ([`yaml_reference`]), a JSON file by a string `$schema` at its top level. A
//! reference resolves without the network, never with it, and a `$ref` inside
//! a schema the same way, seen from the schema file it stands in:
//!
//! - a relative path to the file at that path, seen from the file that names
//!   it. One that leaves the repository, in whatever spelling, is a finding,
//!   decided from the path alone before the file system is asked anything; a
//!   path that is no file Git tracks is a finding, and so is one that is a
//!   link or goes through one: links are not followed. A `file:` address is
//!   such a path;
//! - a URL to the `.json` file of the repository whose top-level `$id` it is
//!   ([`Schemas`]), or to the meta-schema of a JSON Schema draft, which the
//!   tool carries: a file that names one is a schema and is held against its
//!   draft. An `[[exclude]]` entry takes a file out of being checked, not out
//!   of being read, so an excluded file is a schema all the same.
//!
//! A file that is itself a link, or lies behind one, is not held. A schema
//! many files name is prepared once per run of a check. A number is carried
//! as [`carried`] carries it, and the place of a value is found by its JSON
//! Pointer.
//!
//! A schema file that is missing, unreadable or no usable JSON Schema is a
//! finding, and so is a `$ref` that resolves to nothing. A URL the file names
//! itself and nothing resolves is not fetched: the file gets a warning that it
//! was not held against that schema, and no other finding.
//!
//! A `[[schema]]` entry of the declaration assigns a schema file to a file or
//! a folder ([`assigned`]): every file it covers is held against that schema
//! as well, the same way ([`Schemas::hold_assigned`]), and each finding
//! names the schema it comes from. A schema the file names that is one the
//! declaration assigns, by its path or by its `$id`, is held once.
//!
//! The validator gets every document from the tool's resolver alone:
//! `jsonschema` is built without the features that fetch over HTTP or read a
//! file itself.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use jsonc_parser::ast;
use jsonc_parser::common::Ranged as _;
use jsonschema::error::ValidationErrorKind;
use jsonschema::{
    Draft, PatternOptions, Retrieve, Uri, ValidationError, ValidationOptions, Validator,
};
use serde_json::{Value, json};

use super::yaml::json_path;
use super::{BOM, Finding, Session, has_extension};
use crate::Register;
pub use crate::assigned::{is_configuration, link_in};
use crate::model::Assignment;
use crate::path::RelativePath;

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
    /// Where each value starts, by its exact path, a JSON Pointer such as
    /// `/a.b/0`, as the validator names a value; [`json_path`] writes the path
    /// that is shown.
    pub places: BTreeMap<String, (usize, usize)>,
    /// Every value the tool cannot carry, such as a number outside the range
    /// it represents, as a finding at its place. A document with one is not
    /// held against its schema: it would be held with another value.
    pub uncarried: Vec<Finding>,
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
    /// Every file of the repository, the files Git tracks: a schema is one
    /// of them.
    files: BTreeSet<String>,
    /// Each schema prepared in this run, by its address: a schema many files
    /// name is prepared once.
    prepared: Mutex<BTreeMap<String, Prepared>>,
    /// How many schemas were prepared.
    preparations: AtomicUsize,
}

/// A schema, prepared for every file that names it.
#[derive(Clone)]
enum Prepared {
    /// The validator, and the schema it was built from.
    Ready(Arc<Validator>, Arc<Value>),
    /// The finding of every file that names it: why it cannot be used.
    Failed(String),
    /// A URL nothing resolves.
    Unknown,
}

impl Schemas {
    /// The files of the repository, `files`, paths from `root`, an absolute
    /// path without links, and its `.json` files by the `$id` at their top
    /// level. A file that is a link or lies behind one, whose text cannot hold
    /// a `$id` ([`may_name`]), that cannot be read or is no JSON is no schema
    /// source; the JSON check names what does not parse.
    #[must_use]
    pub fn collect<'f>(root: &Path, files: impl IntoIterator<Item = &'f str>) -> Self {
        let files: BTreeSet<String> = files.into_iter().map(str::to_owned).collect();
        let mut by_id: BTreeMap<String, Vec<(String, Value)>> = BTreeMap::new();
        for file in files.iter().filter(|file| has_extension(file, "json")) {
            let found = link_in(root, file)
                .is_none()
                .then(|| fs::read(root.join(file)).ok())
                .flatten()
                .filter(|bytes| may_name(&String::from_utf8_lossy(bytes)))
                .and_then(|bytes| serde_json::from_slice::<Value>(without_bom(&bytes)).ok())
                .and_then(|value| Some((identifier(&value)?, value)));
            if let Some((id, value)) = found {
                by_id.entry(id).or_default().push((file.to_owned(), value));
            }
        }
        Self {
            root: root.to_path_buf(),
            base: format!("{}/", uri_of(root)),
            by_id,
            files,
            prepared: Mutex::new(BTreeMap::new()),
            preparations: AtomicUsize::new(0),
        }
    }

    /// How many schemas this run prepared.
    #[must_use]
    pub fn preparations(&self) -> usize {
        self.preparations.load(Ordering::Relaxed)
    }

    /// How many `$id`s the files carry.
    #[must_use]
    pub fn ids(&self) -> usize {
        self.by_id.len()
    }

    /// `documents` of `file`, a path from the root, against the schema
    /// `reference` names.
    #[must_use]
    pub fn hold(self: &Arc<Self>, file: &str, reference: &str, documents: &[Document]) -> Held {
        self.hold_named(file, reference, "", documents)
    }

    /// [`Self::hold`], each finding's message after `from`.
    fn hold_named(
        self: &Arc<Self>,
        file: &str,
        reference: &str,
        from: &str,
        documents: &[Document],
    ) -> Held {
        match self.address(file, reference) {
            Ok(address) => self.held(file, &address, reference, from, documents),
            Err(message) => Held::Findings(vec![Finding {
                position: None,
                message: format!("{from}{message}"),
            }]),
        }
    }

    /// `documents` of `file`, a path from the root, against the schema file
    /// `schema`, a path from the root, which the declaration assigns to it:
    /// held as [`Self::hold`] holds a file against the schema it names, each
    /// finding naming the schema it comes from.
    #[must_use]
    pub fn hold_assigned(
        self: &Arc<Self>,
        file: &str,
        schema: &str,
        documents: &[Document],
    ) -> Held {
        let from = format!("against {schema}, which the declaration assigns: ");
        self.held(file, &self.address_of(schema), schema, &from, documents)
    }

    /// `documents` of `file` against the schema at `address`, which
    /// `reference` names, each finding's message after `from`.
    fn held(
        self: &Arc<Self>,
        file: &str,
        address: &str,
        reference: &str,
        from: &str,
        documents: &[Document],
    ) -> Held {
        let found = match self.prepare(address, &self.address_of(file)) {
            Prepared::Ready(validator, schema) => check(&validator, &schema, documents),
            Prepared::Failed(message) => vec![Finding {
                position: None,
                message,
            }],
            Prepared::Unknown => {
                return Held::NotHeld(format!(
                    "not held against its schema {reference}: no file of the repository carries \
                     it as its `$id`, and the tool fetches nothing; a copy of the schema in the \
                     repository, a `.json` file with the `$id` {address}, holds the file against \
                     it"
                ));
            }
        };
        Held::Findings(
            found
                .into_iter()
                .map(|finding| Finding {
                    message: format!("{from}{}", finding.message),
                    ..finding
                })
                .collect(),
        )
    }

    /// The address of a file of the repository, a path from the root.
    fn address_of(&self, path: &str) -> String {
        format!("{}{}", self.base, encoded(path))
    }

    /// The address, without a fragment, of the schema `reference` names,
    /// seen from `file`; or the finding of why it names none.
    fn address(&self, file: &str, reference: &str) -> Result<String, String> {
        let uri = jsonschema::uri::from_str(&self.address_of(file))
            .and_then(|named| jsonschema::uri::resolve_against(&named.borrow(), reference))
            .map_err(|error| {
                format!("the schema it names, {reference}, is no reference: {error}")
            })?;
        if uri
            .fragment()
            .is_some_and(|fragment| !fragment.as_str().is_empty())
        {
            return Err(format!(
                "the schema it names, {reference}, is a part of a schema file: a file names a \
                 whole schema file"
            ));
        }
        Ok(whole(uri.as_str()).to_owned())
    }

    /// Which schema the address is, as [`Self::prepare`] finds it: a draft's
    /// meta-schema, which the tool carries, is always that one; otherwise the
    /// address of the file of the repository that carries it as its `$id`,
    /// where exactly one does, and the address itself where none does. So
    /// one schema file reached by its path and by its `$id` is one schema,
    /// and a file that carries a draft's address as its `$id` is not the
    /// draft.
    fn identity(&self, address: &str) -> String {
        if Draft::from_schema_uri(address) != Draft::Unknown {
            return address.to_owned();
        }
        match self.by_id.get(address).map(Vec::as_slice) {
            Some([(file, _)]) => self.address_of(file),
            _ => address.to_owned(),
        }
    }

    /// The schema at `address`, prepared once for the run. `named` is the
    /// address of the file that names it.
    fn prepare(self: &Arc<Self>, address: &str, named: &str) -> Prepared {
        let known = self
            .prepared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(address)
            .cloned();
        if let Some(prepared) = known {
            return prepared;
        }
        self.preparations.fetch_add(1, Ordering::Relaxed);
        // A draft's meta-schema is one the validator carries itself; the
        // reference to it stands in a schema of its own, whose base is the
        // file, so that it does not point at itself.
        let (schema, base) = if Draft::from_schema_uri(address) == Draft::Unknown {
            match self.find(address) {
                Ok(schema) => (schema, address),
                Err(Missing::Unknown) => return self.keep(address, Prepared::Unknown),
                Err(Missing::Problem(message)) => {
                    return self.keep(address, Prepared::Failed(message));
                }
            }
        } else {
            (json!({ "$ref": address }), named)
        };
        let options = jsonschema::options()
            .with_retriever(Resolver(Arc::clone(self)))
            .with_base_uri(base);
        let prepared = match build(options, &schema) {
            Ok(validator) => Prepared::Ready(Arc::new(validator), Arc::new(schema)),
            Err(message) => Prepared::Failed(format!(
                "the schema {} cannot be used: {}",
                self.shown(address),
                self.shown(&message)
            )),
        };
        self.keep(address, prepared)
    }

    /// Keeps `prepared` for the rest of the run, and returns it.
    fn keep(&self, address: &str, prepared: Prepared) -> Prepared {
        self.prepared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(address.to_owned(), prepared.clone());
        prepared
    }

    /// The document an address without a fragment names: the schema file
    /// that carries it as its `$id`, or the file it points at in the
    /// repository.
    fn find(&self, address: &str) -> Result<Value, Missing> {
        // A `file:` address is a path, and never looked up among the `$id`s.
        if address.starts_with("file:") {
            let outside = || {
                Missing::Problem(format!(
                    "the schema {} lies outside the repository and is not read",
                    self.shown(address)
                ))
            };
            let Some(path) = address.strip_prefix(&self.base) else {
                return Err(outside());
            };
            // Decided from the path alone, before the file system is asked
            // anything: `..` written as `..%2F` stays one segment of the
            // address and is a part of the path only once decoded.
            let path = decoded(path);
            if Path::new(&path)
                .components()
                .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
            {
                return Err(outside());
            }
            return self.read(&path);
        }
        match self.by_id.get(address).map(Vec::as_slice) {
            None => Err(Missing::Unknown),
            Some([(_, value)]) => Ok(value.clone()),
            Some(holders) => Err(Missing::Problem(format!(
                "the `$id` {address} is carried by more than one file, {}: a schema is found by \
                 its `$id`, so none of them is",
                holders
                    .iter()
                    .map(|(at, _)| at.as_str())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        }
    }

    /// The schema file at `path`, from the root, a path that stays inside
    /// it. One that is no file Git tracks, or that is a link or goes through
    /// one, is not read.
    fn read(&self, path: &str) -> Result<Value, Missing> {
        let problem = |what: String| Missing::Problem(format!("the schema file {path} {what}"));
        if !self.files.contains(path) {
            return Err(problem(
                "is not a file of the repository, and is not read".to_owned(),
            ));
        }
        if let Some(link) = link_in(&self.root, path) {
            return Err(problem(format!(
                "goes through the link {link}, and links are not followed"
            )));
        }
        let bytes = fs::read(self.root.join(path))
            .map_err(|error| problem(format!("cannot be read: {error}")))?;
        serde_json::from_slice(without_bom(&bytes))
            .map_err(|error| problem(format!("is no JSON: {error}")))
    }

    /// A message or an address with the repository root left out, so that a
    /// file of the repository reads as its path from the root.
    fn shown(&self, text: &str) -> String {
        text.replace(&self.base, "")
    }
}

/// The validator of `schema`, with the tool's options for patterns laid over
/// `options`, or why the schema cannot be used.
fn build(options: ValidationOptions<'_>, schema: &Value) -> Result<Validator, String> {
    options
        .with_pattern_options(PatternOptions::fancy_regex().backtrack_limit(BACKTRACK_LIMIT))
        .build(schema)
        .map_err(|error| error.to_string())
}

/// What `documents` break of the schema `validator` was built from. A
/// document that holds a value the tool cannot carry is not held: its
/// findings are those values. A finding about one document of several names
/// it. A finding stands at the place of the value, found by its exact path.
fn check(validator: &Validator, schema: &Value, documents: &[Document]) -> Vec<Finding> {
    let several = documents.len() > 1;
    let mut found = Vec::new();
    for (index, document) in documents.iter().enumerate() {
        let which = if several {
            format!("document {}, ", index + 1)
        } else {
            String::new()
        };
        let broken: Vec<Finding> = if document.uncarried.is_empty() {
            validator
                .iter_errors(&document.value)
                .map(|error| {
                    let path = json_path(error.instance_path());
                    let message = match error.kind() {
                        ValidationErrorKind::BacktrackLimitExceeded { .. } => {
                            undecided(&error, schema)
                        }
                        _ => error.to_string(),
                    };
                    Finding {
                        position: document.places.get(error.instance_path().as_str()).copied(),
                        message: format!("{path}: {message}"),
                    }
                })
                .collect()
        } else {
            document.uncarried.clone()
        };
        found.extend(broken.into_iter().map(|finding| Finding {
            message: format!("{which}{}", finding.message),
            ..finding
        }));
    }
    found
}

/// `documents` against a schema the tool compiles in, which refers to
/// nothing outside itself, such as the Dependabot schema: held the way a file
/// is held against the schema it names, so that a finding names its place.
///
/// # Errors
///
/// Why the schema cannot be used.
pub fn hold_against(schema: &Value, documents: &[Document]) -> Result<Vec<Finding>, String> {
    let validator = build(jsonschema::options().offline(), schema)?;
    Ok(check(&validator, schema, documents))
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
    Some(whole(uri.as_str()).to_owned()).filter(|id| !id.starts_with("file:"))
}

/// An address without its fragment.
fn whole(address: &str) -> &str {
    address.split('#').next().unwrap_or_default()
}

/// Bytes without the byte order mark they may open with.
fn without_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(BOM.as_bytes()).unwrap_or(bytes)
}

/// Whether the text of a JSON file may hold a top-level `$schema` or `$id`:
/// it holds one of the two keys as written, or a `\u` escape, which can
/// spell either. A file that holds none of them is neither held against a
/// schema nor read as the source of a `$id`, so that a large file without
/// them, such as a lockfile, is not parsed a second time.
#[must_use]
pub fn may_name(text: &str) -> bool {
    text.contains("\"$schema\"") || text.contains("\"$id\"") || text.contains("\\u")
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
/// before its first key. A document marker `---`, also with a comment behind
/// it, and directives (`%YAML`) before it are passed over, and so is a byte
/// order mark. [`None`] when it
/// names none.
#[must_use]
pub fn yaml_reference(text: &str) -> Option<&str> {
    for line in text.trim_start_matches(BOM).lines().map(str::trim) {
        let marker = line.strip_prefix("---").is_some_and(|rest| {
            rest.is_empty() || (rest.starts_with([' ', '\t']) && rest.trim_start().starts_with('#'))
        });
        if line.is_empty() || marker || line.starts_with('%') {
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

/// A JSON or a JSONC file that parses, as one [`Document`]: the value,
/// where each value of it starts, and every number the tool cannot carry.
#[must_use]
pub fn json_document(text: &str) -> Document {
    let mut walk = Walk {
        cursor: Cursor {
            text,
            offset: 0,
            line: 1,
            column: 1,
        },
        document: Document::default(),
    };
    if let Some(node) = jsonc_parser::parse_to_ast(
        text,
        &jsonc_parser::CollectOptions::default(),
        &super::json::JSONC,
    )
    .ok()
    .and_then(|parsed| parsed.value)
    {
        walk.document.value = walk.value(&node, "$", String::new());
    }
    walk.document
}

/// The syntax tree of a JSON file read into a [`Document`].
struct Walk<'t> {
    cursor: Cursor<'t>,
    document: Document,
}

impl Walk<'_> {
    /// A node as the value it stands for, at `path` as it is shown and at
    /// `pointer`, with the place of every value in it written down. The nodes
    /// come in the order they stand in the text.
    fn value(&mut self, node: &ast::Value<'_>, path: &str, pointer: String) -> Value {
        let place = self.cursor.at(node.range().start);
        let value = match node {
            ast::Value::Object(object) => Value::Object(
                object
                    .properties
                    .iter()
                    .map(|property| {
                        let name = property.name.as_str();
                        let value = self.value(
                            &property.value,
                            &format!("{path}.{name}"),
                            format!("{pointer}/{}", escaped(name)),
                        );
                        (name.to_owned(), value)
                    })
                    .collect(),
            ),
            ast::Value::Array(array) => Value::Array(
                array
                    .elements
                    .iter()
                    .enumerate()
                    .map(|(index, item)| {
                        self.value(
                            item,
                            &format!("{path}[{index}]"),
                            format!("{pointer}/{index}"),
                        )
                    })
                    .collect(),
            ),
            ast::Value::StringLit(string) => Value::String(string.value.to_string()),
            ast::Value::NumberLit(number) => carried(number.value).unwrap_or_else(|| {
                self.document.uncarried.push(Finding {
                    position: Some(place),
                    message: format!("{path}: {}", uncarried(number.value)),
                });
                Value::Null
            }),
            ast::Value::BooleanLit(flag) => Value::Bool(flag.value),
            ast::Value::NullKeyword(_) => Value::Null,
        };
        self.document.places.insert(pointer, place);
        value
    }
}

/// A key as a segment of a JSON Pointer: `~` and `/` escaped.
#[must_use]
pub fn escaped(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// A number as written in JSON or YAML, as the value the tool carries:
/// a whole number, written without fraction and exponent, exactly as a
/// 64-bit integer; any other as the nearest double, where that is finite.
/// [`None`] for a number the tool cannot carry.
#[must_use]
pub fn carried(written: &str) -> Option<Value> {
    let digits = written.strip_prefix(['-', '+']).unwrap_or(written);
    let whole = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
    if whole {
        let unsigned = written.strip_prefix('+').unwrap_or(written);
        // Judged as an integer, not by how a JSON reader would store it, so
        // that `-0` is the integer 0.
        return unsigned
            .parse::<i64>()
            .map(Value::from)
            .or_else(|_| unsigned.parse::<u64>().map(Value::from))
            .ok();
    }
    written
        .parse::<f64>()
        .ok()
        .and_then(serde_json::Number::from_f64)
        .map(Value::Number)
}

/// What a value the tool cannot carry is a finding of.
#[must_use]
pub fn uncarried(written: &str) -> String {
    format!(
        "the number {written} lies outside what the tool can carry, so the file is not held \
         against its schema with another value in its stead"
    )
}

/// Where a byte offset of a text lies, found going forward from the last
/// one asked for, so that the places of a whole file cost one pass over it.
struct Cursor<'t> {
    text: &'t str,
    offset: usize,
    line: usize,
    column: usize,
}

impl Cursor<'_> {
    /// The line and the column, both from 1, of `offset`, which is not before
    /// the last one asked for.
    fn at(&mut self, offset: usize) -> (usize, usize) {
        for character in self
            .text
            .get(self.offset..offset)
            .unwrap_or_default()
            .chars()
        {
            if character == '\n' {
                self.line += 1;
                self.column = 1;
            } else {
                self.column += 1;
            }
        }
        self.offset = self.offset.max(offset);
        (self.line, self.column)
    }
}

/// The schema files of the repository the check runs in, collected once for
/// the run: every `.json` file Git tracks, an excluded one as well, since an
/// `[[exclude]]` entry takes a file out of being checked, not out of being
/// read.
pub(super) fn collect(session: &mut Session<'_, '_, '_>) -> Arc<Schemas> {
    let kept: Vec<String> = session
        .context
        .packages
        .tracked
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

/// Whether `file` is a link or lies behind one, which says so in the log: it
/// is not held against a schema, since links are not followed. What it
/// points to is held under its own path, where that is a file of the
/// repository.
pub(super) fn linked(session: &mut Session<'_, '_, '_>, file: &str) -> bool {
    let link = link_in(session.context.root, file);
    if let Some(link) = &link {
        session.log.line(&format!(
            "{file} goes through the link {link}, so it is not held against a schema: links are \
             not followed."
        ));
    }
    link.is_some()
}

/// The schema files the declaration assigns to `file`, a path from the
/// repository root: each once, sorted. A file whose schema or reader is fixed
/// ([`crate::assigned::is_fixed`]) is assigned none.
#[must_use]
pub fn assigned(assignments: &[Assignment], register: &Register, file: &str) -> Vec<String> {
    if crate::assigned::is_fixed(register, file) {
        return Vec::new();
    }
    let Ok(file) = RelativePath::new(file) else {
        return Vec::new();
    };
    assignments
        .iter()
        .filter(|entry| entry.path.matches(&file))
        .map(|entry| entry.schema.to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Holds `documents` of `file` against every schema it is held against,
/// `named`, the one it names itself, and `assigned`, those the declaration
/// assigns to it ([`assigned`]), and writes what that found: whether it
/// passed. A schema it names that is one the declaration assigns is held
/// once, as the assigned one. Where a file is held against more than one
/// schema, each finding names the schema it comes from, the one it names
/// included; a file held against one keeps the wording of [`Schemas::hold`].
/// A file that was not held against the schema it names gets its warning.
pub(super) fn report(
    session: &mut Session<'_, '_, '_>,
    schemas: &Arc<Schemas>,
    file: &str,
    (named, assigned): (Option<&str>, &[String]),
    documents: &[Document],
) -> bool {
    let identities: BTreeSet<String> = assigned
        .iter()
        .map(|schema| schemas.identity(&schemas.address_of(schema)))
        .collect();
    let named = named.filter(|reference| {
        !schemas
            .address(file, reference)
            .is_ok_and(|address| identities.contains(&schemas.identity(&address)))
    });
    let mut passed = true;
    if let Some(reference) = named {
        let from = if assigned.is_empty() {
            String::new()
        } else {
            format!("against its schema {reference}: ")
        };
        let held = schemas.hold_named(file, reference, &from, documents);
        passed &= written(session, file, &format!("its schema {reference}"), held);
    }
    for schema in assigned {
        let held = schemas.hold_assigned(file, schema, documents);
        let what = format!("{schema}, which the declaration assigns");
        passed &= written(session, file, &what, held);
    }
    passed
}

/// Writes what holding `file` against `what` found: whether it passed. A
/// file that was not held gets its warning and passes.
fn written(session: &mut Session<'_, '_, '_>, file: &str, what: &str, held: Held) -> bool {
    match held {
        Held::Findings(found) => {
            session.log.line(&format!(
                "{file} against {what}: {} finding(s).",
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
