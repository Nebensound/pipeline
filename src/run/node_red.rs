//! The Node-RED check: every flow file, `flows.json` or, as Node-RED names it
//! without its setting `flowFile`, `flows_<hostname>.json`, is a list of nodes whose references lead somewhere, holds no
//! credential, and is formatted the way Node-RED writes it. The tool reads the
//! file itself and starts no Node-RED.
//!
//! A flow file passes when all of this holds:
//!
//! - It is strict JSON, as the check `json` reads it, and an array of objects,
//!   the nodes, each with an `id` and a `type`, both text that is not empty.
//!   No identifier stands twice.
//! - Every reference leads to a node of the file. The ones Node-RED itself
//!   defines are the tab or subflow a node lies on (`z`), its group (`g`), the
//!   members of a group (`nodes`), the wires (`wires`, and `in`, `out` and
//!   `status` of a subflow), the links between link nodes (`links`), and the
//!   nodes that a catch, status or complete node watches (`scope`). The type
//!   `subflow:<id>` leads to a subflow of any flow file of the unit. Which
//!   property names a configuration node is up to the author of each node, so
//!   the check knows the usual ones ([`CONFIGURATION`]) and judges a value
//!   only when it has the form of an identifier ([`identifier`]).
//! - No node carries a credential: Node-RED takes the `credentials` of a node
//!   out before it writes the file. The value of an environment variable of the
//!   type `cred` it takes out as well, or, where the variable is a global one,
//!   leaves a fixed text in its place ([`PLACEHOLDER`]).
//! - The text is what Node-RED writes with its setting `flowFilePretty`,
//!   `JSON.stringify(flows, null, 4)`. Only white space is judged: the text
//!   of strings and numbers is taken as it stands. One line break at the end
//!   of the file passes, since editors add it.
//!
//! The credentials file beside it, `flows_cred.json` or
//! `flows_<hostname>_cred.json` ([`credentials`]), is a finding wherever Git
//! tracks it. A secret in the text of a function node is not found. The
//! check changes no file.

use std::collections::{BTreeMap, BTreeSet};

use jsonc_parser::ast::{Array, Object, StringLit, Value};
use jsonc_parser::common::Ranged;
use jsonc_parser::{CollectOptions, ParseOptions, parse_to_ast};

use super::{BOM, Finding, Session, name_of};
use crate::finding::Position;

/// Whether a file of this path is the one Node-RED keeps the credentials of
/// its flows in: the name of the flow file with `_cred` behind it. Such a name
/// fits `flows_<hostname>.json` as well, so this is asked first.
#[must_use]
pub fn credentials(path: &str) -> bool {
    name_of(path)
        .strip_prefix("flows")
        .and_then(|rest| rest.strip_suffix("_cred.json"))
        .is_some_and(|host| host.is_empty() || host.starts_with('_'))
}

/// The properties by which nodes usually name their configuration node: those
/// of the nodes Node-RED brings and of its dashboards.
pub const CONFIGURATION: &[&str] = &[
    "broker", "client", "config", "group", "page", "proxy", "server", "tab", "theme", "tls", "ui",
];

/// What the editor writes in place of a credential whose value stands in the
/// credentials file. It says that there is one, and nothing about it.
pub const PLACEHOLDER: &str = "__PWRD__";

/// The modules that are part of Node.js. A function node can import one, and no
/// device installs it.
const BUILT_IN: &[&str] = &[
    "assert",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "stream",
    "string_decoder",
    "sys",
    "timers",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];

/// How a flow file is read: strict JSON, nothing beyond it.
const STRICT: ParseOptions = ParseOptions {
    allow_comments: false,
    allow_trailing_commas: false,
    ..super::json::JSONC
};

/// Runs the check; whether it found nothing.
pub(super) fn run(session: &mut Session<'_, '_, '_>) -> bool {
    session.log.line(
        "Every flow file is a list of nodes whose references lead somewhere, without a \
         credential, formatted the way Node-RED writes it",
    );
    let files = session.files.clone();
    let mut passed = true;
    let mut flows = Vec::new();
    for file in &files {
        if credentials(file) {
            session.finding(
                file,
                &Finding {
                    position: None,
                    message: "the credentials file of Node-RED is never committed: it holds the \
                              passwords and keys of the flows. Take it out of Git, name it in \
                              .gitignore, and replace every credential it held, since the \
                              history keeps them"
                        .to_owned(),
                },
            );
            passed = false;
            continue;
        }
        match session.contents(file) {
            Some(bytes) => flows.push((file, bytes)),
            None => passed = false,
        }
    }
    let subflows: BTreeSet<String> = flows
        .iter()
        .flat_map(|(_, bytes)| subflows(bytes))
        .collect();
    for (file, bytes) in &flows {
        for finding in judged(bytes, &subflows) {
            session.finding(file, &finding);
            passed = false;
        }
    }
    passed
}

