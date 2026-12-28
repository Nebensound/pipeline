//! The YAML check: every `.yml` and `.yaml` file parses and is formatted the
//! way Prettier writes it, every GitHub Actions workflow among them passes
//! actionlint, the Dependabot configuration among them matches the
//! Dependabot schema, and every other file that names its schema matches
//! that one and each schema the declaration assigns to it ([`schemas`]),
//! unless it is a linter's configuration. A `.prettierrc` and a `.stylelintrc` are YAML too, which
//! holds JSON as well: the tool reads them so, and so does Prettier, which
//! guesses its parser `yaml` from these names.
//!
//! Whether a file parses, and whether it matches its schema, is the tool's
//! own judgement, with `yaml-rust2` and `jsonschema`
//! linked into it. Prettier and actionlint are the programs it starts.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;

use jsonschema::paths::{Location, LocationSegment};
use serde::Deserialize;
use yaml_rust2::Yaml;
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};
use yaml_rust2::scanner::{Marker, ScanError};
use yaml_rust2::yaml::Hash;

use super::schemas::{self, Document};
use super::{Finding, Session, Tool};
use crate::nesting;
use crate::setup::find;

/// The schema the Dependabot configuration is held against: the
/// `dependabot-2.0.json` of `SchemaStore`, vendored beside the tool (see
/// `schemas/README.md`) and compiled in, so that the validation sends no
/// request.
pub const DEPENDABOT: &str = include_str!("../../schemas/dependabot-2.0.json");

/// Messages of actionlint 1.7.12 that are left out.
///
/// The first two only for a `uses:` that begins with `$/`: that version does
/// not know the form yet and reports it as an invalid reference. `$/` is how
/// a repository reaches its own building blocks at the commit that is
/// running, so the finding would be wrong in every workflow that uses it.
/// Every other finding on the same line and every other malformed `uses:` is
/// still reported.
///
/// The third for exactly one key: that version does not know `queue` in a
/// `concurrency` section yet, which GitHub documents and the central workflow
/// uses, so that a waiting run is never replaced. Every other unknown key of
/// the section is still reported, and so is every other finding about it.
///
/// The fourth for exactly two properties of the context `job`: that version
/// does not know `job.workflow_sha` and `job.workflow_repository` yet, the
/// commit and the repository of the workflow file that defines the job, which
/// GitHub documents and the central workflow hands the action `tool`, so that
/// it finds the release of the pipeline's own commit. Every other unknown
/// property of `job` is still reported.
///
/// The patterns go once actionlint knows the form, the key and the properties.
const ACTIONLINT_IGNORED: &[&str] = &[
    r#"^specifying action "\$/[^"]+" in invalid format because ref is missing"#,
    r#"^reusable workflow call "\$/[^"]+" at "uses" is not following the format"#,
    r#"^unexpected key "queue" for "concurrency" section\. "#,
    r#"^property "workflow_(repository|sha)" is not defined in object type \{check_run_id: number; "#,
];

/// How actionlint writes its findings: as one JSON list per call, which
/// [`actionlint_findings`] reads.
const ACTIONLINT_FORMAT: &str = "{{json .}}";

/// A finding of actionlint, as its JSON format writes it.
#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct ActionlintFinding {
    /// What is wrong.
    pub message: String,
    /// The workflow, as it was handed to actionlint.
    pub filepath: String,
    /// The line, from 1.
    pub line: u64,
    /// The column, from 1.
    pub column: u64,
    /// The rule that found it, such as `syntax-check`.
    pub kind: String,
}

/// The findings in what actionlint printed in its JSON format: one list per
/// call, one after another. [`None`] when the text is not that, such as when
/// actionlint could not read a file and said so in words.
#[must_use]
pub fn actionlint_findings(text: &str) -> Option<Vec<ActionlintFinding>> {
    serde_json::Deserializer::from_str(text)
        .into_iter::<Vec<ActionlintFinding>>()
        .try_fold(Vec::new(), |mut all, list| {
            all.extend(list.ok()?);
            Some(all)
        })
}