/// Whether text has the form of an identifier Node-RED gives a node: sixteen
/// hexadecimal digits, or, before Node-RED 2, up to eight on each side of a
/// dot; the letters small.
#[must_use]
pub fn identifier(text: &str) -> bool {
    let hexadecimal = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    };
    match text.split_once('.') {
        Some((before, after)) => {
            hexadecimal(before) && before.len() <= 8 && hexadecimal(after) && after.len() <= 8
        }
        None => text.len() == 16 && hexadecimal(text),
    }
}

/// The nodes of a flow file, from its text without a byte order mark; [`None`]
/// when it is no array.
fn nodes(text: &str) -> Option<Array<'_>> {
    let parsed = parse_to_ast(text, &CollectOptions::default(), &STRICT).ok()?;
    match parsed.value {
        Some(Value::Array(nodes)) => Some(nodes),
        _ => None,
    }
}

/// The value of a property, the last of that name, as `JSON.parse` takes it.
fn property<'v, 't>(node: &'v Object<'t>, name: &str) -> Option<&'v Value<'t>> {
    node.properties
        .iter()
        .rev()
        .find(|property| property.name.as_str() == name)
        .map(|property| &property.value)
}

/// The value of a property that is text, and not empty.
fn text<'v, 't>(node: &'v Object<'t>, name: &str) -> Option<&'v StringLit<'t>> {
    match property(node, name) {
        Some(Value::StringLit(text)) if !text.value.is_empty() => Some(text),
        _ => None,
    }
}

/// The identifiers of the subflows a flow file defines; none when it does not
/// read.
#[must_use]
pub fn subflows(bytes: &[u8]) -> Vec<String> {
    let text_of = String::from_utf8_lossy(bytes);
    let nodes = nodes(text_of.trim_start_matches(BOM));
    nodes
        .iter()
        .flat_map(|nodes| &nodes.elements)
        .filter_map(Value::as_object)
        .filter(|node| text(node, "type").is_some_and(|kind| kind.value == "subflow"))
        .filter_map(|node| text(node, "id"))
        .map(|id| id.value.clone().into_owned())
        .collect()
}

/// What is wrong with a flow file, each at its line and column, in a unit
/// whose flow files define these subflows.
#[must_use]
pub fn judged(bytes: &[u8], subflows: &BTreeSet<String>) -> Vec<Finding> {
    // Without a byte order mark.
    let source = match super::utf8(bytes, "JSON") {
        Ok(source) => source,
        Err(finding) => return vec![finding],
    };
    if let Some(finding) = super::json::strict_finding(bytes) {
        return vec![finding];
    }
    let Some(nodes) = nodes(source) else {
        return vec![Finding {
            position: Some((1, 1)),
            message: "no flow file of Node-RED: it is an array of nodes".to_owned(),
        }];
    };
    let mut judge = Judge {
        source,
        subflows,
        nodes: BTreeMap::new(),
        findings: Vec::new(),
    };
    let known = judge.structure(&nodes);
    for node in known {
        judge.references(&node);
        judge.credentials(&node);
    }
    judge.formatting(bytes.starts_with(BOM.as_bytes()), &nodes);
    judge.findings
}

/// A node with its identifier and its type.
struct Node<'v, 't> {
    id: &'v str,
    kind: &'v str,
    object: &'v Object<'t>,
}

/// One flow file being judged.
struct Judge<'v> {
    /// Its text, without a byte order mark.
    source: &'v str,
    /// The subflows of the unit.
    subflows: &'v BTreeSet<String>,
    /// The type of every node, by its identifier.
    nodes: BTreeMap<&'v str, &'v str>,
    findings: Vec<Finding>,
}

impl<'v> Judge<'v> {
    /// A finding at a part of the file.
    fn at(&mut self, part: &impl Ranged, message: String) {
        let place = Position::at(self.source, part.range().start);
        self.findings.push(Finding {
            position: Some((place.line, place.column)),
            message,
        });
    }