/// Runs the check; whether it found nothing.
pub(super) fn run(session: &mut Session<'_, '_, '_>) -> bool {
    let files = session.files.clone();
    // GitHub runs a workflow from one place only: directly under
    // .github/workflows at the repository root. Dependabot, too, reads its
    // configuration from one place only: .github at the repository root.
    let workflows: Vec<&str> = files
        .iter()
        .map(String::as_str)
        .filter(|file| is_workflow(file))
        .collect();
    let dependabot = files
        .iter()
        .map(String::as_str)
        .rfind(|file| matches!(*file, ".github/dependabot.yml" | ".github/dependabot.yaml"));
    session
        .log
        .line(&format!("{} of them workflow(s).", workflows.len()));
    if let Some(dependabot) = dependabot {
        session
            .log
            .line(&format!("Dependabot configuration: {dependabot}"));
    }
    // A missing program is named and fails the check, and the parts that do
    // not need it still run, so that one run reports every finding.
    let prettier = session.tool("prettier", false);
    // actionlint only where there is a workflow: the outer [`None`] when
    // nothing needs it.
    let actionlint = (!workflows.is_empty()).then(|| session.tool("actionlint", false));
    let Some(temp) = session.folder(|_| vec![("nothing-ignored".to_owned(), Some(Vec::new()))])
    else {
        return false;
    };
    let all: Vec<&str> = files.iter().map(String::as_str).collect();
    // Each part runs even when one before it failed, so that one run reports
    // every finding at once.
    let formatted = prettier
        .is_some_and(|prettier| session.prettier(&prettier, &temp.join("nothing-ignored"), &all));
    let mut parsed = true;
    // The Dependabot configuration as read, once it parses: one that does not
    // is named already, and there is nothing to hold against the schema.
    let mut configuration = None;
    // Every other file that parses and names its schema or is assigned one,
    // with the reference it names and the schemas the declaration assigns; a
    // linter's configuration is judged by its reader.
    let mut naming = Vec::new();
    for file in &all {
        let Some(bytes) = session.contents(file) else {
            parsed = false;
            continue;
        };
        let found = findings(&bytes);
        for finding in &found {
            session.finding(file, finding);
        }
        if !found.is_empty() {
            parsed = false;
        } else if Some(*file) == dependabot {
            configuration = Some(bytes);
        } else if !schemas::is_configuration(session.context.register, file) {
            let text = String::from_utf8_lossy(&bytes);
            let text = text.trim_start_matches(super::BOM);
            let reference = schemas::yaml_reference(text).map(str::to_owned);
            let assigned =
                schemas::assigned(session.context.assigned, session.context.register, file);
            if reference.is_some() || !assigned.is_empty() {
                naming.push((*file, reference, assigned, text.to_owned()));
            }
        }
    }
    session.log.line(&format!("{} file(s) parsed.", all.len()));
    let mut named = true;
    if !naming.is_empty() {
        let schemas = schemas::collect(session);
        for (file, reference, assigned, text) in &naming {
            named &= match documents(text) {
                Ok(documents) => schemas::report(
                    session,
                    &schemas,
                    file,
                    (reference.as_deref(), assigned),
                    &documents,
                ),
                Err(finding) => {
                    session.finding(file, &finding);
                    false
                }
            };
        }
    }
    let workflows_pass = actionlint.is_none_or(|actionlint| {
        actionlint.is_some_and(|actionlint| actionlint_run(session, &actionlint, &workflows))
    });
    let dependabot_passes = dependabot
        .zip(configuration)
        .is_none_or(|(dependabot, bytes)| schema(session, dependabot, &bytes));
    formatted && parsed && workflows_pass && dependabot_passes && named
}

/// Whether the first document of a YAML file holds the key `name` at its top.
///
/// # Errors
///
/// Returns why the file does not load.
pub(crate) fn holds(text: &str, name: &str) -> Result<bool, ScanError> {
    let documents = nesting::load_yaml(text)?;
    Ok(documents
        .first()
        .and_then(Yaml::as_hash)
        .is_some_and(|top| top.contains_key(&Yaml::String(name.to_owned()))))
}