    /// The nodes that have an identifier and a type, each with a finding
    /// where one is missing, or where an identifier stands a second time.
    fn structure<'t>(&mut self, nodes: &'v Array<'t>) -> Vec<Node<'v, 't>> {
        let mut known = Vec::new();
        for element in &nodes.elements {
            let Some(object) = element.as_object() else {
                self.at(
                    element,
                    "every entry of a flow file is a node, an object with an id and a type"
                        .to_owned(),
                );
                continue;
            };
            let (Some(id), Some(kind)) = (text(object, "id"), text(object, "type")) else {
                self.at(
                    element,
                    "the node lacks an id or a type; both are text that is not empty".to_owned(),
                );
                continue;
            };
            let (at, id, kind) = (id, id.value.as_ref(), kind.value.as_ref());
            if self.nodes.insert(id, kind).is_some() {
                self.at(
                    at,
                    format!("the id {id:?} stands on an earlier node already"),
                );
            }
            known.push(Node { id, kind, object });
        }
        known
    }

    /// The references of a node that lead nowhere.
    fn references(&mut self, node: &Node<'_, '_>) {
        let object = node.object;
        if let Some(subflow) = node.kind.strip_prefix("subflow:")
            && !self.subflows.contains(subflow)
            && let Some(kind) = property(object, "type")
        {
            self.at(
                kind,
                format!(
                    "the node {:?} is an instance of the subflow {subflow:?}, which no flow file \
                     of the unit defines",
                    node.id
                ),
            );
        }
        if let Some(on) = text(object, "z") {
            self.leads(node, "z", on, &["tab", "subflow"]);
        }
        if let Some(group) = text(object, "g") {
            self.leads(node, "g", group, &["group"]);
        }
        let lists: &[&str] = match node.kind {
            "group" => &["nodes"],
            "subflow" => &["in", "out", "status"],
            "link in" | "link out" | "link call" => &["wires", "links"],
            "catch" | "status" | "complete" => &["wires", "scope"],
            _ => &["wires"],
        };
        for name in lists {
            let mut named = Vec::new();
            if let Some(value) = property(object, name) {
                collect(value, &mut named);
            }
            for id in named {
                self.leads(node, name, id, &[]);
            }
        }
        for name in CONFIGURATION {
            if let Some(id) = text(object, name)
                && identifier(&id.value)
            {
                self.leads(node, name, id, &[]);
            }
        }
    }

    /// Whether the reference `id` in the property `name` leads to a node of
    /// the file, of one of these types where any is given.
    fn leads(&mut self, node: &Node<'_, '_>, name: &str, id: &StringLit<'_>, kinds: &[&str]) {
        let to = id.value.as_ref();
        let message = match self.nodes.get(to) {
            None => format!(
                "the node {:?} of the type {:?} names {to:?} in {name}, and the file holds no \
                 such node{}",
                node.id,
                node.kind,
                // The editor leaves the id there when the other node is
                // deleted, and shows nothing of it.
                if matches!(name, "links" | "scope") {
                    "; it may have been deleted: open this node in the editor, correct what it \
                     is linked to or watches, and deploy again"
                } else {
                    ""
                }
            ),
            Some(kind) if !kinds.is_empty() && !kinds.contains(kind) => format!(
                "the node {:?} of the type {:?} names {to:?} in {name}, which is a node of the \
                 type {kind:?} and no {}",
                node.id,
                node.kind,
                kinds.join(" or ")
            ),
            Some(_) => return,
        };
        self.at(id, message);
    }

    /// The credentials a node carries.
    fn credentials(&mut self, node: &Node<'_, '_>) {
        let object = node.object;
        let held = match property(object, "credentials") {
            Some(Value::Object(held)) if held.properties.is_empty() => None,
            Some(Value::NullKeyword(_)) | None => None,
            Some(held) => Some(held),
        };
        let variables = property(object, "env")
            .and_then(Value::as_array)
            .map_or(&[][..], |variables| &variables.elements)
            .iter()
            .filter_map(Value::as_object)
            .filter(|variable| text(variable, "type").is_some_and(|kind| kind.value == "cred"))
            .filter(|variable| {
                text(variable, "value").is_some_and(|value| value.value != PLACEHOLDER)
            })
            .filter_map(|variable| property(variable, "value"));
        let found: Vec<&Value<'_>> = held.into_iter().chain(variables).collect();
        for value in found {
            self.at(
                value,
                format!(
                    "the node {:?} of the type {:?} carries a credential, which Node-RED keeps in \
                     a file of its own: take it out here, and replace it, since the history \
                     keeps it",
                    node.id, node.kind
                ),
            );
        }
    }

    /// The first place where the text is not what Node-RED writes: the start,
    /// where the file is `marked` with a byte order mark.
    fn formatting(&mut self, marked: bool, nodes: &Array<'_>) {
        let mut wanted = String::with_capacity(self.source.len());
        write_array(self.source, nodes, 0, &mut wanted);
        let found = self.source.strip_suffix('\n').unwrap_or(self.source);
        if found == wanted && !marked {
            return;
        }
        let same = found
            .chars()
            .zip(wanted.chars())
            .take_while(|(found, wanted)| found == wanted && !marked);
        let offset = same.map(|(found, _)| found.len_utf8()).sum();
        let place = Position::at(self.source, offset);
        self.findings.push(Finding {
            position: Some((place.line, place.column)),
            message: "not formatted the way Node-RED writes it, JSON with an indent of four \
                      spaces and without a byte order mark: deploy the flows in the editor with \
                      flowFilePretty on, or run `jq --indent 4 .` over the file"
                .to_owned(),
        });
    }
}