/// Every document of a YAML file that parses, with every merge key `<<`
/// applied, the place of each value the parser marks, and every number the
/// tool cannot carry; one document `null` for a file that holds none. A file
/// whose loading fails is the finding at the place where it does.
///
/// A value a merge key brings in, or an alias stands for, has no place of
/// its own: a finding about it names the file and the JSON path alone.
fn documents(text: &str) -> Result<Vec<Document>, Finding> {
    let loaded = nesting::load_yaml(text).map_err(|error| broken(text, &error))?;
    let mut reader = Reader::default();
    // The text parses and stays within the limit on nesting: the loader just
    // read it.
    let _ = Parser::new_from_str(text).load(&mut reader, true);
    let mut places = reader.documents.into_iter();
    let mut documents: Vec<Document> = loaded
        .iter()
        .map(|document| {
            let places = places.next().unwrap_or_default();
            let mut uncarried = Vec::new();
            let value = carry(&merged(document), "$", "", &places, &mut uncarried);
            Document {
                value,
                places,
                uncarried,
            }
        })
        .collect();
    if documents.is_empty() {
        documents.push(Document::default());
    }
    Ok(documents)
}

/// `yaml`, at `path` as it is shown and at `pointer`, as the JSON value it
/// stands for, the way [`crate::rules::json`] reads it, with every number
/// carried as [`schemas::carried`] carries it; one the tool cannot carry is
/// a finding at its place, written into `found`. A key that is not text is
/// written out as YAML would show it.
fn carry(
    yaml: &Yaml,
    path: &str,
    pointer: &str,
    places: &BTreeMap<String, (usize, usize)>,
    found: &mut Vec<Finding>,
) -> serde_json::Value {
    match yaml {
        Yaml::Hash(hash) => serde_json::Value::Object(
            hash.iter()
                .map(|(key, value)| {
                    let key = match key {
                        Yaml::String(name) => name.clone(),
                        other => crate::rules::json(other).to_string(),
                    };
                    let value = carry(
                        value,
                        &format!("{path}.{key}"),
                        &format!("{pointer}/{}", schemas::escaped(&key)),
                        places,
                        found,
                    );
                    (key, value)
                })
                .collect(),
        ),
        Yaml::Array(items) => serde_json::Value::Array(
            items
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    carry(
                        item,
                        &format!("{path}[{index}]"),
                        &format!("{pointer}/{index}"),
                        places,
                        found,
                    )
                })
                .collect(),
        ),
        Yaml::Real(written) => schemas::carried(written).unwrap_or_else(|| {
            found.push(Finding {
                position: places.get(pointer).copied(),
                message: format!("{path}: {}", schemas::uncarried(written)),
            });
            serde_json::Value::Null
        }),
        other => crate::rules::json(other),
    }
}

/// What the parser's events tell of a YAML file: every key a mapping holds
/// more than once, and where each value of each document starts, by its
/// exact path, a JSON Pointer.
///
/// Keys are compared by their text, so `1` and `"1"` are the same key, and
/// `true` and `True` are not. Only a key that is a scalar is compared. The
/// merge key `<<` may stand several times: each brings in another mapping.
///
/// A collection starts where its first node does, since the parser marks
/// the start of a block mapping after its first key; an empty one where the
/// parser marks its start.
#[derive(Default)]
struct Reader {
    /// The collections that are open, the innermost last.
    open: Vec<Open>,
    documents: Vec<BTreeMap<String, (usize, usize)>>,
    found: Vec<Finding>,
}

/// An open collection: its JSON Pointer, [`None`] for one that is a key or
/// inside one, whose values have no path; where it starts, and whether a node
/// of it came yet.
struct Open {
    path: Option<String>,
    start: Marker,
    started: bool,
    kind: Kind,
}

/// What an open collection is.
enum Kind {
    /// A mapping: its keys so far, the key of the value that comes next, and
    /// whether the next node is a key.
    Mapping {
        keys: Vec<String>,
        key: Option<String>,
        key_next: bool,
    },
    /// A sequence: the index of the item that comes next.
    Sequence { index: usize },
}

impl Reader {
    /// The JSON path of the node that starts now at `mark`, [`None`] for a
    /// key and for a node without a path. A key that is a scalar, `scalar`,
    /// is the key of the value after it, and is named when its mapping holds
    /// it already. The first node of a collection marks where the collection
    /// starts.
    fn node(&mut self, scalar: Option<&str>, mark: Marker) -> Option<String> {
        let Some(open) = self.open.last_mut() else {
            return Some(String::new());
        };
        let first = !open.started;
        open.started = true;
        let mut twice = None;
        let path = match &mut open.kind {
            Kind::Mapping {
                keys,
                key,
                key_next,
            } => {
                let is_key = *key_next;
                *key_next = !is_key;
                if is_key {
                    if let Some(text) = scalar.filter(|text| *text != "<<") {
                        if keys.iter().any(|known| known == text) {
                            twice = Some(text.to_owned());
                        } else {
                            keys.push(text.to_owned());
                        }
                    }
                    *key = scalar.map(str::to_owned);
                    None
                } else {
                    key.take().and_then(|key| {
                        open.path
                            .as_ref()
                            .map(|path| format!("{path}/{}", schemas::escaped(&key)))
                    })
                }
            }
            Kind::Sequence { index } => {
                let at = open.path.as_ref().map(|path| format!("{path}/{index}"));
                *index += 1;
                at
            }
        };
        if first {
            let collection = open.path.clone();
            self.mark(collection, mark);
        }
        if let Some(text) = twice {
            self.found.push(Finding {
                position: Some(place(mark)),
                message: format!(
                    "the key \"{text}\" stands twice in this mapping: a mapping holds each key \
                     once"
                ),
            });
        }
        path
    }

    /// Writes where the node at `path` starts; a node without a path has no
    /// place.
    fn mark(&mut self, path: Option<String>, mark: Marker) {
        if let (Some(path), Some(places)) = (path, self.documents.last_mut()) {
            places.entry(path).or_insert_with(|| place(mark));
        }
    }

    /// Opens a collection at `path` that starts at `mark`.
    fn open(&mut self, path: Option<String>, mark: Marker, kind: Kind) {
        self.open.push(Open {
            path,
            start: mark,
            started: false,
            kind,
        });
    }
}

impl MarkedEventReceiver for Reader {
    fn on_event(&mut self, event: Event, mark: Marker) {
        match event {
            Event::DocumentStart => self.documents.push(BTreeMap::new()),
            Event::Scalar(text, ..) => {
                let path = self.node(Some(&text), mark);
                self.mark(path, mark);
            }
            Event::Alias(_) => {
                let path = self.node(None, mark);
                self.mark(path, mark);
            }
            Event::MappingStart(..) => {
                let path = self.node(None, mark);
                let kind = Kind::Mapping {
                    keys: Vec::new(),
                    key: None,
                    key_next: true,
                };
                self.open(path, mark, kind);
            }
            Event::SequenceStart(..) => {
                let path = self.node(None, mark);
                self.open(path, mark, Kind::Sequence { index: 0 });
            }
            Event::MappingEnd | Event::SequenceEnd => {
                if let Some(open) = self.open.pop()
                    && !open.started
                {
                    self.mark(open.path, open.start);
                }
            }
            _ => {}
        }
    }
}

/// Whether a file is a workflow: directly under `.github/workflows`, with the
/// extension `.yml` or `.yaml`.
#[must_use]
pub fn is_workflow(file: &str) -> bool {
    file.strip_prefix(".github/workflows/")
        .filter(|name| !name.contains('/'))
        .and_then(|name| {
            name.strip_suffix(".yml")
                .or_else(|| name.strip_suffix(".yaml"))
        })
        .is_some_and(|stem| !stem.is_empty())
}