/// The identifiers a list of references holds: its texts, and the `id` of its
/// objects, in lists inside it and in the `wires` of its objects as well, as a
/// subflow names what its inputs and outputs are wired to.
fn collect<'v, 't>(value: &'v Value<'t>, found: &mut Vec<&'v StringLit<'t>>) {
    match value {
        Value::Array(list) => {
            for element in &list.elements {
                match element {
                    Value::StringLit(id) => found.push(id),
                    other => collect(other, found),
                }
            }
        }
        Value::Object(end) => {
            found.extend(text(end, "id"));
            if let Some(wires) = property(end, "wires") {
                collect(wires, found);
            }
        }
        _ => {}
    }
}

/// A line break and the indent of a depth.
fn line(depth: usize, out: &mut String) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("    ");
    }
}

/// An array as `JSON.stringify` writes it with an indent of four.
fn write_array(source: &str, array: &Array<'_>, depth: usize, out: &mut String) {
    out.push('[');
    for (index, element) in array.elements.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        line(depth + 1, out);
        write(source, element, depth + 1, out);
    }
    if !array.elements.is_empty() {
        line(depth, out);
    }
    out.push(']');
}

/// A value as `JSON.stringify` writes it with an indent of four, the text of
/// strings, numbers and words taken from the source.
fn write(source: &str, value: &Value<'_>, depth: usize, out: &mut String) {
    let verbatim = |part: &dyn Ranged| {
        let range = part.range();
        source.get(range.start..range.end).unwrap_or_default()
    };
    match value {
        Value::Array(array) => write_array(source, array, depth, out),
        Value::Object(object) => {
            out.push('{');
            for (index, property) in object.properties.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                line(depth + 1, out);
                out.push_str(verbatim(&property.name));
                out.push_str(": ");
                write(source, &property.value, depth + 1, out);
            }
            if !object.properties.is_empty() {
                line(depth, out);
            }
            out.push('}');
        }
        other => out.push_str(verbatim(other)),
    }
}

/// The modules a flow file names, each with its version where the file gives
/// one: those of the nodes in use, which Node-RED writes into the node
/// `global-config`, and those a function node imports (`libs`), written
/// `<name>` or `<name>@<version>`. A function node can name a path inside a
/// module, such as `lodash/fp`, which stands for the module, and a module that
/// is part of Node.js, which is left out.
///
/// # Errors
///
/// Returns a sentence when the file is no array in JSON, or names one module
/// at two versions.
pub fn modules(bytes: &[u8]) -> Result<BTreeMap<String, Option<String>>, String> {
    let bytes = bytes.strip_prefix(BOM.as_bytes()).unwrap_or(bytes);
    let nodes: Vec<serde_json::Value> = serde_json::from_slice(bytes)
        .map_err(|error| format!("no flow file of Node-RED: {error}"))?;
    let mut modules = BTreeMap::new();
    for node in &nodes {
        if node["type"] == "global-config" {
            for (name, version) in node["modules"].as_object().into_iter().flatten() {
                add(&mut modules, name, version.as_str())?;
            }
        }
        for library in node["libs"].as_array().into_iter().flatten() {
            let Some(module) = library["module"].as_str() else {
                continue;
            };
            // The @ of a scope stands at the start and separates nothing.
            let (name, version) = match module.rfind('@').filter(|at| *at > 0) {
                Some(at) => (&module[..at], Some(&module[at + 1..])),
                None => (module, None),
            };
            if let Some(name) = installed(name) {
                add(&mut modules, name, version)?;
            }
        }
    }
    Ok(modules)
}

/// The module a device installs for what a function node imports as `name`:
/// the first part of a path, or the first two behind a scope; [`None`] for one
/// of Node.js itself.
fn installed(name: &str) -> Option<&str> {
    let parts = if name.starts_with('@') { 2 } else { 1 };
    let end = name
        .match_indices('/')
        .nth(parts - 1)
        .map_or(name.len(), |(at, _)| at);
    let module = &name[..end];
    (!module.starts_with("node:") && !BUILT_IN.contains(&module)).then_some(module)
}

/// Adds a module to those known, with its version where one is given.
///
/// # Errors
///
/// Returns a sentence when it is known at another version.
pub fn add(
    modules: &mut BTreeMap<String, Option<String>>,
    name: &str,
    version: Option<&str>,
) -> Result<(), String> {
    let known = modules.entry(name.to_owned()).or_default();
    match (known.as_deref(), version) {
        (Some(known), Some(version)) if known != version => Err(format!(
            "names the module {name} at {version}, and the flows of the unit name it at {known} \
             as well; a device holds one version of a module"
        )),
        (None, Some(version)) => {
            *known = Some(version.to_owned());
            Ok(())
        }
        _ => Ok(()),
    }
}