/// What the parser finds wrong with a YAML file: every key that a mapping
/// holds a second time, and the first error that stops the parser, such as a
/// syntax error or an alias that names no anchor declared before it in its
/// document. Empty when the file is valid YAML. A file of several documents
/// is read whole.
///
/// A file that opens [`nesting::LIMIT`] collections inside one another is
/// that one finding, at the place of the last, counted before the parser
/// reads the file by recursion; one broken before that is its error. So is a
/// file whose aliases expand to more than [`nesting::ALIASED`] values or
/// [`nesting::ALIASED_BYTES`] bytes of text, at the alias that passes the
/// bound.
#[must_use]
pub fn findings(bytes: &[u8]) -> Vec<Finding> {
    let text = match super::utf8(bytes, "YAML") {
        Ok(text) => text,
        Err(finding) => return vec![finding],
    };
    let mut reader = Reader::default();
    let parsed =
        nesting::yaml(text).and_then(|()| Parser::new_from_str(text).load(&mut reader, true));
    let mut found = reader.found;
    if let Err(error) = parsed {
        found.push(broken(text, &error));
    }
    found
}

/// The finding of an error that stopped the parser in `text`, at its line
/// and column. An alias that names no anchor is named, and a file that opens
/// [`nesting::LIMIT`] collections inside one another, or whose aliases expand
/// to more than [`nesting::ALIASED`] values or [`nesting::ALIASED_BYTES`]
/// bytes of text, is valid YAML the tool does not read.
fn broken(text: &str, error: &ScanError) -> Finding {
    let mark = *error.marker();
    let message = if nesting::refuses(error) {
        error.info().to_owned()
    } else if error.info() == "while parsing node, found unknown anchor" {
        // The parser counts its places in characters.
        let alias: String = text
            .chars()
            .skip(mark.index())
            .take_while(|character| !character.is_whitespace() && !",[]{}".contains(*character))
            .collect();
        format!(
            "not valid YAML: the alias \"{alias}\" names no anchor declared before it in its \
             document"
        )
    } else {
        format!("not valid YAML: {}", error.info())
    };
    Finding {
        position: Some(place(mark)),
        message,
    }
}

/// A place the parser marks, as line and column from 1: it counts the
/// columns from 0.
fn place(mark: Marker) -> (usize, usize) {
    (mark.line(), mark.col() + 1)
}

/// actionlint over the workflows: the domain validator for GitHub Actions.
/// With `shellcheck` on the search path it also reads every `run:` script,
/// and with `pyflakes` every Python one; whether they were found is said, since a
/// computer without them reads fewer scripts.
fn actionlint_run(
    session: &mut Session<'_, '_, '_>,
    actionlint: &Tool,
    workflows: &[&str],
) -> bool {
    let windows = session.context.env.windows;
    for (program, name, what) in [
        ("shellcheck", "ShellCheck", "`run:` script"),
        ("pyflakes", "pyflakes", "Python `run:` script"),
    ] {
        session.log.line(
            &match find::search(program, &actionlint.search_path, windows) {
                Some(path) => format!(
                    "{name}: {}, so actionlint reads every {what} with it",
                    path.display()
                ),
                None => format!(
                    "{name} is not on the search path, so actionlint reads no {what} with it"
                ),
            },
        );
    }
    let mut args: Vec<OsString> = Vec::new();
    for pattern in ACTIONLINT_IGNORED {
        args.push("-ignore".into());
        args.push((*pattern).into());
    }
    args.push("-format".into());
    args.push(ACTIONLINT_FORMAT.into());
    let ran = session.over(actionlint, &args, workflows, "actionlint");
    // Each finding becomes an annotation written through [`super::annotation`],
    // so that a file name holding `,` or `:` and a message holding a line
    // break reach the runner whole. What is not in the JSON format stays in
    // the output as it is.
    match actionlint_findings(&ran.text) {
        Some(findings) => {
            for finding in findings {
                let line = finding.line.to_string();
                let column = finding.column.to_string();
                session.log.error(
                    Some(&finding.filepath),
                    Some((&line, Some(&column))),
                    &format!("{} [{}]", finding.message, finding.kind),
                );
            }
        }
        None => session.log.lines(&ran.text),
    }
    ran.success
}

/// The Dependabot configuration against [`DEPENDABOT`]. Without this, a
/// mistake in the file shows only after the merge, when Dependabot itself
/// fails to read it: an unknown key, a missing one, a value of the wrong kind.
///
/// Each finding is one on the file, `<JSON path>: <message>`, the message
/// naming the key.
fn schema(session: &mut Session<'_, '_, '_>, dependabot: &str, bytes: &[u8]) -> bool {
    let found = schema_findings(DEPENDABOT, bytes);
    session.log.line(&format!(
        "{dependabot} against the Dependabot schema: {} finding(s).",
        found.len()
    ));
    for finding in &found {
        session.finding(dependabot, finding);
    }
    found.is_empty()
}

/// What a YAML file breaks of a JSON Schema the tool compiles in: one
/// finding for each error the validator reports, at the path of the value it
/// is about and at its place where the parser marks it. The file's first
/// document is held against it, read as every YAML file held against a
/// schema is read, and held as [`schemas::hold_against`] holds it. A file
/// whose loading fails is one finding at the place where it does, such as a
/// key that the file writes twice in two ways YAML reads as one, `true` and
/// `True`; and a schema that is no JSON Schema the validator can use is one
/// finding that says so.
#[must_use]
pub fn schema_findings(schema: &str, bytes: &[u8]) -> Vec<Finding> {
    let one = |message: String| {
        vec![Finding {
            position: None,
            message,
        }]
    };
    let schema: serde_json::Value = match serde_json::from_str(schema) {
        Ok(schema) => schema,
        Err(error) => return one(format!("the schema does not read: {error}")),
    };
    let text = match super::utf8(bytes, "YAML") {
        Ok(text) => text,
        Err(finding) => return vec![finding],
    };
    let mut documents = match documents(text) {
        Ok(documents) => documents,
        Err(finding) => return vec![finding],
    };
    documents.truncate(1);
    schemas::hold_against(&schema, &documents)
        .unwrap_or_else(|message| one(format!("the schema cannot be used: {message}")))
}

/// `yaml` with every merge key `<<` applied, as YAML 1.1 defines the key: the
/// loader resolves aliases but keeps `<<` as a key of its own, which the
/// schema would then name as an unknown property.
///
/// A `<<` whose value is a mapping, or a list of mappings, stands for those
/// keys of them that the mapping does not hold itself; of two mappings in the
/// list, the earlier one wins. The mapping's own keys stay first. A `<<`
/// whose value is anything else stays as it is.
fn merged(yaml: &Yaml) -> Yaml {
    match yaml {
        Yaml::Hash(hash) => {
            let mut own = Hash::new();
            let mut brought = Vec::new();
            for (key, value) in hash {
                let merge = matches!(key, Yaml::String(name) if name == "<<");
                match (merge, merged(value)) {
                    (true, Yaml::Hash(mapping)) => brought.push(mapping),
                    (true, Yaml::Array(items))
                        if items.iter().all(|item| matches!(item, Yaml::Hash(_))) =>
                    {
                        brought.extend(items.into_iter().filter_map(Yaml::into_hash));
                    }
                    (_, value) => {
                        own.insert(key.clone(), value);
                    }
                }
            }
            for (key, value) in brought.into_iter().flatten() {
                if !own.contains_key(&key) {
                    own.insert(key, value);
                }
            }
            Yaml::Hash(own)
        }
        Yaml::Array(items) => Yaml::Array(items.iter().map(merged).collect()),
        other => other.clone(),
    }
}

/// A place in a value as a JSON path, `$` for the value itself, `.name` for
/// a key and `[n]` for an item of a list.
#[must_use]
pub fn json_path(location: &Location) -> String {
    let mut path = "$".to_owned();
    for segment in location {
        match segment {
            LocationSegment::Property(name) => {
                let _ = write!(path, ".{name}");
            }
            LocationSegment::Index(index) => {
                let _ = write!(path, "[{index}]");
            }
        }
    }
    path
}
